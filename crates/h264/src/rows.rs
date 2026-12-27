//! Makes a picture row by row, on one thread or several at once.
//!
//! A row is made and then smoothed in a strip of its own, which stays in the processor's cache; what is done is written to the frame. The
//! next row needs the last lines of it, twice: as they were made, for what is made of its own picture, and as they were smoothed. They are
//! handed on in pieces of a few macroblocks, so that the next row can begin long before this one ends. All a row writes to the frame is
//! its own.

use crate::between::Blend;
use crate::edges::{Smooth, Way, smooth_row};
use crate::frame::{Shape, Three};
use crate::grid::{Layout, NONE};
use crate::header::Lines;
use crate::make::{Source, make_row};
use crate::slice::Read;
use crate::split;
use crate::{Error, many, parallel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// How many macroblocks a piece has across: with less, rows can follow each other more closely; with more, there is less to wait for.
const PIECE: usize = 4;
/// How many lines of a row the smoothing of the next one reads (and changes, all but the first): of the same field, where a macroblock can
/// have the lines of one.
const SMOOTHED: usize = 4;

/// All that a picture is made of.
pub(crate) struct Whole<'a, T> {
    pub(crate) shape: Shape,
    pub(crate) layout: Layout,
    pub(crate) read: &'a Read,
    pub(crate) sources: &'a [Source<'a, T>],
    pub(crate) ways: &'a [Way],
    /// The number of its first slice.
    pub(crate) first: u32,
    /// Another picture, for what is missing in this one.
    pub(crate) spare: Option<&'a Three<T>>,
    /// The one plane that it has, if each is stored apart.
    pub(crate) only: Option<usize>,
    pub(crate) stop: &'a AtomicBool,
}

/// How the lines of a picture are cut into rows.
#[derive(Clone, Copy)]
struct Cut {
    /// How many rows of macroblocks a row has: 2, where pairs share their lines.
    pair: usize,
    /// How many lines of a row are handed on once they are smoothed.
    kept: usize,
    /// From one line of the picture to the next in the frame, and the first.
    by: usize,
    from: usize,
}

impl Cut {
    fn of(layout: Layout) -> Self {
        let pair = if layout.is_mixed { 2 } else { 1 };
        let (by, from) = match layout.lines {
            Lines::All => (1, 0),
            Lines::Upper => (2, 0),
            Lines::Lower => (2, 1),
        };
        Self { pair, kept: SMOOTHED.wrapping_mul(pair), by, from }
    }
}

/// A row while it is made: in each plane the last lines of the one above, and its own.
pub(crate) struct Strip<T> {
    pub(crate) planes: Three<T>,
    /// How many lines there are of the row above.
    pub(crate) above: usize,
}

/// What one row hands on to the next: its last lines, in pieces.
struct Border<T> {
    /// As they were made; and smoothed.
    made: Lane<T>,
    smooth: Lane<T>,
}

struct Lane<T> {
    /// For each piece its lines in all planes, one after the other.
    pieces: Vec<Mutex<Vec<T>>>,
    /// How many are there.
    done: Mutex<usize>,
    news: Condvar,
}

/// (A thread that holds one of these can't panic, and if it did, a picture would be wrong and nothing worse.)
fn lock<T>(own: &Mutex<T>) -> MutexGuard<'_, T> {
    own.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<T: Blend> Lane<T> {
    fn new(shape: &Shape, lines: usize) -> Result<Self, Error> {
        let count = shape.across.div_ceil(PIECE);
        let mut pieces = Vec::new();
        pieces.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        let wide = (0..3).fold(0usize, |sum, plane| sum.wrapping_add(shape.block(plane).0));
        for _ in 0..count {
            let size = wide.wrapping_mul(PIECE).wrapping_mul(lines);
            pieces.push(Mutex::new(many(size, T::default())?));
        }
        Ok(Self { pieces, done: Mutex::new(0), news: Condvar::new() })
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

    /// Copies a piece out of the lines of a strip that begin at one of its own row, or into those above it.
    fn copy(&self, which: usize, shape: &Shape, strip: &mut Strip<T>, way: Copy) {
        let Some(piece) = self.pieces.get(which) else { return };
        let mut piece = lock(piece);
        let mut rest = &mut piece[..];
        for (plane, samples) in strip.planes.iter_mut().enumerate() {
            let (wide, high) = shape.block(plane);
            if wide == 0 {
                return;
            }
            let line = wide.wrapping_mul(shape.across);
            let size = wide.wrapping_mul(PIECE);
            let x = size.wrapping_mul(which);
            let (first, lines) = match way {
                Copy::Out { pair, lines } => {
                    let all = strip.above.wrapping_add(high.wrapping_mul(pair));
                    (all.wrapping_sub(lines), lines)
                }
                Copy::In { lines } => (strip.above.wrapping_sub(lines), lines),
            };
            let Some((own, others)) = rest.split_at_mut_checked(size.wrapping_mul(lines)) else {
                return;
            };
            rest = others;
            let rows = samples.chunks_mut(line.max(1)).skip(first).take(lines);
            for (row, own) in rows.zip(own.chunks_mut(size.max(1))) {
                let end = x.wrapping_add(size).min(line);
                let Some(row) = row.get_mut(x..end) else { return };
                let Some(own) = own.get_mut(..row.len()) else { return };
                match way {
                    Copy::Out { .. } => own.copy_from_slice(row),
                    Copy::In { .. } => row.copy_from_slice(own),
                }
            }
        }
    }
}

/// Which way, and so many lines: out of the last ones of a row that has so many rows of macroblocks.
#[derive(Clone, Copy)]
enum Copy {
    Out { pair: usize, lines: usize },
    In { lines: usize },
}

/// Makes all of a picture, on so many threads.
pub(crate) fn make<T: Blend + Smooth>(
    planes: &mut Three<T>,
    whole: &Whole<'_, T>,
    threads: usize,
) -> Result<(), Error> {
    let cut = Cut::of(whole.layout);
    let across = whole.shape.across.max(1);
    let rows = split(whole.layout.count(), across).1.div_ceil(cut.pair);
    // A row waits for the one before it only, so that there are never more borders in use than there are threads, and one more.
    let threads = threads.clamp(1, rows.max(1));
    let mut borders: Vec<Border<T>> = Vec::new();
    borders.try_reserve_exact(rows).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..rows {
        borders.push(Border {
            made: Lane::new(&whole.shape, cut.pair)?,
            smooth: Lane::new(&whole.shape, cut.kept)?,
        });
    }
    let mut strips: Vec<Strip<T>> = Vec::new();
    strips.try_reserve_exact(threads).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..threads {
        let one = |plane: usize| {
            let (wide, high) = whole.shape.block(plane);
            let lines = high.wrapping_mul(cut.pair).wrapping_add(cut.kept);
            many(wide.saturating_mul(across).saturating_mul(lines), T::default())
        };
        strips.push(Strip { planes: [one(0)?, one(1)?, one(2)?], above: cut.kept });
    }
    let bands = Mutex::new(Bands { rest: planes.each_mut().map(|own| &mut own[..]), row: 0 });
    let borders = &borders;
    parallel::run(&mut strips, |strip| {
        loop {
            // (Rows are taken in their order: so the one before is done, or some thread is at it.)
            let own = lock(&bands).next(&whole.shape, cut, rows);
            let Some((row, bands)) = own else { return };
            let above = row.checked_sub(1).and_then(|own| borders.get(own));
            let Some(below) = borders.get(row) else { return };
            one(whole, cut, row, (strip, bands), (above, below));
            // (Whatever there was, no one waits for more.)
            below.made.say(usize::MAX);
            below.smooth.say(usize::MAX);
        }
    });
    if whole.stop.load(Ordering::Relaxed) { Err(Error::Stopped) } else { Ok(()) }
}

/// The lines of a frame that are not given to a row yet.
struct Bands<'a, T> {
    rest: [&'a mut [T]; 3],
    row: usize,
}

impl<'a, T> Bands<'a, T> {
    /// The next row, and its lines: all but those which the row after it changes, and with those of the row before it.
    fn next(&mut self, shape: &Shape, cut: Cut, rows: usize) -> Option<(usize, [&'a mut [T]; 3])> {
        let row = self.row;
        if row >= rows {
            return None;
        }
        self.row = row.wrapping_add(1);
        let is_last = self.row == rows;
        let mut plane = 0usize;
        let own = self.rest.each_mut().map(|rest| {
            let (wide, high) = shape.block(plane);
            plane = plane.wrapping_add(1);
            let mut lines = high.wrapping_mul(cut.pair);
            if row == 0 {
                lines = lines.saturating_sub(cut.kept);
            }
            let size = wide.wrapping_mul(shape.across).wrapping_mul(lines).wrapping_mul(cut.by);
            let all = std::mem::take(rest);
            let size = if is_last { all.len() } else { size.min(all.len()) };
            let (own, others) = all.split_at_mut_checked(size).unwrap_or_default();
            *rest = others;
            own
        });
        Some((row, own))
    }
}

/// Makes a row.
fn one<T: Blend + Smooth>(
    whole: &Whole<'_, T>,
    cut: Cut,
    row: usize,
    (strip, bands): (&mut Strip<T>, [&mut [T]; 3]),
    (above, below): (Option<&Border<T>>, &Border<T>),
) {
    if whole.stop.load(Ordering::Relaxed) {
        return;
    }
    let shape = &whole.shape;
    let pieces = shape.across.div_ceil(PIECE);
    let columns = |piece: usize| {
        let from = piece.wrapping_mul(PIECE);
        from..from.wrapping_add(PIECE).min(shape.across)
    };
    for piece in 0..pieces {
        if let Some(above) = above {
            // (The last macroblock of a piece needs what is above the next.)
            let next = piece.wrapping_add(1);
            above.made.wait(next.wrapping_add(1).min(pieces));
            if piece == 0 {
                above.made.copy(0, shape, strip, Copy::In { lines: cut.pair });
            }
            above.made.copy(next, shape, strip, Copy::In { lines: cut.pair });
        }
        make_row(whole, strip, row, columns(piece));
        let lines = Copy::Out { pair: cut.pair, lines: cut.pair };
        below.made.copy(piece, shape, strip, lines);
        below.made.say(piece.wrapping_add(1));
    }
    let lines = Copy::Out { pair: cut.pair, lines: cut.kept };
    for piece in 0..pieces {
        if let Some(above) = above {
            above.smooth.wait(piece.wrapping_add(1));
            above.smooth.copy(piece, shape, strip, Copy::In { lines: cut.kept });
        }
        smooth_row(whole, strip, row, columns(piece));
        // (The next piece changes the last columns of this one still.)
        if let Some(before) = piece.checked_sub(1) {
            below.smooth.copy(before, shape, strip, lines);
            below.smooth.say(piece);
        }
    }
    if let Some(last) = pieces.checked_sub(1) {
        below.smooth.copy(last, shape, strip, lines);
        below.smooth.say(pieces);
    }
    for (plane, (band, own)) in bands.into_iter().zip(&strip.planes).enumerate() {
        if whole.only.is_some_and(|only| only != plane) {
            continue;
        }
        let line = shape.block(plane).0.wrapping_mul(shape.across).max(1);
        let skip = if row == 0 { cut.kept } else { 0 };
        let to = band.chunks_mut(line).skip(cut.from).step_by(cut.by.max(1));
        for (to, from) in to.zip(own.chunks(line).skip(skip)) {
            if let Some(from) = from.get(..to.len()) {
                to.copy_from_slice(from);
            }
        }
    }
}

/// Whether all macroblocks of a picture are there.
pub(crate) fn is_all(read: &Read, layout: Layout, first: u32) -> bool {
    (0..layout.count()).all(|number| {
        let own = read.blocks.get(layout.place(number));
        own.is_some_and(|own| own.slice != NONE && own.slice >= first)
    })
}
