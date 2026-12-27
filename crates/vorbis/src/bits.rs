//! Bits, the last of each byte first (2.1).

/// Bits that are held at once.
const HELD: u32 = 64;

#[derive(Clone)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The next byte that is not counted among those held.
    next: usize,
    /// The bits that come next, from the lowest. (Above those that are counted may be some that are not yet: they come again, and are the same.)
    held: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, next: 0, held: 0, count: 0 }
    }

    /// Past the end there are zeros.
    #[inline]
    fn fill(&mut self) {
        let rest = self.data.get(self.next..).unwrap_or_default();
        let own = rest.first_chunk::<8>().map_or_else(
            || {
                let mut own = [0; 8];
                for (to, from) in own.iter_mut().zip(rest) {
                    *to = *from;
                }
                u64::from_le_bytes(own)
            },
            |own| u64::from_le_bytes(*own),
        );
        self.held |= own.wrapping_shl(self.count);
        let bytes = HELD.wrapping_sub(1).wrapping_sub(self.count).wrapping_shr(3);
        self.next = self.next.saturating_add(usize::try_from(bytes).unwrap_or(0));
        self.count = self.count.wrapping_add(bytes.wrapping_mul(8));
    }

    /// The next 32 bits, that may be read after it or not.
    #[inline]
    pub(crate) fn peek(&mut self) -> u32 {
        if self.count < 32 {
            self.fill();
        }
        let [a, b, c, d, ..] = self.held.to_le_bytes();
        u32::from_le_bytes([a, b, c, d])
    }

    /// Goes past so many of them, 32 at the most.
    #[inline]
    pub(crate) fn drop(&mut self, count: u32) {
        self.held = self.held.wrapping_shr(count);
        self.count = self.count.wrapping_sub(count);
    }

    /// So many bits, 32 at the most, as a number.
    #[inline]
    pub(crate) fn get(&mut self, count: u32) -> u32 {
        let own = u64::from(self.peek()) & 1u64.wrapping_shl(count).wrapping_sub(1);
        self.drop(count);
        u32::try_from(own).unwrap_or(0)
    }

    /// The same as a place in a list.
    pub(crate) fn place(&mut self, count: u32) -> usize {
        usize::try_from(self.get(count)).unwrap_or(usize::MAX)
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.get(1) == 1
    }

    /// How many there are still.
    pub(crate) fn left(&self) -> usize {
        let rest = self.data.len().saturating_sub(self.next).saturating_mul(8);
        // (Those that are held are all of the data's, unless its end was passed.)
        let past = self.next.saturating_sub(self.data.len()).saturating_mul(8);
        let held = usize::try_from(self.count).unwrap_or(0).saturating_sub(past);
        rest.saturating_add(held)
    }

    /// More was read than there is.
    #[inline]
    pub(crate) fn is_over(&self) -> bool {
        self.next > self.data.len() && {
            let past = self.next.saturating_sub(self.data.len()).saturating_mul(8);
            past > usize::try_from(self.count).unwrap_or(0)
        }
    }
}

/// How many bits a number has (`ilog`).
pub(crate) fn length(own: usize) -> u32 {
    usize::BITS.wrapping_sub(own.leading_zeros())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn they_come_one_after_the_other(
            data in prop::collection::vec(any::<u8>(), 0..40),
            counts in prop::collection::vec(0..=32u32, 0..20),
        ) {
            let mut bits = Bits::new(&data);
            let mut at = 0usize;
            for count in counts {
                let mut wanted = 0u32;
                for i in 0..count {
                    let own = data.get(at >> 3).map_or(0, |own| own.wrapping_shr(u32::try_from(at & 7).unwrap()) & 1);
                    wanted |= u32::from(own).wrapping_shl(i);
                    at = at.wrapping_add(1);
                }
                prop_assert_eq!(bits.get(count), wanted);
                prop_assert_eq!(bits.is_over(), at > data.len().wrapping_mul(8));
            }
        }
    }
}
