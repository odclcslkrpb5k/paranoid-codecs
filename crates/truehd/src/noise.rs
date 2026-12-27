//! Noise, which was taken from the sound before it was stored, so that adding it again leaves none.

use crate::head::{CHANNELS, Head};
use crate::part::Part;

/// Places in the noise of an access unit, at the most.
const LONG: usize = 256;

/// The noise of an access unit, out of a table.
#[derive(Clone, Debug)]
pub(crate) struct Noise {
    all: [i8; LONG],
    /// How many places are used, less 1: they are a power of 2.
    last: usize,
}

/// Where in it the noise of a step is.
#[derive(Clone, Debug)]
pub(crate) struct Table<'a> {
    own: &'a Noise,
    at: usize,
    step: usize,
}

impl Table<'_> {
    pub(crate) fn next(&mut self) -> i8 {
        let own = self.own.all.get(self.at & self.own.last).copied().unwrap_or(0);
        self.at = (self.at & self.own.last).wrapping_add(self.step);
        own
    }
}

impl Noise {
    pub(crate) const NEW: Self = Self { all: [0; LONG], last: 0 };

    /// Where the noise of a step is, by how many steps there are from it on.
    pub(crate) fn table(&self, left: usize) -> Table<'_> {
        Table { own: self, at: left, step: left.wrapping_mul(2).wrapping_add(1) }
    }

    /// Makes the noise of an access unit: in the table, or as two channels after the others.
    pub(crate) fn make(&mut self, part: &mut Part, head: &Head, rows: &mut [[i32; CHANNELS]]) {
        let mut seed = part.seed;
        if part.has_table {
            self.last = head.samples.wrapping_mul(8).wrapping_div(5).wrapping_sub(1);
            for to in self.all.iter_mut().take(self.last.wrapping_add(1)) {
                let [_, _, own, _] = seed.wrapping_shl(1).to_le_bytes();
                *to = TABLE.get(usize::from(own)).copied().unwrap_or(0);
                let own = u32::from(own);
                seed = seed.wrapping_shl(8) ^ own ^ own.wrapping_shl(5);
            }
        } else {
            for row in rows {
                let own = seed.wrapping_shr(7) & 0xFFFF;
                let [second, first, ..] = own.to_le_bytes();
                let two = row.iter_mut().skip(part.count);
                for (to, own) in two.zip([first, second]) {
                    *to = i32::from(own.cast_signed()).wrapping_shl(part.noise);
                }
                seed = seed.wrapping_shl(16) ^ own ^ own.wrapping_shl(5);
            }
        }
        part.seed = seed;
    }
}

/// Noise that is made more by as many bits as a step says. No description of the format that is open to all has it: it was read out of the sound that
/// `FFmpeg` makes of streams that have nothing else (README, Decisions); a test makes sure that it is still the same.
const TABLE: [i8; 256] = [
    30, 51, 22, 54, 3, 7, -4, 38, 14, 55, 46, 81, 22, 58, -3, 2, 52, 31, -7, 51, 15, 44, 74, 30,
    85, -17, 10, 33, 18, 80, 28, 62, 10, 32, 23, 69, 72, 26, 35, 17, 73, 60, 8, 56, 2, 6, -2, -5,
    51, 4, 11, 50, 66, 76, 21, 44, 33, 47, 1, 26, 64, 48, 57, 40, 38, 16, -10, -28, 92, 22, -18,
    29, -10, 5, -13, 49, 19, 24, 70, 34, 61, 48, 30, 14, -6, 25, 58, 33, 42, 60, 67, 17, 54, 17,
    22, 30, 67, 44, -9, 50, -11, 43, 40, 32, 59, 82, 13, 49, -14, 55, 60, 36, 48, 49, 31, 47, 15,
    12, 4, 65, 1, 23, 29, 39, 45, -2, 84, 69, 0, 72, 37, 57, 27, 41, -15, -16, 35, 31, 14, 61, 24,
    0, 27, 24, 16, 41, 55, 34, 53, 9, 56, 12, 25, 29, 53, 5, 20, -20, -8, 20, 13, 28, -3, 78, 38,
    16, 11, 62, 46, 29, 21, 24, 46, 65, 43, -23, 89, 18, 74, 21, 38, -12, 19, 12, -19, 8, 15, 33,
    4, 57, 9, -8, 36, 35, 26, 28, 7, 83, 63, 79, 75, 11, 3, 87, 37, 47, 34, 40, 39, 19, 20, 42, 27,
    34, 39, 77, 13, 42, 59, 64, 45, -1, 32, 37, 45, -5, 53, -6, 7, 36, 50, 23, 6, 32, 9, -21, 18,
    71, 27, 52, -25, 31, 35, 42, -1, 68, 63, 52, 26, 43, 66, 37, 41, 25, 40, 70,
];
