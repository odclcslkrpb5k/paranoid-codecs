//! Bits, the first of each byte first.

#[derive(Clone, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// Where the next bit is, and where the last one was.
    at: usize,
    end: usize,
}

impl<'a> Bits<'a> {
    /// The bits from one place to another.
    pub(crate) fn new(data: &'a [u8], from: usize, end: usize) -> Self {
        Self { data, at: from, end: end.min(data.len().saturating_mul(8)) }
    }

    pub(crate) fn at(&self) -> usize {
        self.at
    }

    pub(crate) fn left(&self) -> usize {
        self.end.saturating_sub(self.at)
    }

    /// More were read than there are.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.end
    }

    /// The next 32 bits. Past the end there are zeros.
    #[inline]
    pub(crate) fn peek(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let own = rest.first_chunk::<8>().map_or_else(
            || {
                let mut own = [0; 8];
                for (to, from) in own.iter_mut().zip(rest) {
                    *to = *from;
                }
                u64::from_be_bytes(own)
            },
            |own| u64::from_be_bytes(*own),
        );
        let within = u32::from(self.at.to_le_bytes()[0] & 7);
        let [a, b, c, d, ..] = own.wrapping_shl(within).to_be_bytes();
        u32::from_be_bytes([a, b, c, d])
    }

    #[inline]
    pub(crate) fn skip(&mut self, count: usize) {
        self.at = self.at.saturating_add(count);
    }

    /// So many bits, 32 at the most, as a number.
    #[inline]
    pub(crate) fn get(&mut self, count: u8) -> u32 {
        let own = u64::from(self.peek()).wrapping_shl(count.into());
        self.skip(count.into());
        let [a, b, c, d, ..] = own.to_be_bytes();
        u32::from_be_bytes([a, b, c, d])
    }

    #[inline]
    pub(crate) fn place(&mut self, count: u8) -> usize {
        usize::try_from(self.get(count)).unwrap_or(usize::MAX)
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.get(1) == 1
    }

    /// To where the next byte begins.
    pub(crate) fn align(&mut self) {
        self.at = self.at.saturating_add(7) & !7;
    }
}
