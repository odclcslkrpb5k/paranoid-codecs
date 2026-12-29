//! Makes a frame row by row, on one thread or several at once.
//!
//! A row of squares of 64 is made in room of its own, which stays in the processor's cache; then its edges are filtered, square by square, and
//! what is done is written to the frame. The next row needs the last line of it as it was made, for what is predicted from its own frame;
//! and the last [`ABOVE`] lines as they are once this row is filtered. Both are handed on in pieces, so that it can begin long before
//! this one ends.

use crate::bands::{Bands, Three};
use crate::edges::{self, Strengths};
use crate::frame::{Sample, Shape};
use crate::make::{ABOVE, Maker, SQUARE, Whole};
use crate::{Error, many, size};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// What one row hands on to the next, in pieces of a square each.
#[derive(Debug)]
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
#[derive(Debug)]
pub(crate) struct Border<T> {
    made: Lane<T>,
    filtered: Lane<T>,
}

impl<T: Sample> Border<T> {
    /// For each row of a frame one: in the memory of those of another, if there are any.
    pub(crate) fn all(shape: &Shape, gone: Option<Vec<Self>>) -> Result<Vec<Self>, Error> {
        let (across, down) = shape.squares();
        let (across, down) = (size(across), size(down));
        let mut all = gone.unwrap_or_default();
        // (Their pieces are as large for any format.)
        let is_like = |own: &Self| own.made.pieces.len() == across;
        if all.len() != down || !all.iter().all(is_like) {
            all.clear();
            all.try_reserve_exact(down).map_err(|_e| Error::OutOfMemory)?;
            for _ in 0..down {
                all.push(Self { made: Lane::new(across, 1)?, filtered: Lane::new(across, ABOVE)? });
            }
        }
        for lane in all.iter_mut().flat_map(|own| [&mut own.made, &mut own.filtered]) {
            *lane.done.get_mut().unwrap_or_else(PoisonError::into_inner) = 0;
        }
        Ok(all)
    }
}

/// Whatever ends a row, nobody waits for it any longer. (If all is written already this changes nothing.)
struct Ending<'a, T: Sample> {
    bands: &'a Bands<T>,
    row: usize,
    below: &'a Border<T>,
}

impl<T: Sample> Drop for Ending<'_, T> {
    fn drop(&mut self) {
        self.below.made.say(usize::MAX);
        self.below.filtered.say(usize::MAX);
        self.bands.put(self.row, Three::default());
    }
}

/// Room of a thread for making rows, and for frames of which size.
pub(crate) type Kept<T> = Option<(Shape, Maker<T>)>;

/// Makes a row of a frame. It waits for the one above it, and for lines of other frames.
pub(crate) fn make<T: Sample>(
    (whole, strengths): (&Whole<'_>, &Strengths),
    row: u32,
    (bands, borders): (&Bands<T>, &[Border<T>]),
    kept: &mut Kept<T>,
) -> Result<(), Error> {
    let number = size(row);
    let Some(below) = borders.get(number) else { return Ok(()) };
    let ending = Ending { bands, row: number, below };
    if kept.as_ref().is_none_or(|own| own.0 != whole.shape) {
        *kept = None;
        *kept = Some((whole.shape, Maker::new(&whole.shape)?));
    }
    let Some((_, maker)) = kept else { return Ok(()) };
    let above = number.checked_sub(1).and_then(|own| borders.get(own));
    one(whole, strengths, row, maker, (above, below));
    let mut lines = bands.room(number);
    write(&whole.shape, maker, row, &mut lines);
    bands.put(number, lines);
    drop(ending);
    Ok(())
}

/// Makes a row.
fn one<T: Sample>(
    whole: &Whole<'_>,
    strengths: &Strengths,
    row: u32,
    maker: &mut Maker<T>,
    (above, below): (Option<&Border<T>>, &Border<T>),
) {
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
}

/// Writes what is done of a row to the frame.
fn write<T: Sample>(shape: &Shape, maker: &Maker<T>, row: u32, bands: &mut Three<T>) {
    for ((number, plane), band) in (0..3usize).zip(&maker.planes).zip(bands) {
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
