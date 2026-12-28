//! Pictures that others are made of: their samples, and the vectors that later ones take from them.

use crate::grid::{Kind, Map};
use crate::sets::Sequence;
use crate::slice::MOST;
use crate::vectors::{Motion, Old};
use crate::{Error, Format, at, many, renew, size};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Vectors are kept of one block of so many samples a side, as a power of two (§8.5.3.2.8).
const OLD_SIDE: u32 = 4;

/// The lowest 16 bits.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples, that is only as fast as it is if this is in it"
)]
#[inline(always)]
pub(crate) fn short(own: i32) -> i16 {
    let [low, high, ..] = own.to_le_bytes();
    i16::from_le_bytes([low, high])
}

/// By what each of `N` samples in a line is multiplied: as often as samples are made at a time, so that a compiler sees that both are of 16
/// bits.
pub(crate) type Taps<const N: usize> = [[i16; ACROSS]; N];
/// The most samples that are made at a time.
pub(crate) const ACROSS: usize = 16;

/// A sample: of 8 bits, or of up to 12 in 16.
pub(crate) trait Sample:
    Copy + Default + Into<i32> + PartialEq + Send + Sync + 'static
{
    /// The nearest there is, `most` being the largest.
    fn near(own: i32, most: i32) -> Self;
    /// The same of a number of 16 bits.
    fn near_short(own: i16, most: i16) -> Self;
    /// As it is, in 16 bits; and back.
    fn wide(self) -> i16;
    fn narrow(own: u16) -> Self;
    /// The lowest bits of one that is known to be a sample.
    fn cut(own: i32) -> Self;
    /// `W` samples in a line, each the sum of `N` from its own on, each multiplied by its own number.
    fn across<const W: usize, const N: usize>(
        own: &[Self],
        by: &Taps<N>,
        shift: u32,
        to: &mut [i16; W],
    );
    /// The same of samples below each other, that are not made of others.
    fn down<const W: usize, const N: usize>(
        own: &[[i16; W]; N],
        by: &Taps<N>,
        shift: u32,
        to: &mut [i16; W],
    );
    fn planes(own: &Planes) -> Option<&Bands<Self>>;
}

/// Sums of `N` lines of 32 bits, with `shift` cut off. (Each is put where it belongs at once: so a compiler sees that they are alike, and
/// makes some at a time.)
#[inline]
pub(crate) fn sum_long<const W: usize, const N: usize>(
    own: &[[i16; W]; N],
    by: &Taps<N>,
    shift: u32,
    to: &mut [i16; W],
) {
    for (i, to) in (0..W).zip(to) {
        let mut sum = 0i32;
        for (row, by) in own.iter().zip(by) {
            sum = sum.wrapping_add(i32::from(at(row, i)).wrapping_mul(i32::from(at(by, i))));
        }
        *to = short(sum.wrapping_shr(shift));
    }
}

impl Sample for u8 {
    #[inline]
    fn near(own: i32, _: i32) -> Self {
        // (To a byte it is cut in one step.)
        own.clamp(0, 255).to_le_bytes()[0]
    }

    #[inline]
    fn near_short(own: i16, _: i16) -> Self {
        own.clamp(0, 255).to_le_bytes()[0]
    }

    #[inline]
    fn wide(self) -> i16 {
        self.into()
    }

    #[inline]
    fn narrow(own: u16) -> Self {
        own.to_le_bytes()[0]
    }

    #[inline]
    fn cut(own: i32) -> Self {
        own.to_le_bytes()[0]
    }

    #[inline]
    fn across<const W: usize, const N: usize>(
        own: &[Self],
        by: &Taps<N>,
        _: u32,
        to: &mut [i16; W],
    ) {
        // (So that it is looked only once whether they are there.)
        let Some(own) = own.get(..W.wrapping_add(N).wrapping_sub(1)) else { return };
        // (Of 8 bits sums are of 16: 88 times 255 at the most, and nothing is cut off.)
        for (i, to) in (0..W).zip(to) {
            let mut sum = 0i16;
            for (from, by) in (0..N).zip(by) {
                sum =
                    sum.wrapping_add(at(own, i.wrapping_add(from)).wide().wrapping_mul(at(by, i)));
            }
            *to = sum;
        }
    }

    #[inline]
    fn down<const W: usize, const N: usize>(
        own: &[[i16; W]; N],
        by: &Taps<N>,
        _: u32,
        to: &mut [i16; W],
    ) {
        for (i, to) in (0..W).zip(to) {
            let mut sum = 0i16;
            for (row, by) in own.iter().zip(by) {
                sum = sum.wrapping_add(at(row, i).wrapping_mul(at(by, i)));
            }
            *to = sum;
        }
    }

    fn planes(own: &Planes) -> Option<&Bands<Self>> {
        if let Planes::Narrow(own) = own { Some(own) } else { None }
    }
}

impl Sample for u16 {
    #[inline]
    fn near(own: i32, most: i32) -> Self {
        let [low, high, ..] = own.max(0).min(most).to_le_bytes();
        Self::from_le_bytes([low, high])
    }

    #[inline]
    fn near_short(own: i16, most: i16) -> Self {
        own.max(0).min(most).cast_unsigned()
    }

    #[inline]
    fn wide(self) -> i16 {
        self.cast_signed()
    }

    #[inline]
    fn narrow(own: u16) -> Self {
        own
    }

    #[inline]
    fn cut(own: i32) -> Self {
        short(own).cast_unsigned()
    }

    #[inline]
    fn across<const W: usize, const N: usize>(
        own: &[Self],
        by: &Taps<N>,
        shift: u32,
        to: &mut [i16; W],
    ) {
        let Some(own) = own.get(..W.wrapping_add(N).wrapping_sub(1)) else { return };
        for (i, to) in (0..W).zip(to) {
            let mut sum = 0i32;
            for (from, by) in (0..N).zip(by) {
                let own = i32::from(at(own, i.wrapping_add(from)).wide());
                sum = sum.wrapping_add(own.wrapping_mul(i32::from(at(by, i))));
            }
            *to = short(sum.wrapping_shr(shift));
        }
    }

    #[inline]
    fn down<const W: usize, const N: usize>(
        own: &[[i16; W]; N],
        by: &Taps<N>,
        shift: u32,
        to: &mut [i16; W],
    ) {
        sum_long(own, by, shift, to);
    }

    fn planes(own: &Planes) -> Option<&Bands<Self>> {
        if let Planes::Wide(own) = own { Some(own) } else { None }
    }
}

/// How large the planes of a picture are, and what is in them.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Shape {
    pub(crate) format: Format,
    /// In samples of light.
    pub(crate) size: (u32, u32),
}

impl Shape {
    pub(crate) fn of(own: &Sequence) -> Self {
        Self { format: own.format, size: own.size }
    }

    /// Whether blocks of a picture of this shape can be taken from one of that.
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        self.size == other.size && self.format.is_like(&other.format)
    }

    pub(crate) fn depth(&self, plane: usize) -> u8 {
        if plane == 0 { self.format.depth } else { self.format.colour_depth }
    }

    /// How many planes there are.
    pub(crate) fn count(&self) -> usize {
        if self.format.grey { 1 } else { 3 }
    }

    /// How many samples a plane has across and down.
    pub(crate) fn plane(&self, plane: usize) -> (usize, usize) {
        if plane >= self.count() {
            return (0, 0);
        }
        let (x_by, y_by) = self.format.shifts(plane);
        (size(self.size.0.wrapping_shr(x_by)), size(self.size.1.wrapping_shr(y_by)))
    }

    pub(crate) fn is_wide(&self) -> bool {
        self.format.depth > 8 || self.format.colour_depth > 8
    }
}

/// The last lines of a row of the largest squares are written with the next one, as its upper edge changes some of them, and their offsets look
/// at the one after: so many.
pub(crate) const LATE: usize = 4;

/// So many lines of all planes, a row after the other: as many as a row of the largest squares has, from [`LATE`] lines before it on.
pub(crate) type Lines<T> = [Vec<T>; 3];

/// Lines of a picture, which are written all at once: others that are made of them at the same time wait for them.
struct Band<T> {
    /// Memory for them, until they are written.
    room: Mutex<Lines<T>>,
    made: OnceLock<Lines<T>>,
}

/// The planes of a picture.
pub(crate) struct Bands<T> {
    /// (Before the first line of the picture there are [`LATE`] that mean nothing.)
    all: Vec<Band<T>>,
    /// How many samples a row of each plane has.
    wide: [usize; 3],
    /// How many lines a band has of each plane, as a power of two.
    high: [u32; 3],
}

impl<T: Sample> Bands<T> {
    /// `side` is that of the largest squares, as a power of two.
    fn new(shape: &Shape, side: u32) -> Result<Self, Error> {
        let count = size(shape.size.1.div_ceil(1u32.wrapping_shl(side)));
        let high = [0, 1, 2].map(|plane| side.wrapping_sub(shape.format.shifts(plane).1));
        let mut bands = Vec::new();
        bands.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for band in 0..count {
            let one = |plane: usize| {
                let (wide, all) = shape.plane(plane);
                let each = 1usize.wrapping_shl(at(&high, plane));
                let is_last = band.wrapping_add(1) == count;
                let rest = all.saturating_add(LATE).saturating_sub(band.wrapping_mul(each));
                let lines = if is_last { rest } else { each };
                many(wide.checked_mul(lines).ok_or(Error::OutOfMemory)?, T::default())
            };
            let room = Mutex::new([one(0)?, one(1)?, one(2)?]);
            bands.push(Band { room, made: OnceLock::new() });
        }
        Ok(Self { all: bands, wide: [0, 1, 2].map(|plane| shape.plane(plane).0), high })
    }

    /// Memory for a band, for whoever writes it.
    pub(crate) fn room(&self, band: usize) -> Lines<T> {
        let Some(own) = self.all.get(band) else { return Lines::default() };
        std::mem::take(&mut *own.room.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// A band is written: now others can be made of it.
    pub(crate) fn put(&self, band: usize, lines: Lines<T>) {
        if let Some(own) = self.all.get(band) {
            // (Each is written once.)
            let _it_is_empty = own.made.set(lines);
        }
    }

    /// Samples of a plane from the first of a line on, to the end of its band; this waits for them.
    #[inline]
    pub(crate) fn lines(&self, plane: usize, y: usize) -> &[T] {
        let high = at(&self.high, plane);
        let y = y.wrapping_add(LATE);
        // (The last band goes on to the end.)
        let band = y.wrapping_shr(high).min(self.all.len().saturating_sub(1));
        let Some(own) = self.all.get(band) else { return &[] };
        let from = y.wrapping_sub(band.wrapping_shl(high)).wrapping_mul(at(&self.wide, plane));
        own.made.wait().get(plane).and_then(|own| own.get(from..)).unwrap_or_default()
    }

    /// How many lines there are from one on, to the end of its band.
    #[inline]
    pub(crate) fn count(&self, plane: usize, y: usize) -> usize {
        let high = at(&self.high, plane);
        let y = y.wrapping_add(LATE);
        let band = y.wrapping_shr(high);
        if band.wrapping_add(1) >= self.all.len() {
            return usize::MAX;
        }
        band.wrapping_add(1).wrapping_shl(high).wrapping_sub(y)
    }

    /// One line of a plane.
    #[inline]
    pub(crate) fn line(&self, plane: usize, y: usize) -> &[T] {
        self.lines(plane, y).get(..at(&self.wide, plane)).unwrap_or_default()
    }

    /// All bands can be written again.
    fn clear(&mut self) {
        for own in &mut self.all {
            if let Some(lines) = own.made.take() {
                *own.room.get_mut().unwrap_or_else(PoisonError::into_inner) = lines;
            }
        }
    }
}

pub(crate) enum Planes {
    Narrow(Bands<u8>),
    Wide(Bands<u16>),
}

pub(crate) struct Frame {
    pub(crate) shape: Shape,
    /// The side of the largest squares, as a power of two.
    side: u32,
    pub(crate) planes: Planes,
    /// What later ones may take from it.
    pub(crate) old: Olds,
    /// Once it is made: all of it was there, and all that it is made of.
    pub(crate) is_whole: OnceLock<bool>,
}

impl Frame {
    /// One that is still to be made, and is shown at `order`: in the memory of another, if there is one that is as large.
    pub(crate) fn new(own: &Sequence, order: i32, spare: Option<Self>) -> Result<Self, Error> {
        let (shape, side) = (Shape::of(own), own.blocks.1);
        let old = Olds::new(own, order)?;
        if let Some(mut own) = spare.filter(|own| own.shape == shape && own.side == side) {
            match &mut own.planes {
                Planes::Narrow(own) => own.clear(),
                Planes::Wide(own) => own.clear(),
            }
            (own.old, own.is_whole) = (old, OnceLock::new());
            return Ok(own);
        }
        let planes = if shape.is_wide() {
            Planes::Wide(Bands::new(&shape, side)?)
        } else {
            Planes::Narrow(Bands::new(&shape, side)?)
        };
        Ok(Self { shape, side, planes, old, is_whole: OnceLock::new() })
    }
}

/// The pictures of a slice's lists: when each is shown, and whether it is of long before.
pub(crate) type Turns = [[(i32, bool); MOST]; 2];

/// What each 16th column of a row of the largest squares is made of, by its two lists, a row of 16 samples after the other; nothing where the
/// picture is made of no others.
type Row = Vec<[Option<Old>; 2]>;

/// The vectors of a picture, for later ones: each row of the largest squares once it is read, so that others can be read at the same time that
/// follow it by a row.
#[derive(Default)]
pub(crate) struct Olds {
    rows: Vec<OnceLock<Row>>,
    across: u32,
    /// The side of the largest squares, as a power of two.
    side: u32,
    /// When the picture is shown.
    order: i32,
}

impl Olds {
    /// Of a picture that is to be read.
    pub(crate) fn new(own: &Sequence, order: i32) -> Result<Self, Error> {
        let side = own.blocks.1;
        let across = own.size.0.div_ceil(1u32.wrapping_shl(OLD_SIDE));
        let count = size(own.size.1.div_ceil(1u32.wrapping_shl(side)));
        let mut rows = Vec::new();
        rows.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        rows.resize_with(count, OnceLock::new);
        Ok(Self { rows, across, side, order })
    }

    /// A row of the largest squares is read, or no more of it will be.
    pub(crate) fn tell(&self, row: u32, map: &Map) -> Result<(), Error> {
        let Some(slot) = self.rows.get(size(row)) else { return Ok(()) };
        if slot.get().is_some() {
            return Ok(());
        }
        let _it_is_empty = slot.set(self.row(row, map)?);
        Ok(())
    }

    /// No more will be read: of each row there is what there is.
    pub(crate) fn end(&self, map: &Map) -> Result<(), Error> {
        for (row, _) in (0u32..u32::MAX).zip(&self.rows) {
            self.tell(row, map)?;
        }
        Ok(())
    }

    fn row(&self, row: u32, map: &Map) -> Result<Row, Error> {
        let mut all = Vec::new();
        if map.lists.is_empty() {
            return Ok(all);
        }
        let top = row.wrapping_shl(self.side);
        let bottom = top.wrapping_add(1u32.wrapping_shl(self.side)).min(map.high.wrapping_mul(4));
        let lines = bottom.wrapping_sub(top).div_ceil(1u32.wrapping_shl(OLD_SIDE));
        renew(&mut all, size(self.across.saturating_mul(lines)), [None; 2])?;
        for (y, own) in (0..lines).zip(all.chunks_exact_mut(size(self.across.max(1)))) {
            for (x, slot) in (0..self.across).zip(own) {
                let place = (x.wrapping_shl(OLD_SIDE), top.wrapping_add(y.wrapping_shl(OLD_SIDE)));
                if map.cell(place.0, place.1).kind == Kind::Own {
                    continue;
                }
                let Some(turns) = map.turns(place) else { continue };
                let Motion { vectors, which } = map.motion(place.0, place.1);
                let own = vectors.iter().zip(which).zip(turns);
                for (slot, ((&by, which), turns)) in slot.iter_mut().zip(own) {
                    *slot = which.map(|which| {
                        let (other, is_long) = at(turns, which.into());
                        Old { by, later: self.order.wrapping_sub(other), is_long }
                    });
                }
            }
        }
        Ok(all)
    }

    /// Whether a row of the largest squares is read, or never will be.
    pub(crate) fn has(&self, row: u32) -> bool {
        self.rows.get(size(row)).is_none_or(|own| own.get().is_some())
    }

    /// What the block is made of that has this sample. (Its row is there: see [`Self::has`].)
    pub(crate) fn of(&self, (x, y): (u32, u32)) -> [Option<Old>; 2] {
        let Some(row) = self.rows.get(size(y.wrapping_shr(self.side))) else { return [None; 2] };
        let inside = y & 1u32.wrapping_shl(self.side).wrapping_sub(1);
        let from = inside.wrapping_shr(OLD_SIDE).wrapping_mul(self.across);
        let own =
            row.get().and_then(|own| own.get(size(from.wrapping_add(x.wrapping_shr(OLD_SIDE)))));
        own.copied().unwrap_or([None; 2])
    }
}
