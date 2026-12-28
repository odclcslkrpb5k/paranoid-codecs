//! Codes of many lengths, in the order of their bits: then their lengths tell what they are.

use crate::bits::Bits;

/// A code: how many bits it has, and what it stands for: two numbers.
pub(crate) type Code = (u8, [u16; 2]);

/// Nothing comes after this one.
pub(crate) const END: [u16; 2] = [0, 0];
/// What it stands for follows it.
pub(crate) const ESCAPE: [u16; 2] = [1, 0];

/// So many bits are looked up at once: most codes that occur have no more.
const FIRST: u32 = 9;
/// And one more place than there are such bits, for where the last ends.
const PLACES: usize = (1 << FIRST) + 1;

/// Codes that can be read.
#[derive(Debug)]
pub(crate) struct Book<const N: usize> {
    /// Where each begins, as if all had 32 bits.
    starts: [u32; N],
    /// Which one the first bits are in, or begin with.
    first: [u16; PLACES],
    codes: &'static [Code; N],
}

impl<const N: usize> Book<N> {
    /// Made when compiled: that fails if the codes are not all there are.
    pub(crate) const fn new(codes: &'static [Code; N]) -> Self {
        let mut starts = [0; N];
        let mut first = [0; PLACES];
        let mut at = 0u64;
        let mut number = 0;
        let mut place = 0;
        #[expect(
            clippy::indexing_slicing,
            clippy::arithmetic_side_effects,
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "when compiled"
        )]
        while number < N {
            starts[number] = at as u32;
            at += 1 << (32 - codes[number].0);
            // (All first bits that this one ends after.)
            while place < PLACES && (place as u64) << (32 - FIRST) < at {
                first[place] = number as u16;
                place += 1;
            }
            number += 1;
        }
        assert!(at == 1 << 32, "codes that are not all there are");
        #[expect(
            clippy::indexing_slicing,
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "when compiled"
        )]
        while place < PLACES {
            first[place] = N as u16;
            place = place.saturating_add(1);
        }
        Self { starts, first, codes }
    }

    /// Reads one.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> [u16; 2] {
        let next = bits.peek();
        let place = usize::try_from(next.wrapping_shr(32u32.wrapping_sub(FIRST))).unwrap_or(0);
        let number = usize::from(self.first.get(place).copied().unwrap_or(0));
        let Some(&(long, own)) = self.codes.get(number) else { return END };
        if u32::from(long) <= FIRST {
            bits.skip(long.into());
            return own;
        }
        // Several begin with these: the last of them that begins by here.
        let end = self.first.get(place.wrapping_add(1)).map_or(0, |own| usize::from(*own));
        let some = self.starts.get(number..=end.min(N.saturating_sub(1))).unwrap_or_default();
        let by = some.partition_point(|own| *own <= next).saturating_sub(1);
        let (long, own) = self.codes.get(number.wrapping_add(by)).copied().unwrap_or((1, END));
        bits.skip(long.into());
        own
    }
}
