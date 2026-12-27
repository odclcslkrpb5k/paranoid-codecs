//! Reads codes: those of up to [`QUICK`] bits at once, and longer ones a length after the other.

use crate::bits::Bits;
use crate::codes::{self, Codes, Loose};
use crate::transform::single;

/// Bits that are looked at first. Of what a stream has, more than 49 of 50 codes are no longer, and a table of so many takes 1 KB.
const QUICK: u32 = 9;
/// How many numbers they can be.
const QUICKS: usize = 512;
/// The longest code has so many bits.
const LONGEST: usize = 20;
/// Where in an entry of the quick table the length is: what it stands for has the bits below, and is at most 528.
const LENGTH: u32 = 10;

/// How many powers there is a table of: most numbers are no larger, and it takes 1 KB.
const POWERS: usize = 256;

fn power(own: u16) -> f32 {
    single(f64::from(own) * f64::from(own).cbrt())
}

/// All codes of one kind.
#[derive(Clone, Debug)]
pub(crate) struct Book {
    /// For each next [`QUICK`] bits what they stand for and how many they are, or 0 if the code is longer.
    quick: [u16; QUICKS],
    /// For each length the number (of 32 bits) that is above all of its codes, and how many codes come before its first, less that one's
    /// number of so many bits.
    ends: [(u64, i64); LONGEST],
    order: &'static [u16],
}

impl Book {
    pub(crate) fn new(codes: Codes) -> Self {
        let mut own =
            Self { quick: [0; QUICKS], ends: [(u64::MAX, 0); LONGEST], order: codes.order };
        let mut symbols = codes.order.iter();
        let (mut from, mut before) = (0u64, 0i64);
        let mut quick = own.quick.iter_mut();
        for ((length, count), to) in (1u32..).zip(codes.counts).zip(&mut own.ends) {
            let span = 1u64.wrapping_shl(32u32.wrapping_sub(length));
            let first = from.wrapping_shr(32u32.wrapping_sub(length));
            to.1 = before.saturating_sub(i64::try_from(first).unwrap_or(0));
            for _ in 0..*count {
                from = from.saturating_add(span);
                before = before.saturating_add(1);
                let Some(symbol) = symbols.next() else { continue };
                if length <= QUICK {
                    let length = u16::try_from(length).unwrap_or(0).wrapping_shl(LENGTH);
                    let same = QUICKS.wrapping_shr(u32::from(length.wrapping_shr(LENGTH)));
                    quick.by_ref().take(same).for_each(|own| *own = length | symbol);
                }
            }
            to.0 = from;
        }
        own
    }

    /// What the next code stands for.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> u16 {
        let next = bits.next();
        let quick = usize::try_from(next.wrapping_shr(32 - QUICK)).unwrap_or(0);
        let own = self.quick.get(quick).copied().unwrap_or(0);
        if own != 0 {
            bits.skip(own.wrapping_shr(LENGTH).into());
            return own & 0x3FF;
        }
        self.long(next, bits)
    }

    #[cold]
    fn long(&self, next: u32, bits: &mut Bits<'_>) -> u16 {
        for (length, (end, shift)) in (1u32..).zip(&self.ends) {
            if u64::from(next) < *end {
                bits.skip(usize::try_from(length).unwrap_or(0));
                let own = i64::from(next.wrapping_shr(32u32.wrapping_sub(length)));
                let at = usize::try_from(own.saturating_add(*shift)).unwrap_or(usize::MAX);
                return self.order.get(at).copied().unwrap_or(0);
            }
        }
        0
    }

    /// What the next code stands for, where `middle` stands for 0.
    #[inline]
    pub(crate) fn step(&self, bits: &mut Bits<'_>, middle: i32) -> i32 {
        i32::from(self.read(bits)).wrapping_sub(middle)
    }
}

impl Loose {
    /// What the next code stands for, where `middle` stands for 0.
    pub(crate) fn step(&self, bits: &mut Bits<'_>, middle: i32) -> i32 {
        let next = u64::from(bits.next());
        let mut end = 0u64;
        for (length, own) in self.lengths.iter().zip(self.order) {
            end = end.saturating_add(1u64.wrapping_shl(32u32.wrapping_sub((*length).into())));
            if next < end {
                bits.skip((*length).into());
                return i32::from(*own).wrapping_sub(middle);
            }
        }
        0
    }
}

/// The codes that all streams need.
#[derive(Clone, Debug)]
pub(crate) struct Books {
    /// Those of waves, of the kinds from 1 to 11.
    pub(crate) waves: [Book; 11],
    pub(crate) steps: Book,
    /// The powers of 4/3 of the first numbers.
    powers: [f32; POWERS],
}

impl Books {
    pub(crate) fn new() -> Self {
        let waves = [
            codes::ONE,
            codes::TWO,
            codes::THREE,
            codes::FOUR,
            codes::FIVE,
            codes::SIX,
            codes::SEVEN,
            codes::EIGHT,
            codes::NINE,
            codes::TEN,
            codes::ELEVEN,
        ];
        let mut powers = [0.0; POWERS];
        for (at, to) in (0u16..).zip(&mut powers) {
            *to = power(at);
        }
        Self { waves: waves.map(Book::new), steps: Book::new(codes::STEPS), powers }
    }

    /// The power of 4/3 of a number.
    #[inline]
    pub(crate) fn power(&self, own: u16) -> f32 {
        self.powers.get(usize::from(own)).copied().unwrap_or_else(|| power(own))
    }

    /// The number whose power of 4/3 this is.
    pub(crate) fn root(&self, own: f32) -> u16 {
        let near = self.powers.iter().take_while(|power| **power < own * 0.999);
        let near = near.map(|_| 1u16).sum::<u16>();
        if usize::from(near) < POWERS {
            return near;
        }
        // (No number of 13 bits is so large that 1 more is less than 1 of 10,000 of its power.)
        (near..=8191).find(|at| power(*at) > own * 0.9999).unwrap_or(8191)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// All codes of a kind, each with its length, as the numbers they are.
    fn all(codes: Codes) -> Vec<(u32, u32, u16)> {
        let mut own = Vec::new();
        let mut next = 0u32;
        let mut order = codes.order.iter();
        for (length, count) in (1u32..).zip(codes.counts) {
            next <<= 1;
            for symbol in order.by_ref().take(usize::from(*count)) {
                own.push((length, next, *symbol));
                next = next.wrapping_add(1);
            }
        }
        own
    }

    #[test]
    fn every_code_is_read() {
        let kinds = [
            codes::ONE,
            codes::THREE,
            codes::NINE,
            codes::ELEVEN,
            codes::STEPS,
            codes::LEVEL_TIME,
            codes::LEVEL_BAND,
            codes::BALANCE_TIME,
            codes::SIDE_TIME,
            codes::LIKE_BAND,
        ];
        for kind in kinds {
            let book = Book::new(kind);
            for (length, code, symbol) in all(kind) {
                // (What follows a code is of no matter to it.)
                for after in [0, u32::MAX >> length] {
                    let data = (code << (32 - length) | after).to_be_bytes();
                    let mut bits = Bits::new(&data);
                    assert_eq!(book.read(&mut bits), symbol);
                    assert_eq!(bits.at, usize::try_from(length).unwrap_or(0));
                }
            }
        }
    }

    #[test]
    fn every_loose_code_is_read() {
        for kind in [codes::FINE_SIDE_TIME, codes::FINE_SIDE_BAND] {
            let mut next = 0u32;
            for (length, symbol) in kind.lengths.iter().zip(kind.order) {
                let data = next.to_be_bytes();
                let mut bits = Bits::new(&data);
                assert_eq!(kind.step(&mut bits, 30), i32::from(*symbol) - 30);
                next = next.wrapping_add(1 << (32 - u32::from(*length)));
            }
            assert_eq!(next, 0, "all numbers are codes");
        }
    }
}
