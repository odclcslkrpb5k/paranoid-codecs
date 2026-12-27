//! Makes a picture row by row, on one thread or several at once.
//!
//! A row of the largest squares is made in room of its own, which stays in the processor's cache; then its edges are filtered, and what is done is
//! written to the frame with its offsets. The next row needs the last line of it as it was made, for what is predicted from its own picture:
//! that is handed on in pieces, so that it can begin long before this one ends. And it needs the last [`ABOVE`] lines as they are once the
//! edges between columns are filtered: no edge between rows of this one reaches those, so no row waits for a filtered one.

use crate::frame::{Sample, Shape};
use crate::make::{ABOVE, Maker, Whole};
use crate::{Error, edges, many, offsets, parallel, size};
use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// The last lines of a row that are written with the next one, as its upper edge changes some of them, and their offsets look at the one after.
pub(crate) const LATE: usize = 4;
/// How many samples a piece has across, as a power of two: as many as the largest square, whatever the squares are.
const PIECE: u32 = 6;

/// What one row hands on to the next, in pieces.
struct Lane<T> {
    /// For each piece its lines in all planes, one after the other.
    pieces: Vec<Mutex<Vec<T>>>,
    /// How many samples of light a piece has across.
    wide: usize,
    lines: usize,
    /// How many are there.
    done: Mutex<usize>,
    news: Condvar,
}

/// (A thread that holds one of these can't panic, and if it did, a picture would be wrong and nothing worse.)
fn lock<T>(own: &Mutex<T>) -> MutexGuard<'_, T> {
    own.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Which way: out of the last lines of a row, or into those above it.
#[derive(Clone, Copy, PartialEq)]
enum Copy {
    Out,
    In,
}

impl<T: Sample> Lane<T> {
    fn new(shape: &Shape, across: usize, wide: usize, lines: usize) -> Result<Self, Error> {
        let mut pieces = Vec::new();
        let count = across.div_ceil(wide.max(1));
        pieces.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for _ in 0..count {
            let size = wide.saturating_mul(lines).saturating_mul(shape.count());
            pieces.push(Mutex::new(many(size, T::default())?));
        }
        Ok(Self { pieces, wide, lines, done: Mutex::new(0), news: Condvar::new() })
    }

    /// Says that so many pieces are there.
    fn say(&self, count: usize) {
        *lock(&self.done) = count;
        self.news.notify_all();
    }

    fn wait(&self, count: usize) {
        let mut done = lock(&self.done);
        while *done < count {
            done = self.news.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn copy(&self, which: usize, shape: &Shape, maker: &mut Maker<T>, way: Copy) {
        let Some(piece) = self.pieces.get(which) else { return };
        let mut piece = lock(piece);
        let mut rest = &mut piece[..];
        for (number, plane) in (0..shape.count()).zip(&mut maker.planes) {
            let halved = shape.format.shifts(number).0;
            let wide = self.wide.wrapping_shr(halved);
            let x = wide.wrapping_mul(which);
            let count = wide.min(plane.stride.saturating_sub(x));
            let first = if way == Copy::Out {
                let all = plane.samples.len().checked_div(plane.stride).unwrap_or(0);
                all.wrapping_sub(self.lines)
            } else {
                ABOVE.wrapping_sub(self.lines)
            };
            for line in 0..self.lines {
                let Some((own, others)) = rest.split_at_mut_checked(wide) else { return };
                rest = others;
                let row = plane.row(x, first.wrapping_add(line), count);
                let Some(own) = own.get_mut(..row.len()) else { return };
                if way == Copy::Out {
                    own.copy_from_slice(row);
                } else {
                    row.copy_from_slice(own);
                }
            }
        }
    }
}

/// What a row hands on: as it is made, and with its columns filtered.
struct Border<T> {
    made: Lane<T>,
    filtered: Lane<T>,
}

/// The lines of a frame that are not given to a row yet.
struct Bands<'a, T> {
    rest: [&'a mut [T]; 3],
    row: u32,
}

impl<'a, T> Bands<'a, T> {
    /// The next row, and its lines: all but those which the row after it changes, and with those of the row before it.
    fn next(&mut self, whole: &Whole<'_>) -> Option<(u32, [&'a mut [T]; 3])> {
        let row = self.row;
        let grid = &whole.map.grid;
        if row >= grid.down {
            return None;
        }
        self.row = row.wrapping_add(1);
        let is_last = self.row == grid.down;
        let mut plane = 0usize;
        let own = self.rest.each_mut().map(|rest| {
            let (wide, _) = whole.shape.plane(plane);
            let halved = whole.shape.format.shifts(plane).1;
            plane = plane.wrapping_add(1);
            let mut lines = size(1u32.wrapping_shl(grid.side).wrapping_shr(halved));
            if row == 0 {
                lines = lines.saturating_sub(LATE);
            }
            let all = std::mem::take(rest);
            let size = wide.wrapping_mul(lines);
            let size = if is_last { all.len() } else { size.min(all.len()) };
            let (own, others) = all.split_at_mut_checked(size).unwrap_or_default();
            *rest = others;
            own
        });
        Some((row, own))
    }
}

/// Makes all of a picture, on so many threads.
pub(crate) fn make<T: Sample>(
    planes: &mut [Vec<T>; 3],
    whole: &Whole<'_>,
    threads: usize,
) -> Result<(), Error> {
    let grid = &whole.map.grid;
    let rows = size(grid.down);
    let threads = threads.max(1).min(rows.max(1));
    let across = size(grid.across.wrapping_shl(grid.side));
    let mut borders: Vec<Border<T>> = Vec::new();
    borders.try_reserve_exact(rows).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..rows {
        borders.push(Border {
            made: Lane::new(&whole.shape, across, size(1u32.wrapping_shl(PIECE)), 1)?,
            filtered: Lane::new(&whole.shape, across, across, ABOVE)?,
        });
    }
    let mut makers: Vec<Maker<T>> = Vec::new();
    makers.try_reserve_exact(threads).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..threads {
        makers.push(Maker::new(whole)?);
    }
    let bands = Mutex::new(Bands { rest: planes.each_mut().map(|own| &mut own[..]), row: 0 });
    let borders = &borders;
    parallel::run(&mut makers, |maker| {
        loop {
            // (Rows are taken in their order: so the one before is done, or some thread is at it.)
            let own = lock(&bands).next(whole);
            let Some((row, bands)) = own else { return };
            let above = row.checked_sub(1).and_then(|own| borders.get(size(own)));
            let Some(below) = borders.get(size(row)) else { return };
            one(whole, row, (maker, bands), (above, below));
            // (Whatever there was, no one waits for more.)
            below.made.say(usize::MAX);
            below.filtered.say(usize::MAX);
        }
    });
    if whole.stop.load(Ordering::Relaxed) { Err(Error::Stopped) } else { Ok(()) }
}

/// Makes a row.
fn one<T: Sample>(
    whole: &Whole<'_>,
    row: u32,
    (maker, bands): (&mut Maker<T>, [&mut [T]; 3]),
    (above, below): (Option<&Border<T>>, &Border<T>),
) {
    if whole.stop.load(Ordering::Relaxed) {
        return;
    }
    let shape = &whole.shape;
    let grid = &whole.map.grid;
    let each = 1u32.wrapping_shl(PIECE.saturating_sub(grid.side));
    let pieces = below.made.pieces.len();
    for (piece, first) in (0..pieces).zip((0..grid.across).step_by(size(each).max(1))) {
        if let Some(above) = above {
            // (The last square of a piece needs what is above the next.)
            let next = piece.wrapping_add(1);
            above.made.wait(next.wrapping_add(1).min(pieces));
            if piece == 0 {
                above.made.copy(0, shape, maker, Copy::In);
            }
            above.made.copy(next, shape, maker, Copy::In);
        }
        for col in first..first.wrapping_add(each).min(grid.across) {
            maker.square(whole, col, row);
        }
        below.made.copy(piece, shape, maker, Copy::Out);
        below.made.say(piece.wrapping_add(1));
    }
    edges::columns(whole, &mut maker.planes, row);
    below.filtered.copy(0, shape, maker, Copy::Out);
    below.filtered.say(1);
    if let Some(above) = above {
        above.filtered.wait(1);
        above.filtered.copy(0, shape, maker, Copy::In);
    }
    edges::rows(whole, &mut maker.planes, row);
    offsets::write(whole, &maker.planes, row, bands);
}
