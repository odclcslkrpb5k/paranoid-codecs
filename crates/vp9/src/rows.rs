//! Makes a frame row by row, on one thread or several at once.
//!
//! A row of squares of 64 is made in room of its own, which stays in the processor's cache; then its edges are filtered, square by square, and
//! what is done is written to the frame. The next row needs the last line of it as it was made, for what is predicted from its own frame;
//! and the last [`ABOVE`] lines as they are once this row is filtered. Both are handed on in pieces, so that it can begin long before
//! this one ends.

use crate::edges::{self, Strengths};
use crate::frame::{Sample, Shape};
use crate::make::{ABOVE, Maker, SQUARE, Whole};
use crate::{Error, many, parallel, size};
use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// What one row hands on to the next, in pieces of a square each.
struct Lane<T> {
    /// For each piece its lines in all planes, one after the other.
    pieces: Vec<Mutex<Vec<T>>>,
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
    fn new(count: usize, lines: usize) -> Result<Self, Error> {
        let mut pieces = Vec::new();
        pieces.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for _ in 0..count {
            let size = size(SQUARE).saturating_mul(lines).saturating_mul(3);
            pieces.push(Mutex::new(many(size, T::default())?));
        }
        Ok(Self { pieces, lines, done: Mutex::new(0), news: Condvar::new() })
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
        for (number, plane) in (0usize..).zip(&mut maker.planes) {
            let wide = size(SQUARE.wrapping_shr(shape.format.shifts(number).0));
            let x = wide.wrapping_mul(which);
            let first = if way == Copy::Out {
                let all = plane.samples.len().checked_div(plane.stride).unwrap_or(0);
                all.wrapping_sub(self.lines)
            } else {
                ABOVE.wrapping_sub(self.lines)
            };
            for line in 0..self.lines {
                let Some((own, others)) = rest.split_at_mut_checked(wide) else { return };
                rest = others;
                let row = plane.row(x, first.wrapping_add(line), wide);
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

/// What a row hands on: as it is made, and filtered.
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
    fn next(&mut self, shape: &Shape) -> Option<(u32, [&'a mut [T]; 3])> {
        let row = self.row;
        let (_, down) = shape.squares();
        if row >= down {
            return None;
        }
        self.row = row.wrapping_add(1);
        let is_last = self.row == down;
        let mut plane = 0usize;
        let own = self.rest.each_mut().map(|rest| {
            let (wide, _) = shape.plane(plane);
            let mut lines = size(SQUARE.wrapping_shr(shape.format.shifts(plane).1));
            plane = plane.wrapping_add(1);
            if row == 0 {
                lines = lines.saturating_sub(ABOVE);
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

/// Makes all of a frame, on so many threads.
pub(crate) fn make<T: Sample>(
    planes: &mut [Vec<T>; 3],
    whole: &Whole<'_>,
    threads: usize,
) -> Result<(), Error> {
    let (across, down) = whole.shape.squares();
    let (across, rows) = (size(across), size(down));
    let threads = threads.max(1).min(rows.max(1));
    let mut borders: Vec<Border<T>> = Vec::new();
    borders.try_reserve_exact(rows).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..rows {
        borders.push(Border { made: Lane::new(across, 1)?, filtered: Lane::new(across, ABOVE)? });
    }
    let mut makers: Vec<Maker<T>> = Vec::new();
    makers.try_reserve_exact(threads).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..threads {
        makers.push(Maker::new(&whole.shape)?);
    }
    let bands = Mutex::new(Bands { rest: planes.each_mut().map(|own| &mut own[..]), row: 0 });
    let borders = &borders;
    let strengths = Strengths::new(whole.head.sharpness, whole.shape.format.depth);
    parallel::run(&mut makers, |maker| {
        loop {
            // (Rows are taken in their order: so the one before is done, or some thread is at it.)
            let own = lock(&bands).next(&whole.shape);
            let Some((row, bands)) = own else { return };
            let above = row.checked_sub(1).and_then(|own| borders.get(size(own)));
            let Some(below) = borders.get(size(row)) else { return };
            one(whole, &strengths, row, (maker, bands), (above, below));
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
    strengths: &Strengths,
    row: u32,
    (maker, bands): (&mut Maker<T>, [&mut [T]; 3]),
    (above, below): (Option<&Border<T>>, &Border<T>),
) {
    if whole.stop.load(Ordering::Relaxed) {
        return;
    }
    let shape = &whole.shape;
    let (across, _) = shape.squares();
    for (col, piece) in (0..across).zip(0usize..) {
        if let Some(above) = above {
            above.made.wait(piece.wrapping_add(1));
            above.made.copy(piece, shape, maker, Copy::In);
        }
        maker.square(whole, col, row);
        below.made.copy(piece, shape, maker, Copy::Out);
        below.made.say(piece.wrapping_add(1));
    }
    let is_filtered = whole.head.level > 0;
    for (col, piece) in (0..across).zip(0usize..) {
        if let Some(above) = above {
            above.filtered.wait(piece.wrapping_add(1));
            above.filtered.copy(piece, shape, maker, Copy::In);
        }
        if is_filtered {
            edges::square(whole, strengths, &mut maker.planes, (col, row));
        }
        // (The first edge of a square changes the last samples of the one before it.)
        if let Some(before) = piece.checked_sub(1) {
            below.filtered.copy(before, shape, maker, Copy::Out);
            below.filtered.say(piece);
        }
    }
    let last = size(across).wrapping_sub(1);
    below.filtered.copy(last, shape, maker, Copy::Out);
    below.filtered.say(size(across));
    write(shape, maker, row, bands);
}

/// Writes what is done of a row to the frame.
fn write<T: Sample>(shape: &Shape, maker: &Maker<T>, row: u32, bands: [&mut [T]; 3]) {
    for ((number, plane), band) in (0usize..).zip(&maker.planes).zip(bands) {
        let (wide, _) = shape.plane(number);
        let first = if row == 0 { ABOVE } else { 0 };
        for (line, to) in (first..usize::MAX).zip(band.chunks_mut(wide.max(1))) {
            let own = plane.line(0, line, to.len());
            if own.len() == to.len() {
                to.copy_from_slice(own);
            }
        }
    }
}
