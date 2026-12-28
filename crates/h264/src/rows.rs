//! Makes a picture row by row, of which threads can make several at once.
//!
//! A row is made and then smoothed in a strip of its own, which stays in the processor's cache; what is done is written to the frame. The
//! next row needs the last lines of it, twice: as they were made, for what is made of its own picture, and as they were smoothed. They are
//! handed on in pieces of a few macroblocks, so that the next row can begin long before this one ends. All a row writes to the frame is
//! its own.

use crate::between::{Blend, Room};
use crate::edges::{Smooth, smooth_row};
use crate::frame::{Bands, Frame, Planes, Shape, Three, Way};
use crate::grid::{Layout, Motion, NONE};
use crate::header::Lines;
use crate::make::make_row;
use crate::picture::{By, Head, Made, Told};
use crate::sets::Parameters;
use crate::slice::Read;
use crate::{Error, many};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

/// How many macroblocks a piece has across: with less, rows can follow each other more closely; with more, there is less to wait for.
const PIECE: usize = 4;

/// All that a frame is made of, or a field of it.
pub(crate) struct Whole<'a> {
    pub(crate) shape: Shape,
    pub(crate) layout: Layout,
    pub(crate) head: Head<'a>,
    /// All that there are.
    pub(crate) parameters: &'a [(Parameters, usize)],
    pub(crate) by: &'a By<'a>,
    pub(crate) told: &'a Told,
    pub(crate) made: &'a Made,
    /// It is the second field, which may be made of the first.
    pub(crate) is_second: bool,
}

/// What was read of a frame; or, where its planes are stored apart, of one.
#[derive(Clone, Copy)]
pub(crate) struct Plane<'a> {
    pub(crate) read: &'a Read,
    pub(crate) motion: &'a [Motion],
}

/// A row while it is made: in each plane the last lines of the one above, and its own.
pub(crate) struct Strip<T> {
    pub(crate) planes: Three<T>,
    /// How many lines there are of the row above.
    pub(crate) above: usize,
    pub(crate) room: Room<T>,
    /// How many rows of macroblocks a row has: 2, where pairs share their lines.
    pair: usize,
    shape: Shape,
}

impl<T: Blend> Strip<T> {
    fn new(shape: Shape, pair: usize, above: usize) -> Result<Self, Error> {
        let one = |plane: usize| {
            let (wide, high) = shape.block(plane);
            let lines = high.wrapping_mul(pair).wrapping_add(above);
            many(wide.saturating_mul(shape.across).saturating_mul(lines), T::default())
        };
        Ok(Self { planes: [one(0)?, one(1)?, one(2)?], above, room: Room::default(), pair, shape })
    }
}

/// Room of one thread, for samples of either kind.
#[derive(Default)]
pub(crate) struct Makers {
    narrow: Option<Strip<u8>>,
    wide: Option<Strip<u16>>,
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
    lines: usize,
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

    /// Copies a piece out of the last lines of a strip, or into the last of those above its row.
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
            let lines = self.lines;
            let end = match way {
                Copy::Out => strip.above.wrapping_add(high.wrapping_mul(strip.pair)),
                Copy::In => strip.above,
            };
            let first = end.wrapping_sub(lines);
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
                    Copy::Out => own.copy_from_slice(row),
                    Copy::In => row.copy_from_slice(own),
                }
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Copy {
    Out,
    In,
}

impl<T: Blend> Border<T> {
    /// Nothing is there yet.
    fn clear(&mut self) {
        for own in [&mut self.made.done, &mut self.smooth.done] {
            *own.get_mut().unwrap_or_else(PoisonError::into_inner) = 0;
        }
    }

    /// Whatever there is, no one waits for more.
    fn end(&self) {
        self.made.say(usize::MAX);
        self.smooth.say(usize::MAX);
    }
}

/// What each row of a frame hands on: of each plane, if they are stored apart.
pub(crate) struct Borders {
    all: All,
    /// How many rows there are, of both fields if there are two.
    pub(crate) rows: usize,
    /// Which frames it is for.
    like: (Shape, Way),
}

enum All {
    Narrow(Vec<Border<u8>>),
    Wide(Vec<Border<u16>>),
}

fn borders<T: Blend>(shape: &Shape, rows: usize, pair: usize) -> Result<Vec<Border<T>>, Error> {
    let mut all = Vec::new();
    let count = rows.saturating_mul(shape.apart());
    all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..count {
        all.push(Border {
            made: Lane::new(shape, pair)?,
            smooth: Lane::new(shape, crate::frame::late(pair))?,
        });
    }
    Ok(all)
}

impl Borders {
    /// In the memory of others, if they are for frames like this one.
    pub(crate) fn new(shape: &Shape, way: Way, spare: Option<Self>) -> Result<Self, Error> {
        let like = (*shape, way);
        if let Some(mut own) = spare.filter(|own| own.like == like) {
            match &mut own.all {
                All::Narrow(own) => own.iter_mut().for_each(Border::clear),
                All::Wide(own) => own.iter_mut().for_each(Border::clear),
            }
            return Ok(own);
        }
        // (Fields have half the rows each.)
        let rows = shape.down.div_ceil(way.pair());
        let all = if shape.is_wide() {
            All::Wide(borders(shape, rows, way.pair())?)
        } else {
            All::Narrow(borders(shape, rows, way.pair())?)
        };
        Ok(Self { all, rows, like })
    }
}

/// Makes a row of a frame, or of a field of it, of which `first` comes first, and writes it: `whole` is what it is made of, if there is anything; if not, it is as the row of the other
/// field. The row has a number in the frame and, as `inner`, in its field.
///
/// # Errors
/// [`Error::OutOfMemory`]. The row is written all the same, so that no one waits for it; but nothing is in it.
pub(crate) fn make(
    (frame, first): (&Frame, Lines),
    whole: Option<&Whole<'_>>,
    rows: (usize, usize),
    (borders, makers): (&Borders, &mut Makers),
) -> Result<(), Error> {
    let Some(whole) = whole else {
        match &frame.planes {
            Planes::Narrow(own) => own.double(rows.1, first),
            Planes::Wide(own) => own.double(rows.1, first),
        }
        return Ok(());
    };
    let lines = whole.layout.lines;
    match (&frame.planes, &borders.all) {
        (Planes::Narrow(own), All::Narrow(all)) => {
            one(whole, own.of(lines), rows, (all, &mut makers.narrow))
        }
        (Planes::Wide(own), All::Wide(all)) => {
            one(whole, own.of(lines), rows, (all, &mut makers.wide))
        }
        // (Both are made for the same shape.)
        (Planes::Narrow(_), All::Wide(_)) | (Planes::Wide(_), All::Narrow(_)) => Ok(()),
    }
}

/// Makes a row, of all planes.
fn one<T: Blend + Smooth>(
    whole: &Whole<'_>,
    bands: &Bands<T>,
    (row, inner): (usize, usize),
    (borders, room): (&[Border<T>], &mut Option<Strip<T>>),
) -> Result<(), Error> {
    let shape = whole.shape;
    let pair = if whole.layout.is_mixed { 2 } else { 1 };
    let mut done = Ok(());
    if room.as_ref().is_none_or(|own| (own.shape, own.pair) != (shape, pair)) {
        *room = None;
        match Strip::new(shape, pair, bands.late) {
            Ok(own) => *room = Some(own),
            Err(why) => done = Err(why),
        }
    }
    let mut lines = bands.room(inner);
    let motion = whole.by.frame.motion.get();
    let planes = shape.apart();
    for which in 0..planes {
        let border = |row: usize| borders.get(row.wrapping_mul(planes).wrapping_add(which));
        let Some(below) = border(row) else { continue };
        let above = row.checked_sub(1).filter(|_| inner > 0).and_then(border);
        let read = whole.told.reads.get(which);
        let motion = motion.and_then(|own| own.get(which));
        if let (Some(strip), Some(read), Some(motion)) = (&mut *room, read, motion) {
            strip_of(whole, Plane { read, motion }, inner, (strip, above, below));
            for (plane, (to, from)) in (0..3usize).zip(lines.iter_mut().zip(&strip.planes)) {
                // (Of the last row there is more to write: all it has.)
                if !shape.is_apart || which == plane {
                    for (to, from) in to.iter_mut().zip(from) {
                        *to = *from;
                    }
                }
            }
        }
        below.end();
    }
    bands.put(inner, lines);
    done
}

/// Makes a row, or one plane of it, in a strip.
fn strip_of<T: Blend + Smooth>(
    whole: &Whole<'_>,
    plane: Plane<'_>,
    row: usize,
    (strip, above, below): (&mut Strip<T>, Option<&Border<T>>, &Border<T>),
) {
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
                above.made.copy(0, shape, strip, Copy::In);
            }
            above.made.copy(next, shape, strip, Copy::In);
        }
        make_row(whole, plane, strip, row, columns(piece));
        below.made.copy(piece, shape, strip, Copy::Out);
        below.made.say(piece.wrapping_add(1));
    }
    for piece in 0..pieces {
        if let Some(above) = above {
            above.smooth.wait(piece.wrapping_add(1));
            above.smooth.copy(piece, shape, strip, Copy::In);
        }
        smooth_row(whole, plane, strip, row, columns(piece));
        // (The next piece changes the last columns of this one still.)
        if let Some(before) = piece.checked_sub(1) {
            below.smooth.copy(before, shape, strip, Copy::Out);
            below.smooth.say(piece);
        }
    }
    if let Some(last) = pieces.checked_sub(1) {
        below.smooth.copy(last, shape, strip, Copy::Out);
        below.smooth.say(pieces);
    }
}

/// Whether all macroblocks of a picture are there.
pub(crate) fn is_all(read: &Read, layout: Layout, first: u32) -> bool {
    (0..layout.count()).all(|number| {
        let own = read.blocks.get(layout.place(number));
        own.is_some_and(|own| own.slice != NONE && own.slice >= first)
    })
}
