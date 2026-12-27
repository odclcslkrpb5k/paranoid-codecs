//! Pictures that others are made of: their samples, and the vectors that later ones take from them.

use crate::grid::{Kind, Map};
use crate::sets::Sequence;
use crate::slice::MOST;
use crate::vectors::{Motion, Old};
use crate::{Error, Format, at, many, renew, size};
use std::sync::OnceLock;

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
    fn planes(own: &Planes) -> Option<&[Vec<Self>; 3]>;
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

    fn planes(own: &Planes) -> Option<&[Vec<Self>; 3]> {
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

    fn planes(own: &Planes) -> Option<&[Vec<Self>; 3]> {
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

/// The planes of a picture, a row after the other.
pub(crate) enum Planes {
    Narrow([Vec<u8>; 3]),
    Wide([Vec<u16>; 3]),
}

/// The middle of all values.
fn blank<T: Sample>(shape: &Shape) -> Result<[Vec<T>; 3], Error> {
    let one = |plane: usize| {
        let (wide, high) = shape.plane(plane);
        let middle = 1u16.wrapping_shl(u32::from(shape.depth(plane)).wrapping_sub(1));
        many(wide.checked_mul(high).ok_or(Error::OutOfMemory)?, T::narrow(middle))
    };
    Ok([one(0)?, one(1)?, one(2)?])
}

impl Planes {
    pub(crate) fn new(shape: &Shape) -> Result<Self, Error> {
        Ok(if shape.is_wide() { Self::Wide(blank(shape)?) } else { Self::Narrow(blank(shape)?) })
    }
}

pub(crate) struct Frame {
    pub(crate) shape: Shape,
    pub(crate) planes: Planes,
    /// What later ones may take from it.
    pub(crate) old: Olds,
    /// All of it was there, and all that it is made of.
    pub(crate) is_whole: bool,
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

    /// No more will be read: whoever waits for a row has what there is of it.
    pub(crate) fn end(&self, map: Option<&Map>) -> Result<(), Error> {
        let mut told = Ok(());
        for (row, slot) in (0u32..u32::MAX).zip(&self.rows) {
            if let (Some(map), Ok(())) = (map, told) {
                told = self.tell(row, map);
            }
            // (It is set by now, unless there is no memory or no map.)
            let _is_set = slot.set(Vec::new());
        }
        told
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

    /// What the block is made of that has this sample; this waits for it.
    pub(crate) fn of(&self, (x, y): (u32, u32)) -> [Option<Old>; 2] {
        let Some(row) = self.rows.get(size(y.wrapping_shr(self.side))) else { return [None; 2] };
        let inside = y & 1u32.wrapping_shl(self.side).wrapping_sub(1);
        let from = inside.wrapping_shr(OLD_SIDE).wrapping_mul(self.across);
        let own = row.wait().get(size(from.wrapping_add(x.wrapping_shr(OLD_SIDE))));
        own.copied().unwrap_or([None; 2])
    }
}
