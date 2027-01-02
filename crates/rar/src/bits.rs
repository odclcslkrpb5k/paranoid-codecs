//! Bits from the highest to the lowest of each byte, and the codes that are read with them.

use crate::Error;

/// Bits that are looked at from any place; behind the end there are zeros.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) const fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// How many bits were read.
    #[inline]
    pub(crate) const fn at(&self) -> usize {
        self.at
    }

    /// Whether more were read than there are.
    #[inline]
    pub(crate) const fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }

    /// The next bits, from the highest: at least 57 of them.
    #[inline]
    pub(crate) fn word(&self) -> u64 {
        let rest = self.data.get(self.at / 8..).unwrap_or_default();
        let word =
            rest.first_chunk::<8>().map_or_else(|| last(rest), |own| u64::from_be_bytes(*own));
        word.wrapping_shl(u32::from(self.at.to_le_bytes()[0] & 7))
    }

    #[inline]
    pub(crate) fn skip(&mut self, count: u32) {
        self.at = self.at.saturating_add(usize::try_from(count).unwrap_or(0));
    }

    /// The next `count` bits, 32 at most.
    #[inline]
    pub(crate) fn take(&mut self, count: u32) -> u32 {
        let own = self.word().wrapping_shr(1).wrapping_shr(63u32.wrapping_sub(count));
        self.skip(count);
        u32::try_from(own).unwrap_or(0)
    }

    /// Goes on to the beginning of a byte.
    pub(crate) fn align(&mut self) {
        self.at = (self.at.saturating_add(7) / 8).saturating_mul(8);
    }

    /// What follows, from the beginning of a byte on.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.at.saturating_add(7) / 8..).unwrap_or_default()
    }

    /// Goes on by so many bytes.
    pub(crate) fn skip_bytes(&mut self, count: usize) {
        self.at = self.at.saturating_add(count.saturating_mul(8));
    }
}

/// Fewer than 8 bytes, at the top of a word.
#[cold]
fn last(rest: &[u8]) -> u64 {
    let mut word = [0; 8];
    for (to, from) in word.iter_mut().zip(rest) {
        *to = *from;
    }
    u64::from_be_bytes(word)
}

/// The longest code.
const LONGEST: usize = 15;
/// Codes of so many bits or fewer are found at once.
const QUICK: u32 = 10;

/// A code for each of up to `N` symbols, shorter ones for those that come often: of two that are equally long, the smaller
/// symbol has the smaller code, and all shorter codes are before longer ones.
#[derive(Debug, Clone)]
pub(crate) struct Codes<const N: usize> {
    /// By the next bits: the symbol times 16, and the length of its code; 0 if it is longer.
    quick: [u16; 1 << QUICK],
    /// By length, from 1 on: the first 16 bits that are behind all codes that are not longer.
    ends: [u32; LONGEST],
    /// By length: where its symbols end in `symbols`.
    places: [u32; LONGEST],
    /// By code.
    symbols: [u16; N],
}

impl<const N: usize> Codes<N> {
    /// No codes.
    pub(crate) const fn none() -> Self {
        Self { quick: [0; 1 << QUICK], ends: [0; LONGEST], places: [0; LONGEST], symbols: [0; N] }
    }

    /// From the lengths of the codes, of which 0 is none. Not all codes have to be used.
    pub(crate) fn set(&mut self, lengths: &[u8]) -> Result<(), Error> {
        let mut counts = [0u32; LONGEST];
        for &len in lengths {
            if let Some(count) = usize::from(len).checked_sub(1).and_then(|at| counts.get_mut(at)) {
                *count = count.wrapping_add(1);
            }
        }
        let (mut end, mut place, mut step) = (0u32, 0u32, 1u32 << 16);
        let mut starts = [0u32; LONGEST];
        for (((&count, start), to), to_place) in
            counts.iter().zip(&mut starts).zip(&mut self.ends).zip(&mut self.places)
        {
            step /= 2;
            *start = place;
            place = place.wrapping_add(count);
            end = end.wrapping_add(count.wrapping_mul(step));
            (*to, *to_place) = (end, place);
        }
        if end > 1 << 16 {
            return Err(Error::Damaged("a table of codes"));
        }
        for (&len, symbol) in lengths.iter().zip(0..u16::MAX) {
            if let Some(start) = usize::from(len).checked_sub(1).and_then(|at| starts.get_mut(at)) {
                if let Some(to) =
                    usize::try_from(*start).ok().and_then(|at| self.symbols.get_mut(at))
                {
                    *to = symbol;
                }
                *start = start.wrapping_add(1);
            }
        }
        // All that the first bits can be, in the order of the codes.
        self.quick = [0; 1 << QUICK];
        let mut rest = self.quick.as_mut_slice();
        let mut symbols = self.symbols.iter();
        for ((&count, len), many) in
            counts.iter().zip(1..u16::MAX).zip([512usize, 256, 128, 64, 32, 16, 8, 4, 2, 1])
        {
            for _ in 0..count {
                let Some(&symbol) = symbols.next() else { break };
                let (own, after) = rest.split_at_mut_checked(many).unwrap_or_default();
                own.fill(symbol.wrapping_mul(16) | len);
                rest = after;
            }
        }
        Ok(())
    }

    /// The symbol whose code the bits begin with, and how long that is.
    #[inline]
    pub(crate) fn find(&self, word: u64) -> Option<(u16, u32)> {
        let at = usize::try_from(word.wrapping_shr(64 - QUICK)).unwrap_or(0);
        let own = self.quick.get(at).copied().unwrap_or(0);
        if own != 0 { Some((own / 16, u32::from(own % 16))) } else { self.find_long(word) }
    }

    fn find_long(&self, word: u64) -> Option<(u16, u32)> {
        let bits = u32::try_from(word.wrapping_shr(48)).unwrap_or(0);
        for ((&end, &place), len) in self.ends.iter().zip(&self.places).zip(1..u32::MAX) {
            if bits < end {
                // How many codes of this length are behind it, with itself.
                let behind =
                    end.wrapping_sub(bits).wrapping_sub(1).wrapping_shr(16u32.wrapping_sub(len));
                let at = place.wrapping_sub(1).wrapping_sub(behind);
                let symbol = usize::try_from(at).ok().and_then(|at| self.symbols.get(at))?;
                return Some((*symbol, len));
            }
        }
        None
    }

    /// Reads a symbol.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> Result<u16, Error> {
        let (symbol, len) = self.find(bits.word()).ok_or(Error::Damaged("a code that is none"))?;
        bits.skip(len);
        Ok(symbol)
    }
}

/// How many codes there are for lengths of codes.
const KINDS: usize = 20;
/// These two repeat the length before, and the two after them have no code: each so many times.
const REPEAT: u16 = 16;
const NONE: u16 = 18;

/// Reads the lengths of codes as both formats have them. With `is_more`, what is read is added to what is there, of 16.
pub(crate) fn lengths<const N: usize>(
    bits: &mut Bits<'_>,
    all: &mut [u8; N],
    is_more: bool,
) -> Result<(), Error> {
    let mut first = [0; KINDS];
    let mut at = 0usize;
    while at < KINDS {
        let own = bits.take(4).to_le_bytes()[0];
        // 15 means so many that have no code, or, with 0 behind it, itself.
        let skip = if own == 15 { bits.take(4) } else { 0 };
        if skip == 0 {
            if let Some(to) = first.get_mut(at) {
                *to = own;
            }
            at = at.wrapping_add(1);
        } else {
            at = at.saturating_add(usize::try_from(skip).unwrap_or(0)).saturating_add(2);
        }
    }
    let mut codes = Codes::<KINDS>::none();
    codes.set(&first)?;
    let mut rest = all.as_mut_slice();
    let mut before = None;
    while !rest.is_empty() {
        let symbol = codes.read(bits)?;
        if symbol < REPEAT {
            let (to, after) = rest.split_first_mut().ok_or(Error::CutShort)?;
            // (The older format may say by how much it is more than in the last table.)
            let own = symbol.to_le_bytes()[0];
            *to = if is_more { to.wrapping_add(own) & 15 } else { own };
            before = Some(*to);
            rest = after;
            continue;
        }
        let count = if symbol % 2 == 0 {
            bits.take(3).wrapping_add(3)
        } else {
            bits.take(7).wrapping_add(11)
        };
        let own =
            if symbol < NONE { before.ok_or(Error::Damaged("a table of codes"))? } else { 0 };
        before = Some(own);
        let count = usize::try_from(count).unwrap_or(0).min(rest.len());
        let (to, after) = rest.split_at_mut_checked(count).unwrap_or_default();
        to.fill(own);
        rest = after;
    }
    if bits.is_over() { Err(Error::CutShort) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::{Bits, Codes};

    /// Each code of a table, long and short ones, in front of ones and of zeros.
    #[test]
    fn each_code_is_found() {
        let lengths = [3, 0, 2, 15, 1, 11, 4, 15, 10, 12];
        let mut codes = Codes::<10>::none();
        codes.set(&lengths).unwrap();
        let mut code = 0u32;
        for len in 1..=15u32 {
            for (symbol, _) in (0..u16::MAX).zip(lengths).filter(|own| u32::from(own.1) == len) {
                let word = u64::from(code) << (64 - len);
                assert_eq!(codes.find(word), Some((symbol, len)));
                assert_eq!(codes.find(word | (u64::MAX >> len)), Some((symbol, len)));
                code += 1;
            }
            code *= 2;
        }
        assert_eq!((codes.find(u64::MAX), codes.set(&[1, 1, 1]).is_err()), (None, true));
    }

    #[test]
    fn bits_are_read_from_the_highest() {
        let mut bits = Bits::new(&[0b1010_0000, 0xFF, 0, 0, 0, 0, 0, 0, 0x81]);
        assert_eq!((bits.take(3), bits.take(0), bits.take(13), bits.at()), (5, 0, 0xFF, 16));
        bits.skip_bytes(5);
        assert_eq!((bits.take(9), bits.take(7)), (1, 1));
        assert!(!bits.is_over() && bits.rest().is_empty());
        assert!(bits.take(1) == 0 && bits.is_over());
    }
}
