//! Bits, and the codes of numbers (RFC 9924, 7.1).

/// How many bits are looked up first: most codes are no longer.
const SHORT: u32 = 9;
/// How many bits of an entry say how long the code is; above them is the number.
const LONG: u32 = 4;
/// So many noughts may come before the one that ends a long code: with more, the number would be far too large.
const MOST: u32 = 20;
/// How many kinds of codes there are for how many noughts come before a number, and for the number.
pub(crate) const RUNS: usize = 3;
pub(crate) const LEVELS: usize = 5;

/// What the next bits begin with, if that is a whole code; or else 0.
type Table = [i16; 1 << SHORT];

/// How many noughts come before a number.
static RUN: [Table; RUNS] = [lay(0, false), lay(1, false), lay(2, false)];
/// The number itself, with the sign that comes after it.
static LEVEL: [Table; LEVELS] =
    [lay(0, true), lay(1, true), lay(2, true), lay(3, true), lay(4, true)];

/// Lays out the codes that are short enough, of one kind (figure 27): 1 for the numbers below 2^k, 00 for the next as many, and 01 for the rest, with noughts
/// for how many bits come beyond k.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "done by the compiler, which refuses what is out of bounds or too large; all numbers are of few bits"
)]
const fn lay(k: u32, is_signed: bool) -> Table {
    let mut all = [0; 1 << SHORT];
    let mut at = 0;
    while at < 1 << SHORT {
        let bits = at as u32;
        // The bits from so many on, which are below 2^SHORT.
        let top = bits >> (SHORT - 1);
        let (used, from, size) = if top == 1 {
            (1, 0, k)
        } else if bits >> (SHORT - 2) == 0 {
            (2, 1 << k, k)
        } else {
            let rest = bits & ((1 << (SHORT - 2)) - 1);
            let noughts = (SHORT - 2) - (32 - rest.leading_zeros());
            (3 + noughts, ((1 << noughts) + 1) << k, k + noughts)
        };
        let long = used + size + is_signed as u32;
        if long <= SHORT {
            let own = bits >> (SHORT - long);
            let (own, sign) = if is_signed { (own >> 1, own & 1) } else { (own, 0) };
            let value = (from + (own & ((1 << size) - 1))) as i16;
            // (Of a number other than nought, one less is told.)
            let value = if is_signed { value + 1 } else { value };
            let value = if sign == 1 { -value } else { value };
            all[at] = (value << LONG) | long as i16;
        }
        at += 1;
    }
    all
}

/// The bits of a part of a tile, the highest of each byte first. What comes after its end is 0.
#[derive(Debug)]
pub(crate) struct Bits<'a> {
    rest: &'a [u8],
    /// The next bits, at the top; how many of these are of the part.
    own: u64,
    left: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(rest: &'a [u8]) -> Self {
        Self { rest, own: 0, left: 0 }
    }

    /// Makes sure that the next 32 bits are there, and mostly more.
    #[inline]
    fn fill(&mut self) {
        if self.left > 32 {
            return;
        }
        if let Some((four, rest)) = self.rest.split_first_chunk::<4>() {
            let four = u64::from(u32::from_be_bytes(*four));
            self.own |= four.wrapping_shl(32).wrapping_shr(self.left);
            self.left = self.left.wrapping_add(32);
            self.rest = rest;
            return;
        }
        self.last();
    }

    /// The last bytes, less than four.
    #[cold]
    fn last(&mut self) {
        while let Some((one, rest)) = self.rest.split_first() {
            self.own |= u64::from(*one).wrapping_shl(56).wrapping_shr(self.left);
            self.left = self.left.wrapping_add(8);
            self.rest = rest;
        }
    }

    /// Passes over bits: whether there were as many.
    #[inline]
    fn skip(&mut self, bits: u32) -> bool {
        self.own = self.own.wrapping_shl(bits);
        let has = bits <= self.left;
        self.left = self.left.saturating_sub(bits);
        has
    }

    /// The next bits as a number, of at most 32.
    #[inline]
    fn number(&mut self, bits: u32) -> Option<u32> {
        // (In two steps, for of none at all nothing is left.)
        let own = self.own.wrapping_shr(1).wrapping_shr(63u32.wrapping_sub(bits));
        self.skip(bits).then_some(u32::try_from(own).unwrap_or(0))
    }

    /// A code of any length, without a sign (7.1.4).
    pub(crate) fn code(&mut self, k: u32) -> Option<u32> {
        self.fill();
        let two = self.own.wrapping_shr(62);
        let first = 1u32.wrapping_shl(k);
        if two != 1 {
            let is_first = two > 1;
            let has = self.skip(if is_first { 1 } else { 2 });
            let own = self.number(k)?;
            return has.then_some(if is_first { own } else { first.wrapping_add(own) });
        }
        let noughts = self.own.wrapping_shl(2).leading_zeros();
        if noughts > MOST || !self.skip(noughts.wrapping_add(3)) {
            return None;
        }
        self.fill();
        let more = self.number(k.wrapping_add(noughts))?;
        let from = 1u32.wrapping_shl(noughts).wrapping_add(1).wrapping_shl(k);
        Some(from.wrapping_add(more))
    }

    /// Looks the next code up: its number if it is a short one.
    #[inline]
    fn short(&mut self, table: Option<&Table>) -> Option<i32> {
        let place = usize::try_from(self.own.wrapping_shr(64 - SHORT)).unwrap_or(0);
        let own = i32::from(*table?.get(place)?);
        let long = own.cast_unsigned() & ((1 << LONG) - 1);
        if long == 0 || long > self.left {
            return None;
        }
        self.skip(long);
        Some(own.wrapping_shr(LONG))
    }

    /// How many noughts come before the next number.
    #[inline]
    pub(crate) fn run(&mut self, k: usize) -> Option<usize> {
        self.fill();
        if let Some(own) = self.short(RUN.get(k)) {
            return usize::try_from(own).ok();
        }
        usize::try_from(self.code(u32::try_from(k).unwrap_or(0))?).ok()
    }

    /// A number other than nought.
    #[inline]
    pub(crate) fn level(&mut self, k: usize) -> Option<i32> {
        self.fill();
        if let Some(own) = self.short(LEVEL.get(k)) {
            return Some(own);
        }
        let own = self.code(u32::try_from(k).unwrap_or(0))?;
        self.signed(own.wrapping_add(1))
    }

    /// A number whose sign comes next.
    pub(crate) fn signed(&mut self, own: u32) -> Option<i32> {
        self.fill();
        let is_less = self.number(1)? > 0;
        let own = i32::try_from(own).ok()?;
        Some(if is_less { own.wrapping_neg() } else { own })
    }
}

#[cfg(test)]
mod tests {
    use super::{Bits, LEVELS, RUNS};
    use crate::made::Writer;

    /// Each number is read as it was written, short or long, and nothing is left.
    #[test]
    fn numbers_are_read_as_they_were_written() {
        for k in 0..6usize {
            let mut to = Writer::default();
            let all: Vec<u32> = (0..3000).chain([32_766, 32_767, 65_535, 1 << 20]).collect();
            let small = u32::try_from(k).unwrap();
            for own in &all {
                to.code(*own, small);
                to.code(*own, small);
                to.code(*own, small);
                to.bits(own & 1, 1);
            }
            let data = to.end();
            let mut bits = Bits::new(&data);
            for own in &all {
                assert_eq!(bits.code(small), Some(*own));
                let run = if k < RUNS {
                    bits.run(k)
                } else {
                    bits.code(small).map(|own| own.try_into().unwrap())
                };
                assert_eq!(run, Some(usize::try_from(*own).unwrap()));
                let want = i32::try_from(*own + 1).unwrap() * if own & 1 > 0 { -1 } else { 1 };
                let level = if k < LEVELS {
                    bits.level(k)
                } else {
                    bits.code(small).and_then(|own| bits.signed(own + 1))
                };
                assert_eq!(level, Some(want));
            }
            assert!(bits.left < 8 && bits.rest.is_empty());
        }
    }

    #[test]
    fn what_is_not_there_is_not_read() {
        assert_eq!(Bits::new(&[]).run(0), None);
        assert_eq!(Bits::new(&[0x40, 0, 0, 0, 0, 0, 0, 0]).run(0), None);
        // 1, and then three bits of which only two are there.
        let mut bits = Bits::new(&[0b1000_0110]);
        assert_eq!((bits.code(4), bits.code(3)), (Some(0), None));
    }
}
