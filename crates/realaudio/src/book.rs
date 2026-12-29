//! Codes that are told by their lengths alone: the shorter ones first, and of those of one length the one that stands for the lower number.

use paranoid_mpa::parts::Bits;

/// The longest code.
const LONGEST: u8 = 16;
/// Bits that are looked up at once: most codes that occur have no more.
const QUICK: u32 = 8;

/// Codes for the numbers below `N`.
#[derive(Debug)]
pub(crate) struct Book<const N: usize> {
    /// The first number of 32 bits that begins with each code, in their order. What is no code is never reached.
    starts: [u32; N],
    /// How long each one is, and what it stands for.
    codes: [(u8, u16); N],
    /// Which code the next bits are of if they are this and zeros after it.
    quick: [u16; 1 << QUICK],
}

impl<const N: usize> Book<N> {
    /// Made when compiled: that fails if the codes are not all there are. A number that has no code has the length 0.
    #[expect(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "when compiled"
    )]
    pub(crate) const fn new(lengths: [u8; N]) -> Self {
        let mut own = Self { starts: [u32::MAX; N], codes: [(1, 0); N], quick: [0; 1 << QUICK] };
        let (mut start, mut count, mut place) = (0u64, 0, 0);
        let mut long = 1;
        while long <= LONGEST {
            let mut number = 0;
            while number < N {
                if lengths[number] == long {
                    own.starts[count] = start as u32;
                    own.codes[count] = (long, number as u16);
                    start += 1 << (32 - long);
                    while place < own.quick.len() && ((place as u64) << (32 - QUICK)) < start {
                        own.quick[place] = count as u16;
                        place += 1;
                    }
                    count += 1;
                }
                number += 1;
            }
            long += 1;
        }
        assert!(start == 1 << 32, "codes that are not all there are");
        own
    }

    /// Reads one.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> u16 {
        let next = bits.next();
        let place = usize::try_from(next.wrapping_shr(32u32.wrapping_sub(QUICK))).unwrap_or(0);
        let mut at = usize::from(self.quick.get(place).copied().unwrap_or(0));
        // (That is the one, or the first of some that begin with these bits.)
        let mut own = self.codes.get(at).copied().unwrap_or((1, 0));
        if u32::from(own.0) > QUICK {
            at = self.starts.partition_point(|start| *start <= next).saturating_sub(1);
            own = self.codes.get(at).copied().unwrap_or((1, 0));
        }
        bits.at = bits.at.saturating_add(own.0.into());
        own.1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_read_as_they_are_counted() {
        // 0, 10, 110, 1110 and 1111, and then one longer than what is looked up at once.
        let short: Book<6> = Book::new([4, 2, 1, 0, 3, 4]);
        let mut bits = Bits::new(&[0b0101_1011, 0b1011_1100]);
        let own: [u16; 5] = std::array::from_fn(|_| short.read(&mut bits));
        assert_eq!((own, bits.at), ([2, 1, 4, 0, 5], 14));
        let long: Book<12> = Book::new([1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 11]);
        let mut bits = Bits::new(&[0xFF, 0b1100_1111, 0xFE]);
        let own: [u16; 4] = std::array::from_fn(|_| long.read(&mut bits));
        assert_eq!((own, bits.at), ([10, 0, 11, 0], 24));
    }
}
