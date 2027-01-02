//! Bits, and the codes of numbers (RFC 9924, 7.1).

/// How many bits are looked up first: most codes are no longer.
const SHORT: u32 = 9;
/// So many noughts may come before the one that ends a long code: with more, the number would be far too large.
const MOST: u32 = 20;
/// How many kinds of codes there are for how many noughts come before a number, and for the number.
const RUNS: usize = 3;
const LEVELS: usize = 5;
/// The kinds of a pair are one number: so many times that of the noughts, and that of the number.
const KINDS: u8 = 5;
/// The last of each.
const LAST_RUN: u32 = 2;
const LAST_LEVEL: u32 = 4;

/// What the next bits begin with, if that is a whole code; or else 0. The number is in the upper 16 bits, with its sign; then in 8 bits the kind
/// that the next code of this sort has, and in 8 how long this one is.
type Table = [i32; 1 << SHORT];

/// How many noughts come before a number.
static RUN: [Table; RUNS] = [lay(0, false), lay(1, false), lay(2, false)];
/// The number itself, with the sign that comes after it.
static LEVEL: [Table; LEVELS] =
    [lay(0, true), lay(1, true), lay(2, true), lay(3, true), lay(4, true)];

/// Which kind the next code is of, after this many noughts or a number of this size (figures 15 and 17).
const fn kind(own: u32, most: u32) -> u32 {
    let own = own >> 2;
    if own < most { own } else { most }
}

/// How many bits are looked up for a pair of both: how many noughts, and the number after them.
const PAIR: u32 = 11;

/// How many entries all tables of pairs have: one table more than there are kinds, so that no four bits for the kinds lead beyond them.
const ALL: usize = 16 << PAIR;
/// So many noughts are told where the next bits do not begin with a whole pair: more than a block has room for.
const NO_PAIR: i32 = 64;
/// What the next bits begin with, if that is a whole pair; or else [`NO_PAIR`]. The number is in the upper 16 bits, with its sign; then, from bit
/// [`PAIR`] on, the kinds that the next two codes have together, so that they stand where a place in this table has them; in 7 bits how many noughts
/// come before the number; and in 4 how long the pair is.
/// A table after the other, by the kinds that both codes have: first that of the noughts.
static PAIRS: [i32; ALL] = pairs();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::large_stack_arrays,
    reason = "done by the compiler, which refuses what is out of bounds or too large; all numbers are of few bits"
)]
const fn pairs() -> [i32; ALL] {
    let mut all = [NO_PAIR << 4; ALL];
    let mut kinds = 0;
    while kinds < RUNS * LEVELS {
        let mut at = 0;
        while at < 1 << PAIR {
            let run = RUN[kinds / LEVELS][at >> (PAIR - SHORT)];
            let long = run & 255;
            // (What is beyond the bits at hand is taken for noughts, and found to be too long.)
            let rest = (at << long) & ((1 << PAIR) - 1);
            let level = LEVEL[kinds % LEVELS][rest >> (PAIR - SHORT)];
            let both = long + (level & 255);
            if long > 0 && level & 255 > 0 && both <= PAIR as i32 {
                let next = (run >> 8 & 255) * LEVELS as i32 + (level >> 8 & 255);
                all[kinds << PAIR | at] =
                    level >> 16 << 16 | next << PAIR | (run >> 16) << 4 | both;
            }
            at += 1;
        }
        kinds += 1;
    }
    all
}

/// Lays out the codes that are short enough, of one kind (figure 27): 1 for the numbers below 2^k, 00 for the next as many, and 01 for the rest, with noughts
/// for how many bits come beyond k.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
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
            let value = (from + (own & ((1 << size) - 1))) as i32;
            // (Of a number other than nought, one less is told.)
            let value = if is_signed { value + 1 } else { value };
            let next = kind(value as u32, if is_signed { LAST_LEVEL } else { LAST_RUN });
            let value = if sign == 1 { -value } else { value };
            all[at] = value << 16 | (next << 8 | long) as i32;
        }
        at += 1;
    }
    all
}

/// The kinds that the next two codes have: 5 times that of the noughts, and that of the number, from bit [`PAIR`] on. What is in the other bits means nothing.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Kinds(u16);

impl Kinds {
    /// The bits that count.
    const ALL: u16 = 15 << PAIR;

    #[inline]
    pub(crate) fn new(run: u8, level: u8) -> Self {
        Self(u16::from(run.wrapping_mul(KINDS).wrapping_add(level)).wrapping_shl(PAIR))
    }

    /// That of the noughts, and that of the number.
    #[inline]
    pub(crate) fn both(self) -> (u8, u8) {
        let own = u8::try_from((self.0 & Self::ALL).wrapping_shr(PAIR)).unwrap_or(0);
        (own / KINDS, own % KINDS)
    }
}

/// The bits of a part of a tile, the highest of each byte first. What comes after its end is 0.
///
/// (It is given from hand to hand and not changed in its place, so that it stays in the processor's registers.)
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    rest: &'a [u8],
    /// The next bits, at the top; what is below those that count is of the next bytes, or 0.
    own: u64,
    /// How many of them count; less than none if more were read than there are.
    left: i32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(rest: &'a [u8]) -> Self {
        Self { rest, own: 0, left: 0 }
    }

    /// Whether more was read than there is.
    #[inline]
    pub(crate) fn is_over(self) -> bool {
        self.left < 0
    }

    /// Makes sure that the next 56 bits are there, if there are as many.
    #[inline]
    pub(crate) fn filled(mut self) -> Self {
        let Some(eight) = self.rest.first_chunk::<8>() else { return self.last() };
        // (Here `left` is 0 to 63. The bits of a byte of which not all fit are put there again the next time, and are the same.)
        let left = self.left.cast_unsigned() & 63;
        self.own |= u64::from_be_bytes(*eight).wrapping_shr(left);
        let bytes = usize::try_from(63u32.wrapping_sub(left) >> 3).unwrap_or(0);
        self.rest = self.rest.get(bytes..).unwrap_or_default();
        self.left = (left | 0b11_1000).cast_signed();
        self
    }

    /// The same for the last bytes, less than eight.
    #[cold]
    fn last(mut self) -> Self {
        // (What was there beyond those that count is of these bytes, and is put there again.)
        while let (0..=55, Some((one, rest))) = (self.left, self.rest.split_first()) {
            self.own |= u64::from(*one).wrapping_shl(56).wrapping_shr(self.left.cast_unsigned());
            self.left = self.left.wrapping_add(8);
            self.rest = rest;
        }
        self
    }

    /// Passes over bits.
    #[inline]
    fn skip(mut self, bits: u32) -> Self {
        self.own = self.own.wrapping_shl(bits);
        self.left = self.left.wrapping_sub(bits.cast_signed());
        self
    }

    /// The next bits as a number, of at most 31.
    #[inline]
    fn number(self, bits: u32) -> (Self, u32) {
        // (In two steps, for of none at all nothing is left.)
        let own = self.own.wrapping_shr(1).wrapping_shr(63u32.wrapping_sub(bits));
        (self.skip(bits), u32::try_from(own).unwrap_or(0))
    }

    /// A code of any length, without a sign (7.1.4).
    #[inline]
    pub(crate) fn code(self, k: u32) -> Option<(Self, u32)> {
        let own = self.filled();
        let two = own.own.wrapping_shr(62);
        let first = 1u32.wrapping_shl(k);
        if two != 1 {
            let is_first = two > 1;
            let (own, number) = own.skip(if is_first { 1 } else { 2 }).number(k);
            return Some((own, if is_first { number } else { first.wrapping_add(number) }));
        }
        let noughts = own.own.wrapping_shl(2).leading_zeros();
        if noughts > MOST {
            return None;
        }
        // (At most 23 bits, and then 25: all are there.)
        let (own, more) = own.skip(noughts.wrapping_add(3)).number(k.wrapping_add(noughts));
        let from = 1u32.wrapping_shl(noughts).wrapping_add(1).wrapping_shl(k);
        Some((own, from.wrapping_add(more)))
    }

    /// What a table has for the next bits: see [`Table`].
    #[inline]
    fn look(self, table: &Table) -> i32 {
        let place = usize::try_from(self.own.wrapping_shr(64 - SHORT)).unwrap_or(0);
        table.get(place).copied().unwrap_or(0)
    }

    /// What is left after the next pair; how many noughts come before its number, that number, and the kinds of the next pair: all at once if both
    /// codes are short. Or else 64 noughts or more, and the rest means nothing. At least [`PAIR`] bits have to be there.
    #[inline]
    #[expect(
        clippy::indexing_slicing,
        reason = "every place is below `ALL`, which the compiler sees: it makes no check"
    )]
    pub(crate) fn pair(self, kinds: Kinds) -> (Self, usize, i16, Kinds) {
        let place = usize::try_from(self.own.wrapping_shr(64 - PAIR)).unwrap_or(0);
        let own = PAIRS[usize::from(kinds.0 & Kinds::ALL).wrapping_add(place) & (ALL - 1)];
        let [low, high, a, b] = own.to_le_bytes();
        let low = u16::from_le_bytes([low, high]);
        let run = usize::from(low.wrapping_shr(4) & 127);
        (self.skip((low & 15).into()), run, i16::from_le_bytes([a, b]), Kinds(low))
    }

    /// How many noughts come before the next number, and of which kind the next such code is. At least 18 bits have to be there, as after
    /// [`Self::filled`]: as many as this takes of a short one, and [`Self::level`] after it.
    #[inline]
    pub(crate) fn run(self, k: u8) -> Option<(Self, usize, u8)> {
        let own = self.look(RUN.get(usize::from(k))?);
        // (Taken apart as bytes, for in most other ways the compiler asks whether it is below 0, which costs more than all the rest.)
        let [long, next, a, b] = own.to_le_bytes();
        if long > 0 {
            let run = u16::from_le_bytes([a, b]).into();
            return Some((self.skip(long.into()), run, next));
        }
        let (bits, own) = self.code(k.into())?;
        let next = u8::try_from(kind(own, LAST_RUN)).unwrap_or(0);
        Some((bits.filled(), usize::try_from(own).ok()?, next))
    }

    /// A number other than nought, and of which kind the next one is.
    #[inline]
    pub(crate) fn level(self, k: u8) -> Option<(Self, i16, u8)> {
        let own = self.look(LEVEL.get(usize::from(k))?);
        let [long, next, a, b] = own.to_le_bytes();
        if long > 0 {
            return Some((self.skip(long.into()), i16::from_le_bytes([a, b]), next));
        }
        let (bits, own) = self.code(k.into())?;
        let own = own.wrapping_add(1);
        let (bits, signed) = bits.signed(own);
        // (So large a number cannot be meant.)
        Some((bits, i16::try_from(signed).ok()?, u8::try_from(kind(own, LAST_LEVEL)).unwrap_or(0)))
    }

    /// A number whose sign comes next.
    #[inline]
    pub(crate) fn signed(self, own: u32) -> (Self, i32) {
        let (bits, is_less) = self.filled().number(1);
        let own = i32::try_from(own).unwrap_or(i32::MAX);
        (bits, if is_less > 0 { own.wrapping_neg() } else { own })
    }
}

#[cfg(test)]
mod tests {
    use super::{Bits, KINDS, Kinds, LEVELS, RUNS};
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
                let plain = bits.code(small).unwrap();
                assert_eq!(plain.1, *own);
                bits = plain.0;
                let (after, run) = bits.code(small).unwrap();
                assert_eq!(run, *own);
                if k < RUNS {
                    let (short, run, next) = bits.filled().run(u8::try_from(k).unwrap()).unwrap();
                    assert_eq!(
                        (run, next),
                        (
                            (*own).try_into().unwrap(),
                            u8::try_from((run / 4).min(RUNS - 1)).unwrap()
                        )
                    );
                    assert_eq!(short.filled().own, after.filled().own);
                }
                bits = after;
                let want = i32::try_from(*own + 1).unwrap() * if own & 1 > 0 { -1 } else { 1 };
                let (after, level) = bits.code(small).unwrap();
                let (after, level) = after.signed(level + 1);
                assert_eq!(level, want);
                if k < LEVELS && i16::try_from(want).is_ok() {
                    let (short, level, next) =
                        bits.filled().level(u8::try_from(k).unwrap()).unwrap();
                    let kind = u8::try_from(want.unsigned_abs() / 4).unwrap_or(9).min(4);
                    assert_eq!((i32::from(level), next), (want, kind));
                    assert_eq!(short.filled().own, after.filled().own);
                } else if k < LEVELS {
                    assert!(bits.filled().level(u8::try_from(k).unwrap()).is_none());
                }
                bits = after;
            }
            let bits = bits.filled();
            assert!((0..8).contains(&bits.left) && bits.rest.is_empty() && !bits.is_over());
        }
    }

    /// All that the next bits can be, with all kinds.
    #[test]
    fn pairs_are_as_their_codes_one_by_one() {
        let mut found = 0;
        for bits in 0..=u16::MAX {
            let data = [bits.to_be_bytes(), [0xA5; 2], [0x5A; 2], [0xFF; 2]].concat();
            let bits = Bits::new(&data).filled();
            for kinds in 0..15 {
                let (pair, run, level, next) = bits.pair(Kinds::new(kinds / KINDS, kinds % KINDS));
                if run >= 64 {
                    continue;
                }
                let (one, want_run, runs) = bits.run(kinds / KINDS).unwrap();
                let (two, want, levels) = one.level(kinds % KINDS).unwrap();
                assert_eq!((run, level, next.both()), (want_run, want, (runs, levels)));
                assert_eq!((pair.own, pair.left), (two.own, two.left));
                found += 1;
            }
        }
        // (Nearly two of three: the table is of use.)
        assert!(found > 600_000, "{found}");
    }

    #[test]
    fn what_is_not_there_is_not_read() {
        assert!(Bits::new(&[]).filled().run(0).unwrap().0.is_over());
        assert!(Bits::new(&[0x40, 0, 0, 0, 0, 0, 0, 0]).filled().run(0).is_none());
        // 1, and then three bits of which only two are there.
        let bits = Bits::new(&[0b1000_0110]);
        let (bits, own) = bits.code(4).unwrap();
        assert_eq!((own, bits.is_over()), (0, false));
        assert!(bits.code(3).unwrap().0.is_over());
    }
}
