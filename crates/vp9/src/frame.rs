//! Samples, and the planes of a frame that others are made of.

use crate::bands::Bands;
use crate::read::{Drawn, Left};
use crate::transform::Number;
use crate::{Error, Format, size};
use std::sync::{Mutex, OnceLock};

/// A sample: of 8 bits, or of up to 12 in 16.
pub(crate) trait Sample: Copy + Default + PartialEq + Send + Sync + 'static {
    /// What numbers are kept in while they are made into differences.
    type Number: Number;
    fn wide(self) -> i16;
    /// The lowest bits of one that is known to be a sample.
    fn cut(own: i16) -> Self;
    /// With a difference, `most` being the largest sample.
    fn plus(self, own: Self::Number, most: i16) -> Self;
    /// `W` samples in a line, each made of eight from its own on, each multiplied by its own of 128ths.
    fn across<const W: usize>(own: &[Self], by: &Taps, most: i16, to: &mut [i16; W]);
    /// The same of samples below each other.
    fn down<const W: usize>(own: &[[i16; ACROSS]; 8], by: &Taps, most: i16, to: &mut [i16; W]);
    /// Eight lines as columns.
    fn turned(own: &[[Self; 8]; 8], to: &mut [[Self; 8]; 8]);
    fn planes(own: &Planes) -> Option<&Bands<Self>>;
}

/// The most samples that are made at a time.
pub(crate) const ACROSS: usize = 16;
/// By what each of eight samples is multiplied: as often as samples are made at a time, so that a compiler sees that both are of 16 bits.
pub(crate) type Taps = [[i16; ACROSS]; 8];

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

/// One of a list, or nothing of its kind where there is none.
#[inline]
fn at<T: Copy + Default>(list: &[T], i: usize) -> T {
    list.get(i).copied().unwrap_or_default()
}

/// So much is added to sums of 16 bits, that none is less than nothing: they are from -13,770 to 46,410 (the sharpest filter, halfway), so that all fit.
/// With it 64, for rounding.
const RAISED: i16 = (1 << 14) + 64;
/// The same once 7 bits are cut off.
const LOWERED: i16 = 1 << 7;

/// A sum of 16 bits, with what it was raised by, as a sample of 8.
#[inline]
fn settle(sum: i16) -> i16 {
    let own = sum.cast_unsigned().wrapping_shr(7).cast_signed();
    own.wrapping_sub(LOWERED).clamp(0, 255)
}

impl Sample for u8 {
    type Number = i16;

    #[inline]
    fn wide(self) -> i16 {
        self.into()
    }

    #[inline]
    fn cut(own: i16) -> Self {
        own.to_le_bytes()[0]
    }

    #[inline]
    fn plus(self, own: i16, _: i16) -> Self {
        // (To a byte it is cut in one step.)
        i16::from(self).saturating_add(own).clamp(0, 255).to_le_bytes()[0]
    }

    #[inline]
    fn across<const W: usize>(own: &[Self], by: &Taps, _: i16, to: &mut [i16; W]) {
        // (So that it is looked only once whether they are there.)
        let Some(own) = own.get(..W.wrapping_add(7)) else { return };
        for (i, to) in (0..W).zip(to) {
            let mut sum = RAISED;
            for (from, by) in (0..8).zip(by) {
                let own = at(own, i.wrapping_add(from)).wide();
                sum = sum.wrapping_add(own.wrapping_mul(at(by, i)));
            }
            *to = settle(sum);
        }
    }

    #[inline]
    fn down<const W: usize>(own: &[[i16; ACROSS]; 8], by: &Taps, _: i16, to: &mut [i16; W]) {
        for (i, to) in (0..W).zip(to) {
            let mut sum = RAISED;
            for (row, by) in own.iter().zip(by) {
                sum = sum.wrapping_add(at(row, i).wrapping_mul(at(by, i)));
            }
            *to = settle(sum);
        }
    }

    // (Never put in the place of its call: there what is done with each sample next would be done bit by bit.)
    #[inline(never)]
    #[expect(clippy::many_single_char_names, reason = "eight lines")]
    fn turned(own: &[[Self; 8]; 8], to: &mut [[Self; 8]; 8]) {
        // Quarters change places, then quarters of these, then samples: many at once, as each line is one number.
        let swap = |one: u64, other: u64, shift: u32, mask: u64| {
            let by = (one.wrapping_shr(shift) ^ other) & mask;
            (one ^ by.wrapping_shl(shift), other ^ by)
        };
        let [a, b, c, d, e, f, g, h] = own.map(u64::from_le_bytes);
        let four = |one, other| swap(one, other, 32, 0xFFFF_FFFF);
        let ((a, e), (b, f), (c, g), (d, h)) = (four(a, e), four(b, f), four(c, g), four(d, h));
        let two = |one, other| swap(one, other, 16, 0xFFFF_0000_FFFF);
        let ((a, c), (b, d), (e, g), (f, h)) = (two(a, c), two(b, d), two(e, g), two(f, h));
        let one = |one, other| swap(one, other, 8, 0xFF_00FF_00FF_00FF);
        let ((a, b), (c, d), (e, f), (g, h)) = (one(a, b), one(c, d), one(e, f), one(g, h));
        *to = [a, b, c, d, e, f, g, h].map(u64::to_le_bytes);
    }

    fn planes(own: &Planes) -> Option<&Bands<Self>> {
        if let Planes::Narrow(own) = own { Some(own) } else { None }
    }
}

/// A sum of 32 bits as a sample of up to 12.
#[inline]
fn settle_wide(sum: i32, most: i16) -> i16 {
    short(sum.wrapping_add(64).wrapping_shr(7)).max(0).min(most)
}

impl Sample for u16 {
    type Number = i32;

    #[inline]
    fn wide(self) -> i16 {
        self.cast_signed()
    }

    #[inline]
    fn cut(own: i16) -> Self {
        own.cast_unsigned()
    }

    #[inline]
    fn plus(self, own: i32, most: i16) -> Self {
        let own = i32::from(self).saturating_add(own).max(0).min(most.into());
        short(own).cast_unsigned()
    }

    #[inline]
    fn across<const W: usize>(own: &[Self], by: &Taps, most: i16, to: &mut [i16; W]) {
        let Some(own) = own.get(..W.wrapping_add(7)) else { return };
        for (i, to) in (0..W).zip(to) {
            let mut sum = 0i32;
            for (from, by) in (0..8).zip(by) {
                let own = i32::from(at(own, i.wrapping_add(from)).wide());
                sum = sum.wrapping_add(own.wrapping_mul(i32::from(at(by, i))));
            }
            *to = settle_wide(sum, most);
        }
    }

    #[inline]
    fn down<const W: usize>(own: &[[i16; ACROSS]; 8], by: &Taps, most: i16, to: &mut [i16; W]) {
        for (i, to) in (0..W).zip(to) {
            let mut sum = 0i32;
            for (row, by) in own.iter().zip(by) {
                let own = i32::from(at(row, i));
                sum = sum.wrapping_add(own.wrapping_mul(i32::from(at(by, i))));
            }
            *to = settle_wide(sum, most);
        }
    }

    fn turned(own: &[[Self; 8]; 8], to: &mut [[Self; 8]; 8]) {
        for (i, to) in (0usize..8).zip(to) {
            for (to, own) in to.iter_mut().zip(own) {
                *to = at(own, i);
            }
        }
    }

    fn planes(own: &Planes) -> Option<&Bands<Self>> {
        if let Planes::Wide(own) = own { Some(own) } else { None }
    }
}

/// How large the planes of a frame are, and what is in them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Shape {
    pub(crate) format: Format,
    /// In samples of light.
    pub(crate) size: (u32, u32),
}

impl Shape {
    /// How many samples a plane has across and down.
    pub(crate) fn plane(&self, plane: usize) -> (usize, usize) {
        let (x_by, y_by) = self.format.shifts(plane);
        let part = |own: u32, by: u32| size(own.div_ceil(1u32.wrapping_shl(by)));
        (part(self.size.0, x_by), part(self.size.1, y_by))
    }

    /// Whether planes of one have room for those of the other, and no more.
    pub(crate) fn is_like(&self, other: &Self) -> bool {
        self.size == other.size && self.format.is_like(other.format)
    }

    /// How many blocks of 8 by 8 samples it has across and down.
    pub(crate) fn eights(&self) -> (u32, u32) {
        (self.size.0.div_ceil(8), self.size.1.div_ceil(8))
    }

    /// The same of squares of 64.
    pub(crate) fn squares(&self) -> (u32, u32) {
        (self.size.0.div_ceil(64), self.size.1.div_ceil(64))
    }

    pub(crate) fn pixels(&self) -> u64 {
        u64::from(self.size.0).saturating_mul(self.size.1.into())
    }

    /// The largest sample.
    pub(crate) fn most(&self) -> i16 {
        1i16.wrapping_shl(self.format.depth.into()).wrapping_sub(1)
    }
}

/// The planes of a frame.
#[derive(Debug)]
pub(crate) enum Planes {
    Narrow(Bands<u8>),
    Wide(Bands<u16>),
}

impl Planes {
    /// Those of a frame that is still to be made: in the memory of another, if there is one that is like it.
    pub(crate) fn new(shape: &Shape, gone: Option<Self>) -> Result<Self, Error> {
        let is_wide = shape.format.depth > 8;
        Ok(match gone {
            Some(Self::Narrow(own)) if !is_wide => Self::Narrow(Bands::new(shape, Some(own))?),
            Some(Self::Wide(own)) if is_wide => Self::Wide(Bands::new(shape, Some(own))?),
            _ if is_wide => Self::Wide(Bands::new(shape, None)?),
            _ => Self::Narrow(Bands::new(shape, None)?),
        })
    }
}

/// The samples of a frame, which may still be made.
#[derive(Debug)]
pub(crate) struct Shown {
    pub(crate) shape: Shape,
    pub(crate) planes: Planes,
    /// Once it is made: all of it was there, and all that it is made of.
    pub(crate) is_whole: OnceLock<bool>,
}

/// What a frame leaves once it is read, which it may not be yet.
#[derive(Default)]
pub(crate) struct Leaves {
    pub(crate) left: OnceLock<Left>,
    /// What its samples are made from, if they are wanted next, until they are.
    pub(crate) drawn: Mutex<Option<Drawn>>,
    pub(crate) is_whole: OnceLock<bool>,
}

/// What is held of a frame.
#[expect(clippy::large_enum_variant, reason = "a `Box` ends the program where there is no memory")]
pub(crate) enum Frame {
    Leaves(Leaves),
    Shown(Shown),
}
