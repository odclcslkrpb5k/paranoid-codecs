//! What is known of a frame's blocks: beside its numbers all that is read of it.

use crate::transform::Placed;
use crate::{Error, at, renew, size};

/// How far a block's samples are from where it is, in eighths of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Vector {
    pub(crate) y: i16,
    pub(crate) x: i16,
}

/// How large a block is: the numbers of the specification, from 4 by 4 to 64 by 64 samples, each as wide as high, then higher, then wider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Size(u8);

/// See [`Size::fours`].
const FOURS: [(u8, u8); 13] = [
    (0, 0),
    (0, 1),
    (1, 0),
    (1, 1),
    (1, 2),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 2),
    (3, 3),
    (3, 4),
    (4, 3),
    (4, 4),
];

impl Size {
    /// Blocks of 8 by 8 samples, and the largest.
    pub(crate) const EIGHT: Self = Self(3);
    /// `BLOCK_16X16`.
    pub(crate) const SIXTEEN: Self = Self(6);
    pub(crate) const LARGEST: Self = Self(12);

    /// Its number.
    pub(crate) fn number(self) -> usize {
        self.0.into()
    }

    /// How many fours of samples it has across and down, as powers of two (`b_width_log2_lookup`, `b_height_log2_lookup`).
    #[inline]
    pub(crate) fn fours(self) -> (u32, u32) {
        let (wide, high) = at(&FOURS, self.number());
        (wide.into(), high.into())
    }

    /// How many eights of samples it reaches over, across and down.
    pub(crate) fn eights(self) -> (u32, u32) {
        let (wide, high) = self.fours();
        let one = |log2: u32| 1u32.wrapping_shl(log2.saturating_sub(1));
        (one(wide), one(high))
    }

    pub(crate) fn is_small(self) -> bool {
        self < Self::EIGHT
    }

    /// The part of a square one that a split leaves: half as high, half as wide, or both (`subsize_lookup`).
    pub(crate) fn split(self, high: bool, wide: bool) -> Self {
        Self(match (high, wide) {
            (false, false) => self.0,
            (true, false) => self.0.wrapping_sub(1),
            (false, true) => self.0.wrapping_sub(2),
            (true, true) => self.0.wrapping_sub(3),
        })
    }
}

/// How large the squares of a block's colours are; none if no block is like that of its colours (`uv_txsize_lookup`, §7.4.3).
pub(crate) fn colour_square(size: Size, square: u8, (x_by, y_by): (u32, u32)) -> Option<u8> {
    if size.is_small() {
        return Some(0);
    }
    let (wide, high) = size.fours();
    let (wide, high) = (wide.saturating_sub(x_by), high.saturating_sub(y_by));
    let most = u8::try_from(wide.min(high)).unwrap_or(0).min(3);
    (wide.abs_diff(high) < 2).then_some(square.min(most))
}

/// How samples are predicted from those above and at the left; the numbers are those of the specification (§7.4.5). Of these the mode where all are the mean of those (`DC_PRED`).
pub(crate) const MEAN: u8 = 0;
/// From here on modes are how a vector is told: as the first one that is near, as the second, none, or by how it differs from the first (§7.4.11).
pub(crate) const NEAREST: u8 = 10;
pub(crate) const NEAR: u8 = 11;
pub(crate) const NONE: u8 = 12;
pub(crate) const NEW: u8 = 13;

/// What is known of 8 by 8 samples of light.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Cell {
    /// The frames that it is made of, from 1; 0 for none. (The last of its four blocks, where it has more than one.)
    pub(crate) from: [u8; 2],
    pub(crate) vectors: [Vector; 2],
    pub(crate) size: Size,
    pub(crate) mode: u8,
    /// How large the squares are that differences are made in: 4 samples, and that as a power of two.
    pub(crate) square: u8,
    /// It has no numbers.
    pub(crate) skip: bool,
    /// The filter between samples.
    pub(crate) filter: u8,
    /// How strong the filter of its edges is.
    pub(crate) level: u8,
}

/// What is needed of a block to make its samples.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Block {
    /// Where it is, in eights of samples from the corner of its square of 64.
    pub(crate) x: u8,
    pub(crate) y: u8,
    pub(crate) size: Size,
    /// How large its squares are, of light and of colours.
    pub(crate) squares: [u8; 2],
    pub(crate) skip: bool,
    pub(crate) from: [u8; 2],
    pub(crate) filter: u8,
    /// How each of its four parts is predicted, and its colours.
    pub(crate) modes: [u8; 4],
    pub(crate) colours: u8,
    /// For each frame the vectors of its four parts.
    pub(crate) vectors: [[Vector; 4]; 2],
}

/// Where what belongs to a square of 64 begins.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Mark {
    pub(crate) blocks: usize,
    pub(crate) counts: usize,
    pub(crate) numbers: usize,
}

/// What there is to make for a column of tiles.
#[derive(Debug, Default)]
pub(crate) struct Works {
    pub(crate) blocks: Vec<Block>,
    /// How many numbers each square has, one after the other as they are made.
    pub(crate) counts: Vec<u16>,
    pub(crate) numbers: Vec<Placed>,
    /// For each square of 64, row after row, and at the end.
    pub(crate) marks: Vec<Mark>,
}

/// So much more room is made at once.
const MANY: usize = 4096;

/// One more, if there is memory.
pub(crate) fn push<T>(list: &mut Vec<T>, own: T) -> Result<(), Error> {
    if list.len() == list.capacity() {
        list.try_reserve(MANY).map_err(|_e| Error::OutOfMemory)?;
    }
    list.push(own);
    Ok(())
}

impl Works {
    /// Nothing is in it, and its memory stays.
    pub(crate) fn clear(&mut self) {
        self.blocks.clear();
        self.counts.clear();
        self.numbers.clear();
        self.marks.clear();
    }

    pub(crate) fn mark(&self) -> Mark {
        let (blocks, counts) = (self.blocks.len(), self.counts.len());
        Mark { blocks, counts, numbers: self.numbers.len() }
    }
}

/// A column of tiles, once it is read.
#[derive(Debug)]
pub(crate) struct Column {
    /// The eights of samples that it begins and ends with.
    pub(crate) from: u32,
    pub(crate) to: u32,
    pub(crate) works: Works,
}

/// A table with something for each 8 by 8 samples of a part of a frame.
#[derive(Debug, Default)]
pub(crate) struct Table<T> {
    pub(crate) wide: u32,
    pub(crate) high: u32,
    pub(crate) all: Vec<T>,
}

impl<T: Copy + Default> Table<T> {
    pub(crate) fn new(wide: u32, high: u32) -> Result<Self, Error> {
        Self::again(wide, high, Self::default())
    }

    /// The same in the memory of another.
    pub(crate) fn again(wide: u32, high: u32, gone: Self) -> Result<Self, Error> {
        let count = size(wide).checked_mul(size(high)).ok_or(Error::OutOfMemory)?;
        let mut all = gone.all;
        renew(&mut all, count, T::default())?;
        Ok(Self { wide, high, all })
    }

    /// What is there, or nothing outside.
    #[inline]
    pub(crate) fn get(&self, x: u32, y: u32) -> T {
        at(&self.all, size(y.wrapping_mul(self.wide).wrapping_add(x)))
    }

    /// So many in a row, as far as they are inside.
    pub(crate) fn row(&self, x: u32, y: u32, count: u32) -> &[T] {
        let count = count.min(self.wide.saturating_sub(x));
        let from = size(y.wrapping_mul(self.wide).wrapping_add(x));
        self.all.get(from..from.saturating_add(size(count))).unwrap_or_default()
    }

    /// Puts a part of it in its place, which has as many rows.
    pub(crate) fn put(&mut self, own: &Self, from: u32) {
        let rows = self.all.chunks_mut(size(self.wide).max(1));
        for (to, own) in rows.zip(own.all.chunks(size(own.wide).max(1))) {
            let to = to.get_mut(size(from)..size(from).saturating_add(own.len()));
            if let Some(to) = to {
                to.copy_from_slice(own);
            }
        }
    }

    /// Puts the same into some rows and columns, as far as they are inside.
    pub(crate) fn fill(&mut self, (x, y): (u32, u32), (wide, high): (u32, u32), own: T) {
        let wide = size(wide.min(self.wide.saturating_sub(x)));
        for y in y..y.saturating_add(high).min(self.high) {
            let from = size(y.wrapping_mul(self.wide).wrapping_add(x));
            self.all.get_mut(from..from.saturating_add(wide)).unwrap_or_default().fill(own);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Size;

    #[test]
    fn sizes_are_those_of_the_specification() {
        // §10.2: `b_width_log2_lookup`, `b_height_log2_lookup`, `num_8x8_blocks_wide_lookup`, `num_8x8_blocks_high_lookup`.
        let wide = [0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4];
        let high = [0, 1, 0, 1, 2, 1, 2, 3, 2, 3, 4, 3, 4];
        let eights = [1, 1, 1, 1, 1, 2, 2, 2, 4, 4, 4, 8, 8];
        let down = [1, 1, 1, 1, 2, 1, 2, 4, 2, 4, 8, 4, 8];
        for i in 0..13u8 {
            let at = usize::from(i);
            assert_eq!(Size(i).fours(), (wide[at], high[at]), "{i}");
            assert_eq!(Size(i).eights(), (eights[at], down[at]), "{i}");
        }
        // `subsize_lookup`: from 64 by 64 to 64 by 32, 32 by 64, and 32 by 32.
        let split = |high, wide| Size::LARGEST.split(high, wide).fours();
        assert_eq!(
            [split(true, false), split(false, true), split(true, true)],
            [(4, 3), (3, 4), (3, 3)]
        );
    }
}
