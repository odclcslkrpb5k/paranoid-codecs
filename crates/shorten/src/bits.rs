//! Bits, the first of each byte first; and the one kind of number that the format has.

/// Why a number was not read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The bytes end before it does.
    Short,
    /// It is not of this format.
    Wrong,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    at: usize,
}

impl<'a> Bits<'a> {
    /// After so many bits of the first byte.
    pub(crate) fn new(data: &'a [u8], at: usize) -> Self {
        Self { data, at }
    }

    pub(crate) fn at(&self) -> usize {
        self.at
    }

    /// The next bits from the highest on, of which 57 at the least are there; past the end there are zeros.
    #[inline]
    fn peek(&self) -> u64 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let own = rest.first_chunk::<8>().map_or_else(
            || {
                let mut own = [0; 8];
                for (to, from) in own.iter_mut().zip(rest) {
                    *to = *from;
                }
                own
            },
            |own| *own,
        );
        let [.., low] = self.at.to_be_bytes();
        u64::from_be_bytes(own).wrapping_shl(u32::from(low & 7))
    }

    /// Goes on, but not past the end.
    #[inline]
    fn skip(&mut self, count: u32) -> Result<(), Stop> {
        let to = self.at.saturating_add(usize::try_from(count).unwrap_or(usize::MAX));
        if to > self.data.len().saturating_mul(8) {
            return Err(Stop::Short);
        }
        self.at = to;
        Ok(())
    }

    /// A number: how many zeros there are before a one says what is above its lowest bits, 31 at the most, which follow.
    #[inline]
    pub(crate) fn number(&mut self, low: u32) -> Result<u32, Stop> {
        let mut own = self.peek();
        let mut zeros = own.leading_zeros();
        // (As good as none has so many zeros that they and what follows are not there at once.)
        if zeros > 24 {
            zeros = 0;
            while own.leading_zeros() > 24 {
                self.skip(24)?;
                zeros = zeros.saturating_add(24);
                own = self.peek();
            }
            let more = own.leading_zeros();
            zeros = zeros.saturating_add(more);
            self.skip(more)?;
        } else {
            self.skip(zeros)?;
        }
        if zeros > u32::MAX.wrapping_shr(low) {
            return Err(Stop::Wrong);
        }
        let own = self.peek().wrapping_shl(1);
        self.skip(low.wrapping_add(1))?;
        // (In two steps, as there may be none.)
        let [_, _, _, _, a, b, c, d] =
            own.wrapping_shr(1).wrapping_shr(63u32.wrapping_sub(low)).to_be_bytes();
        Ok(zeros.wrapping_shl(low) | u32::from_be_bytes([a, b, c, d]))
    }

    /// One that can be less than 0: its lowest bit says so, and there is one more of those.
    #[inline]
    pub(crate) fn signed(&mut self, low: u32) -> Result<i32, Stop> {
        let own = self.number(low.wrapping_add(1))?;
        Ok(own.wrapping_shr(1).cast_signed() ^ (own & 1).cast_signed().wrapping_neg())
    }
}
