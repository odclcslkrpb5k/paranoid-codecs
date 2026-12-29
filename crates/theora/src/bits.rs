//! Bits, the first of a byte being its highest (5.2), and what is told by how often it is so (7.2).

/// The bits of a packet. Past its end they are 0, and that is told.
#[derive(Clone, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next 32 bits, which are not taken.
    #[inline]
    pub(crate) fn next(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let eight = rest.first_chunk::<8>().copied().unwrap_or_else(|| {
            let mut own = [0; 8];
            own.iter_mut().zip(rest).for_each(|(to, own)| *to = *own);
            own
        });
        let shift = u32::try_from(self.at & 7).unwrap_or(0);
        let own = u64::from_be_bytes(eight).wrapping_shl(shift);
        u32::try_from(own.wrapping_shr(32)).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn skip(&mut self, count: u32) {
        self.at = self.at.saturating_add(crate::size(count));
    }

    /// A number of up to 32 bits.
    #[inline]
    pub(crate) fn read(&mut self, count: u32) -> u32 {
        let own = u64::from(self.next()).wrapping_shr(32u32.wrapping_sub(count));
        self.skip(count);
        u32::try_from(own).unwrap_or(0)
    }

    /// A number of up to 8 bits.
    #[inline]
    pub(crate) fn byte(&mut self, count: u32) -> u8 {
        u8::try_from(self.read(count) & 0xFF).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// More was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}

/// How long a long run is, by how many bits that are 1 its code begins with: the least it can be, and how many bits say how much longer
/// it is (table 7.7).
const LONG: [(u32, u32); 7] = [(1, 0), (2, 1), (4, 1), (6, 2), (10, 3), (18, 4), (34, 12)];
/// The same for short ones (table 7.11).
const SHORT: [(u32, u32); 6] = [(1, 1), (3, 1), (5, 1), (7, 2), (11, 2), (15, 4)];
/// After a long run of the most there can be, it is told anew whether the next is of 0 or of 1.
const LONGEST: u32 = 4129;

/// Flags, of which is told how many that are alike follow each other.
#[derive(Clone, Debug)]
pub(crate) struct Runs {
    codes: &'static [(u32, u32)],
    own: bool,
    left: u32,
    /// The next run says of which flags it is.
    is_told: bool,
}

impl Runs {
    pub(crate) fn long() -> Self {
        Self { codes: &LONG, own: false, left: 0, is_told: true }
    }

    pub(crate) fn short() -> Self {
        Self { codes: &SHORT, own: false, left: 0, is_told: true }
    }

    #[inline]
    pub(crate) fn flag(&mut self, bits: &mut Bits<'_>) -> bool {
        if self.left == 0 {
            self.own = if self.is_told { bits.flag() } else { !self.own };
            let most = u32::try_from(self.codes.len()).unwrap_or(1).wrapping_sub(1);
            let ones = bits.next().leading_ones().min(most);
            // (The longest has no 0 at its end.)
            bits.skip(ones.wrapping_add(1).min(most));
            let (least, more) = self.codes.get(crate::size(ones)).copied().unwrap_or((1, 0));
            self.left = least.wrapping_add(bits.read(more));
            // (No short one is so long.)
            self.is_told = self.left == LONGEST;
        }
        self.left = self.left.wrapping_sub(1);
        self.own
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_come_as_they_are_stored() {
        let mut bits = Bits::new(&[0b1010_0110, 0xFF, 0, 0x12, 0x34]);
        assert_eq!((bits.read(3), bits.flag(), bits.byte(4)), (0b101, false, 0b0110));
        assert_eq!((bits.read(0), bits.read(32)), (0, 0xFF00_1234));
        assert!(!bits.is_over());
        assert_eq!((bits.flag(), bits.is_over()), (false, true));
    }

    /// Each code there is, and the flag that is told anew after the longest.
    #[test]
    #[expect(clippy::unusual_byte_groupings, reason = "grouped by the codes in them")]
    fn runs_are_as_long_as_they_say() {
        for (code, long) in [
            (0b10 << 30, 1),
            (0b1_10_1 << 28, 3),
            (0b1_11110_111 << 23, 17),
            (u32::MAX << 13, LONGEST),
        ] {
            let data = u32::to_be_bytes(code);
            let mut data = data.to_vec();
            data.extend([0; 4]);
            let (bits, runs) = (&mut Bits::new(&data), &mut Runs::long());
            let own = (0..=long).take_while(|_| runs.flag(bits)).count();
            assert_eq!(u32::try_from(own).unwrap(), long);
        }
        // After the longest: again of 1, and so long.
        let (bits, runs) = (&mut Bits::new(&[0xFF; 9]), &mut Runs::long());
        assert!((0..2 * LONGEST).all(|_| runs.flag(bits)));
        // The longest short one: 1, 11111, 1111, and after it one of 0.
        let (bits, runs) = (&mut Bits::new(&[0xFF, 0xC0, 0]), &mut Runs::short());
        assert_eq!((0..40).take_while(|_| runs.flag(bits)).count(), 30);
    }
}
