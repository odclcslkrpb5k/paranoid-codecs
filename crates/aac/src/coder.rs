//! How USAC stores waves: whole numbers in pairs, each as likely as those around it and those of the block before say (ISO/IEC 23003-3, 7.4).

use crate::bits::Bits;
use crate::coder_numbers::{LOWER, NAMED, OF_NAMED, OF_OTHERS, PAIRS};
use crate::transform::LONG;

/// Pairs of a block at the most.
const COUNT: usize = LONG / 2;
/// Lower bits of a number at the most, besides its highest two: no more are needed for the largest number of a wave, 8191.
const LOWEST: u32 = 12;
/// What stands for "larger" instead of a pair.
const LARGER: usize = 16;
/// Bits that are read before the first number is known, less than those that are over at the end.
const AHEAD: usize = 14;
/// How large a pair is said to be at the most.
const MOST: u16 = 15;
/// All 16 bits of a part, and where its half, its quarter and its last quarter begin.
const ALL: u32 = 0xFFFF;
const HALF: u32 = 0x8000;
const QUARTER: u32 = 0x4000;

/// A pair of numbers, without their signs.
pub(crate) type Two = [u16; 2];

/// Which part of all numbers of 16 bits is left, and where in it the one is that was stored.
struct Part {
    low: u32,
    high: u32,
    own: u32,
}

impl Part {
    /// The next number, `parts` being what lies above each.
    #[inline]
    fn next(&mut self, parts: &[u16], bits: &mut Bits<'_>) -> usize {
        let size = self.high.wrapping_sub(self.low).wrapping_add(1);
        let far = self.own.wrapping_sub(self.low).wrapping_add(1).wrapping_shl(14).wrapping_sub(1);
        let far = far.checked_div(size).unwrap_or(0);
        let mut above = None;
        let mut below = 0u32;
        let mut number = 0usize;
        for part in parts {
            let part = u32::from(*part);
            if part <= far {
                below = part;
                break;
            }
            above = Some(part);
            number = number.wrapping_add(1);
        }
        let at = |part: u32| size.wrapping_mul(part).wrapping_shr(14);
        if let Some(above) = above {
            self.high = self.low.wrapping_add(at(above)).wrapping_sub(1);
        }
        self.low = self.low.wrapping_add(at(below));
        // (The part doubles with each step, so that there are 16 at the most.)
        for _ in 0..16 {
            let less = if self.high < HALF {
                0
            } else if self.low >= HALF {
                HALF
            } else if self.low >= QUARTER && self.high < HALF + QUARTER {
                QUARTER
            } else {
                break;
            };
            self.low = self.low.wrapping_sub(less).wrapping_shl(1) & ALL;
            self.high = self.high.wrapping_sub(less).wrapping_shl(1) & ALL | 1;
            self.own = self.own.wrapping_sub(less).wrapping_shl(1) & ALL | bits.read(1);
        }
        number
    }
}

/// What is kept of a channel's last block: how large its pairs were.
#[derive(Clone, Debug)]
pub(crate) struct Coder {
    last: [u8; COUNT],
    count: usize,
}

impl Coder {
    pub(crate) const NEW: Self = Self { last: [0; COUNT], count: 0 };

    /// The next blocks have so many pairs. They begin anew if `is_new`, and else what is kept is that of a block of that length.
    pub(crate) fn begin(&mut self, is_new: bool, count: usize) {
        if is_new {
            self.last.fill(0);
        } else if count != self.count {
            let last = self.last;
            for (at, to) in (0..count).zip(&mut self.last) {
                let from = at.saturating_mul(self.count).checked_div(count).unwrap_or(0);
                *to = last.get(from).copied().unwrap_or(0);
            }
        }
        self.count = count;
    }

    /// Reads the pairs of a block that can be other than 0.
    pub(crate) fn read(&mut self, bits: &mut Bits<'_>, to: &mut [Two]) -> Option<()> {
        let last = self.last;
        let last = last.get(..self.count)?;
        let kept = self.last.get_mut(..self.count)?;
        kept.fill(1);
        if to.is_empty() {
            return Some(());
        }
        let mut part = Part { low: 0, high: ALL, own: bits.read(16) };
        let mut around = last.first().map_or(0, |own| u32::from(*own).wrapping_shl(12));
        // (The three before, the nearest first.)
        let mut near = [0u8; 3];
        let after = last.iter().skip(1).chain(std::iter::once(&0));
        for (((at, to), kept), after) in (0..to.len()).zip(to).zip(kept).zip(after) {
            let after = u32::from(*after).wrapping_shl(12);
            around = around.wrapping_shr(4).wrapping_add(after) & 0xFFF0 | u32::from(near[0]);
            let is_low = at > 3 && near.iter().fold(0u8, |all, own| all.wrapping_add(*own)) < 5;
            let state = if is_low { around | 0x1_0000 } else { around };
            let mut lower = 0u32;
            let high = loop {
                let own = part.next(pairs(state | lower.min(7).wrapping_shl(17)), bits);
                if own < LARGER {
                    break u16::try_from(own).unwrap_or(0);
                }
                lower = lower.wrapping_add(1);
                if lower > LOWEST {
                    return None;
                }
            };
            if high == 0 && lower > 0 {
                // (A pair of zeros that is larger says that all others are 0.)
                break;
            }
            let [mut one, mut two] = [high & 3, high.wrapping_shr(2)];
            for _ in 0..lower {
                let [second, first, both] = &LOWER;
                let parts = if one == 0 {
                    first
                } else if two == 0 {
                    second
                } else {
                    both
                };
                let own = u16::try_from(part.next(parts, bits)).unwrap_or(0);
                one = one.wrapping_shl(1) | own & 1;
                two = two.wrapping_shl(1) | own.wrapping_shr(1) & 1;
            }
            *to = [one, two];
            let size = one.saturating_add(two).saturating_add(1).min(MOST);
            *kept = u8::try_from(size).unwrap_or(0);
            near = [*kept, near[0], near[1]];
        }
        bits.at = bits.at.saturating_sub(AHEAD);
        (!bits.is_over()).then_some(())
    }
}

/// What lies above each pair, after what a number stands for.
fn pairs(state: u32) -> &'static [u16] {
    let at = match NAMED.binary_search(&state) {
        Ok(at) => OF_NAMED.get(at),
        Err(at) => OF_OTHERS.get(at),
    };
    at.and_then(|own| PAIRS.get(usize::from(*own))).map_or(&[], |own| own.as_slice())
}
