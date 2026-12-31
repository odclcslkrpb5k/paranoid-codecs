//! The planes of a frame that others are made of.

use crate::{Error, many};

/// One plane, a row after the other.
pub(crate) struct Plane {
    pub(crate) wide: usize,
    pub(crate) high: usize,
    pub(crate) samples: Vec<u8>,
}

impl Plane {
    fn new(wide: usize, high: usize) -> Result<Self, Error> {
        Ok(Self { wide, high, samples: many(wide.saturating_mul(high), MIDDLE)? })
    }

    /// Some samples from a place on, of each row or, for `step` 2, of every second. Outside there is what is at the edge.
    #[inline]
    pub(crate) fn some<const N: usize>(&self, x: isize, y: isize, step: usize) -> [[u8; N]; N] {
        let mut own = [[MIDDLE; N]; N];
        let inside = |at: isize, all: usize, step: usize| {
            usize::try_from(at).ok().filter(|at| at.saturating_add(N.wrapping_mul(step)) <= all)
        };
        if let (Some(x), Some(y)) = (inside(x, self.wide, 1), inside(y, self.high, step)) {
            let from = y.wrapping_mul(self.wide).wrapping_add(x);
            let rows = self.samples.get(from..).unwrap_or_default();
            let rows = rows.chunks(self.wide.wrapping_mul(step).max(1));
            for (to, row) in own.iter_mut().zip(rows) {
                *to = row.first_chunk().copied().unwrap_or(*to);
            }
            return own;
        }
        let near =
            |at: isize, all: usize| usize::try_from(at).unwrap_or(0).min(all.saturating_sub(1));
        let mut row = y;
        for to in &mut own {
            let from = near(row, self.high).wrapping_mul(self.wide);
            let line = self.samples.get(from..).unwrap_or_default();
            let mut column = x;
            for to in to {
                *to = line.get(near(column, self.wide)).copied().unwrap_or(MIDDLE);
                column = column.wrapping_add(1);
            }
            row = row.wrapping_add_unsigned(step);
        }
        own
    }

    /// Puts a block of 8 by 8 somewhere, in each row or in every second: what it was guessed to be, and what is told besides.
    #[inline]
    pub(crate) fn put(
        &mut self,
        (x, y): (usize, usize),
        step: usize,
        guess: &[[u8; 8]; 8],
        more: &[[i16; 8]; 8],
    ) {
        let from = y.wrapping_mul(self.wide).wrapping_add(x);
        let rows = self
            .samples
            .get_mut(from..)
            .unwrap_or_default()
            .chunks_mut(self.wide.wrapping_mul(step).max(1));
        for ((row, guess), more) in rows.zip(guess).zip(more) {
            let Some(row) = row.first_chunk_mut::<8>() else { continue };
            for ((to, guess), more) in row.iter_mut().zip(guess).zip(more) {
                let own = i16::from(*guess).saturating_add(*more);
                *to = u8::try_from(own.clamp(0, 255)).unwrap_or(0);
            }
        }
    }
}

/// What samples are that nothing is known of.
pub(crate) const MIDDLE: u8 = 128;

pub(crate) struct Frame {
    /// How many squares there are across and down.
    pub(crate) squares: (usize, usize),
    /// How light it is at 16 samples a square, and two colours at 8.
    pub(crate) planes: [Plane; 3],
    /// All of it was there, and all that it is made of.
    pub(crate) is_whole: bool,
}

impl Frame {
    pub(crate) fn new((wide, high): (usize, usize)) -> Result<Self, Error> {
        let one = |side: usize| Plane::new(wide.saturating_mul(side), high.saturating_mul(side));
        Ok(Self { squares: (wide, high), planes: [one(16)?, one(8)?, one(8)?], is_whole: false })
    }
}
