//! Bits of a frame, the first of a byte being its highest.

/// Reads numbers one after the other. Past the end all bits are 0, and [`Bits::is_over`] says so.
#[derive(Clone, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next 16 bits, which stay to be read.
    fn next(&self) -> u16 {
        let mut three = [0u8; 4];
        for (to, own) in
            three.iter_mut().skip(1).zip(self.data.iter().skip(self.at.wrapping_shr(3))).take(3)
        {
            *to = *own;
        }
        let past = u32::try_from(self.at & 7).unwrap_or(0);
        let [_, high, low, _] = u32::from_be_bytes(three).wrapping_shl(past).to_be_bytes();
        u16::from_be_bytes([high, low])
    }

    /// A number of 0 to 16 bits.
    pub(crate) fn read(&mut self, bits: u8) -> u16 {
        let own = u32::from(self.next()).wrapping_shr(16u32.saturating_sub(bits.into()));
        self.skip(bits.into());
        u16::try_from(own).unwrap_or(0)
    }

    pub(crate) fn count(&mut self, bits: u8) -> usize {
        self.read(bits).into()
    }

    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) != 0
    }

    /// A number of 1 to 16 bits that can be less than 0.
    pub(crate) fn number(&mut self, bits: u8) -> i16 {
        let past = 16u32.saturating_sub(bits.into());
        self.read(bits).wrapping_shl(past).cast_signed().wrapping_shr(past)
    }

    /// One of a kind's codes, by its number: how many bits each has stands second, in the order of the codes, which are in rising order.
    pub(crate) fn code(&mut self, codes: &[(u8, u8)]) -> Option<usize> {
        let next = u32::from(self.next());
        let mut first = 0u32;
        for ((_, length), number) in codes.iter().zip(0..) {
            first = first.saturating_add(0x1_0000u32.wrapping_shr((*length).into()));
            if next < first {
                self.skip((*length).into());
                return Some(number);
            }
        }
        None
    }

    /// One of codes that are told by how many there are of 1 bit, of 2 and so on: its number, in rising order.
    pub(crate) fn counted(&mut self, counts: &[u8]) -> Option<usize> {
        let mut left = u32::from(self.next());
        let mut number = 0u32;
        for (count, length) in counts.iter().zip(1u32..=16) {
            let past = 16u32.saturating_sub(length);
            let all = u32::from(*count).wrapping_shl(past);
            if left < all {
                self.skip(usize::try_from(length).unwrap_or(0));
                return usize::try_from(number.wrapping_add(left.wrapping_shr(past))).ok();
            }
            left = left.wrapping_sub(all);
            number = number.wrapping_add((*count).into());
        }
        None
    }

    /// Goes on so many bits later.
    #[cfg(test)]
    pub(crate) fn pass(&mut self, bits: usize) {
        self.skip(bits);
    }

    /// How many bits were read.
    #[cfg(test)]
    pub(crate) fn place(&self) -> usize {
        self.at
    }

    fn skip(&mut self, bits: usize) {
        self.at = self.at.saturating_add(bits);
    }

    /// Whether more was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}
