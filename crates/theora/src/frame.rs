//! The planes of a frame that others are made of.

use crate::layout::Layout;
use crate::{Error, many};

/// A plane: rows of samples one after the other, the lowest first, as Theora counts them.
#[derive(Clone, Debug, Default)]
pub(crate) struct Plane {
    pub(crate) wide: usize,
    pub(crate) high: usize,
    pub(crate) samples: Vec<u8>,
}

/// What samples are that nothing is known of.
pub(crate) const MIDDLE: u8 = 128;

#[derive(Debug)]
pub(crate) struct Frame {
    pub(crate) planes: [Plane; 3],
    /// All of it was there, and all that it is made of.
    pub(crate) is_whole: bool,
}

impl Frame {
    pub(crate) fn new(layout: &Layout) -> Result<Self, Error> {
        let mut own = Self { planes: Default::default(), is_whole: false };
        for (to, from) in own.planes.iter_mut().zip(&layout.planes) {
            let (wide, high) = (from.wide.saturating_mul(8), from.high.saturating_mul(8));
            *to = Plane { wide, high, samples: many(wide.saturating_mul(high), MIDDLE)? };
        }
        Ok(own)
    }
}

impl Plane {
    /// A block of samples: outside of the plane they are as those at its edge.
    #[inline]
    pub(crate) fn block(&self, column: isize, row: isize) -> [[u8; 8]; 8] {
        let mut own = [[0; 8]; 8];
        let (last, top) = (self.wide.wrapping_sub(1), self.high.wrapping_sub(1));
        let at = usize::try_from(column).ok().filter(|own| own.wrapping_add(7) <= last);
        for (to, more) in own.iter_mut().zip(0isize..) {
            let y = usize::try_from(row.wrapping_add(more)).unwrap_or(0).min(top);
            let from = y.wrapping_mul(self.wide);
            if let Some(at) = at {
                let line = self.samples.get(from.wrapping_add(at)..).unwrap_or_default();
                *to = line.first_chunk().copied().unwrap_or(*to);
                continue;
            }
            for (to, more) in to.iter_mut().zip(0isize..) {
                let x = usize::try_from(column.wrapping_add(more)).unwrap_or(0).min(last);
                *to = self.samples.get(from.wrapping_add(x)).copied().unwrap_or(MIDDLE);
            }
        }
        own
    }
}
