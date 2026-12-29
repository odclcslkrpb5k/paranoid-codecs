//! Bits, the last of each byte first.

/// Bits that are held at once, after [`Bits::fill`] never fewer than [`FILLED`].
const HELD: u32 = 64;
/// The most that can be asked for in one step.
const FILLED: u32 = 56;
/// So many ones before a zero no number has.
const LONGEST: u32 = 33;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The next byte that is not counted among those held.
    next: usize,
    /// The bits that come next, from the lowest on. (Above those that are counted may be some that are not yet: they come again, and are the same.)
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
                own.iter_mut().zip(rest).for_each(|(to, from)| *to = *from);
                u64::from_le_bytes(own)
            },
            |own| u64::from_le_bytes(*own),
        );
        self.held |= own.wrapping_shl(self.count);
        let bytes = HELD.wrapping_sub(1).wrapping_sub(self.count).wrapping_shr(3);
        self.next = self.next.saturating_add(usize::try_from(bytes).unwrap_or(0));
        self.count = self.count.wrapping_add(bytes.wrapping_mul(8));
    }

    #[inline]
    fn drop(&mut self, count: u32) {
        self.held = self.held.wrapping_shr(count);
        self.count = self.count.wrapping_sub(count);
    }

    /// So many bits, 32 at the most, as a number.
    #[inline]
    pub(crate) fn get(&mut self, count: u32) -> u32 {
        if self.count < count {
            self.fill();
        }
        let [a, b, c, d, ..] = (self.held & !u64::MAX.wrapping_shl(count)).to_le_bytes();
        self.drop(count);
        u32::from_le_bytes([a, b, c, d])
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.get(1) == 1
    }

    /// How many ones there are before a zero, which is read too: so many at the most, and then there is none.
    #[inline]
    pub(crate) fn ones(&mut self, most: u32) -> u32 {
        if self.count < FILLED {
            self.fill();
        }
        let own = self.held.trailing_ones();
        if own < most {
            self.drop(own.wrapping_add(1));
            own
        } else {
            self.drop(most);
            most
        }
    }

    /// A number of which it is told first how many bits it has.
    pub(crate) fn number(&mut self) -> Option<u32> {
        match self.ones(LONGEST) {
            LONGEST => None,
            own @ (0 | 1) => Some(own),
            own => {
                let below = own.wrapping_sub(1);
                Some(self.get(below) | 1u32.wrapping_shl(below))
            }
        }
    }

    /// One of the numbers from 0 to `most`, which is less than 2^31: the first of them have a bit less.
    #[inline]
    pub(crate) fn among(&mut self, most: u32) -> u32 {
        if most == 0 {
            return 0;
        }
        let long = u32::BITS.wrapping_sub(most.leading_zeros());
        let short = 1u32.wrapping_shl(long).wrapping_sub(most).wrapping_sub(1);
        let own = self.get(long.wrapping_sub(1));
        if own < short {
            return own;
        }
        own.wrapping_mul(2).wrapping_sub(short).wrapping_add(self.get(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_come_as_they_are_stored() {
        let mut bits = Bits::new(&[0b1010_0111, 0b0110_1101, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]);
        assert_eq!((bits.ones(17), bits.get(3)), (3, 0b010));
        assert_eq!((bits.flag(), bits.flag(), bits.get(1)), (true, true, 0));
        assert_eq!((bits.get(5), bits.ones(17), bits.ones(LONGEST)), (0b11011, 0, LONGEST));
        // (15 are left, and past the end there are zeros.)
        assert_eq!((bits.get(32), bits.number(), bits.ones(4)), (0x7FFF, Some(0), 0));
        // Three ones and a zero: two more bits, and a one above them.
        assert_eq!(Bits::new(&[0b0010_0111]).number(), Some(0b110));
    }

    /// Of 0 to 4 the first three have two bits, and the others three.
    #[test]
    fn the_first_of_some_have_a_bit_less() {
        let mut bits = Bits::new(&[0b1110_0100, 0b0000_0001]);
        assert_eq!([0; 5].map(|_: u8| bits.among(4)), [0, 1, 2, 4, 0]);
        assert_eq!(Bits::new(&[1]).among(1), 1);
        assert_eq!(Bits::new(&[0xFF; 8]).among(0x7FFF_FFFF), 0x7FFF_FFFF);
    }
}
