//! Makes a picture row by row, of which threads can make several at once.
//!
//! A row of the largest squares is made in room of its own, which stays in the processor's cache; then its edges are filtered, and what is done is
//! written to the frame with its offsets. The next row needs the last line of it as it was made, for what is predicted from its own picture:
//! that is handed on in pieces, so that it can begin long before this one ends. And it needs the last [`ABOVE`] lines as they are once the
//! edges between columns are filtered: no edge between rows of this one reaches those, so no row waits for a filtered one.

use crate::frame::{Bands, Lines, Planes, Sample, Shape};
use crate::grid::Grid;
use crate::make::{ABOVE, Maker, Whole};
use crate::{Error, edges, many, offsets, size};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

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

impl<T: Sample> Border<T> {
    fn new(shape: &Shape, across: usize) -> Result<Self, Error> {
        Ok(Self {
            made: Lane::new(shape, across, size(1u32.wrapping_shl(PIECE)), 1)?,
            filtered: Lane::new(shape, across, across, ABOVE)?,
        })
    }

    /// Nothing is there yet.
    fn clear(&mut self) {
        for own in [&mut self.made.done, &mut self.filtered.done] {
            *own.get_mut().unwrap_or_else(PoisonError::into_inner) = 0;
        }
    }

    /// Whatever there is, no one waits for more.
    fn end(&self) {
        self.made.say(usize::MAX);
        self.filtered.say(usize::MAX);
    }
}

/// What each row of a picture hands on.
pub(crate) struct Borders {
    all: All,
    /// Which pictures it is for.
    like: (Shape, u32),
}

enum All {
    Narrow(Vec<Border<u8>>),
    Wide(Vec<Border<u16>>),
}

fn borders<T: Sample>(shape: &Shape, grid: &Grid) -> Result<Vec<Border<T>>, Error> {
    let across = size(grid.across.wrapping_shl(grid.side));
    let mut all = Vec::new();
    all.try_reserve_exact(size(grid.down)).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..grid.down {
        all.push(Border::new(shape, across)?);
    }
    Ok(all)
}

impl Borders {
    /// In the memory of others, if they are for pictures like this one.
    pub(crate) fn new(shape: &Shape, grid: &Grid, spare: Option<Self>) -> Result<Self, Error> {
        let like = (*shape, grid.side);
        if let Some(mut own) = spare.filter(|own| own.like == like) {
            match &mut own.all {
                All::Narrow(own) => own.iter_mut().for_each(Border::clear),
                All::Wide(own) => own.iter_mut().for_each(Border::clear),
            }
            return Ok(own);
        }
        let all = if shape.is_wide() {
            All::Wide(borders(shape, grid)?)
        } else {
            All::Narrow(borders(shape, grid)?)
        };
        Ok(Self { all, like })
    }
}

/// Room of one thread, for samples of either kind.
#[derive(Default)]
pub(crate) struct Makers {
    narrow: Option<Maker<u8>>,
    wide: Option<Maker<u16>>,
}

/// Makes a row of the largest squares, and writes it to its picture. (Rows are begun in their order: so the one before is done, or some thread is at
/// it.)
///
/// # Errors
/// [`Error::OutOfMemory`]. The row is written all the same, so that no one waits for it; but nothing is in it.
pub(crate) fn make(
    whole: &Whole<'_>,
    (planes, borders): (&Planes, &Borders),
    row: u32,
    makers: &mut Makers,
) -> Result<(), Error> {
    match (planes, &borders.all) {
        (Planes::Narrow(own), All::Narrow(all)) => one(whole, own, all, row, &mut makers.narrow),
        (Planes::Wide(own), All::Wide(all)) => one(whole, own, all, row, &mut makers.wide),
        // (Both are made for the same shape.)
        (Planes::Narrow(_), All::Wide(_)) | (Planes::Wide(_), All::Narrow(_)) => Ok(()),
    }
}

fn one<T: Sample>(
    whole: &Whole<'_>,
    bands: &Bands<T>,
    borders: &[Border<T>],
    row: u32,
    room: &mut Option<Maker<T>>,
) -> Result<(), Error> {
    let above = row.checked_sub(1).and_then(|own| borders.get(size(own)));
    let Some(below) = borders.get(size(row)) else { return Ok(()) };
    let mut lines = bands.room(size(row));
    let mut done = Ok(());
    if room.as_ref().is_none_or(|own| !own.is_for(whole)) {
        *room = None;
        match Maker::new(whole) {
            Ok(own) => *room = Some(own),
            Err(why) => done = Err(why),
        }
    }
    if let Some(maker) = room {
        squares(whole, row, (maker, &mut lines), (above, below));
    }
    below.end();
    bands.put(size(row), lines);
    done
}

/// Makes a row.
fn squares<T: Sample>(
    whole: &Whole<'_>,
    row: u32,
    (maker, lines): (&mut Maker<T>, &mut Lines<T>),
    (above, below): (Option<&Border<T>>, &Border<T>),
) {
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
    offsets::write(whole, &maker.planes, row, lines);
}
