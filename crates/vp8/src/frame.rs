//! The planes of a frame that others are made of.

use crate::{Error, many};

/// The planes of a frame, a row after the other: how light it is at 16 samples a square, and two colours at 8.
pub(crate) struct Planes {
    /// How many squares there are across and down.
    pub(crate) squares: (usize, usize),
    pub(crate) all: [Vec<u8>; 3],
}

/// What samples are that nothing is known of.
pub(crate) const MIDDLE: u8 = 128;

/// How many samples of a plane a square has across, and down.
pub(crate) fn side(plane: usize) -> usize {
    if plane > 0 { 8 } else { 16 }
}

impl Planes {
    pub(crate) fn new((wide, high): (usize, usize)) -> Result<Self, Error> {
        let one = |plane: usize| {
            let side = side(plane);
            let long = wide.saturating_mul(side).saturating_mul(high.saturating_mul(side));
            many(long, MIDDLE)
        };
        Ok(Self { squares: (wide, high), all: [one(0)?, one(1)?, one(2)?] })
    }

    /// How many samples a row of a plane has.
    pub(crate) fn stride(&self, plane: usize) -> usize {
        self.squares.0.wrapping_mul(side(plane))
    }
}

pub(crate) struct Frame {
    pub(crate) planes: Planes,
    /// All of it was there, and all that it is made of.
    pub(crate) is_whole: bool,
}
