//! Frames as they are made: samples, and the vectors that later ones take from them.

use crate::grid::Motion;
use crate::sets::Sequence;
use crate::{Error, many};

/// The lowest 16 bits.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
pub(crate) fn short(own: i32) -> u16 {
    let [low, high, ..] = own.to_le_bytes();
    u16::from_le_bytes([low, high])
}

/// Each of some values, turned into another. (Not by the `map` of arrays: that reads them as one number, which it then takes to
/// pieces, where this becomes one instruction for all.)
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
pub(crate) fn each<A: Copy, B: Copy + Default, const N: usize>(
    from: &[A; N],
    by: impl Fn(A) -> B,
) -> [B; N] {
    let mut to = [B::default(); N];
    for (to, from) in to.iter_mut().zip(from) {
        *to = by(*from);
    }
    to
}

/// A sample: of 8 bits, or of up to 14 in 16.
pub(crate) trait Sample:
    Copy + Default + Into<i32> + PartialEq + Send + Sync + 'static
{
    /// The nearest there is, `most` being the largest.
    fn near(own: i32, most: i32) -> Self;
    /// As it is, in 16 bits; and back.
    fn wide(self) -> u16;
    fn narrow(own: u16) -> Self;
}

impl Sample for u8 {
    #[inline]
    fn near(own: i32, _: i32) -> Self {
        // (To a byte it is cut in one step.)
        own.clamp(0, 255).to_le_bytes()[0]
    }

    #[inline]
    fn wide(self) -> u16 {
        self.into()
    }

    #[inline]
    fn narrow(own: u16) -> Self {
        own.to_le_bytes()[0]
    }
}

impl Sample for u16 {
    #[inline]
    fn near(own: i32, most: i32) -> Self {
        let [low, high, ..] = own.clamp(0, most).to_le_bytes();
        Self::from_le_bytes([low, high])
    }

    #[inline]
    fn wide(self) -> u16 {
        self
    }

    #[inline]
    fn narrow(own: u16) -> Self {
        own
    }
}

/// How large the planes of a frame are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    /// In macroblocks.
    pub(crate) across: usize,
    pub(crate) down: usize,
    /// As [`Sequence::colours`]: 0 for those that are stored apart too, of which there are three planes all the same.
    pub(crate) colours: u8,
    pub(crate) is_apart: bool,
    pub(crate) depths: [u8; 2],
}

impl Shape {
    pub(crate) fn of(own: &Sequence) -> Self {
        let size = |own: u32| usize::try_from(own).unwrap_or(0);
        Self {
            across: size(own.across),
            down: size(own.down),
            colours: own.colours(),
            is_apart: own.is_apart,
            depths: own.depths,
        }
    }

    /// How many samples a macroblock has across and down in a plane.
    pub(crate) fn block(&self, plane: usize) -> (usize, usize) {
        match (plane, self.is_apart, self.colours) {
            (0, ..) | (_, true, _) | (_, _, 3) => (16, 16),
            (_, _, 1) => (8, 8),
            (_, _, 2) => (8, 16),
            _ => (0, 0),
        }
    }

    pub(crate) fn plane(&self, plane: usize) -> (usize, usize) {
        let (wide, high) = self.block(plane);
        (wide.saturating_mul(self.across), high.saturating_mul(self.down))
    }

    /// The largest value of a sample.
    pub(crate) fn most(&self, plane: usize) -> i32 {
        let depth = if plane == 0 || self.is_apart { self.depths[0] } else { self.depths[1] };
        1i32.wrapping_shl(depth.into()).wrapping_sub(1)
    }

    pub(crate) fn is_wide(&self) -> bool {
        self.depths[0] > 8 || self.depths[1] > 8
    }
}

pub(crate) type Three<T> = [Vec<T>; 3];

/// The planes of a frame.
#[derive(Debug)]
pub(crate) enum Planes {
    Narrow(Three<u8>),
    Wide(Three<u16>),
}

/// The middle of all values.
fn blank<T: Sample>(shape: &Shape) -> Result<Three<T>, Error> {
    let one = |plane: usize| {
        let (wide, high) = shape.plane(plane);
        let most = shape.most(plane);
        many(wide.saturating_mul(high), T::near(most.wrapping_shr(1).wrapping_add(1), most))
    };
    Ok([one(0)?, one(1)?, one(2)?])
}

impl Default for Planes {
    fn default() -> Self {
        Self::Narrow([Vec::new(), Vec::new(), Vec::new()])
    }
}

impl Planes {
    pub(crate) fn new(shape: &Shape) -> Result<Self, Error> {
        Ok(if shape.is_wide() { Self::Wide(blank(shape)?) } else { Self::Narrow(blank(shape)?) })
    }
}

#[derive(Debug, Default)]
pub(crate) struct Frame {
    pub(crate) shape: Shape,
    pub(crate) planes: Planes,
    /// Of all planes, or of each if they are stored apart.
    pub(crate) motion: [Vec<Motion>; 3],
    /// Its two fields are pictures of their own.
    pub(crate) is_apart: bool,
}
