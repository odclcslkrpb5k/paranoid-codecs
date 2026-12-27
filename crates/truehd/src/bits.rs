//! Bits, the first of a byte being its highest.

/// The bits of a part of a packet. Past its end they are 0, and that is told.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    pub(crate) data: &'a [u8],
    /// How many bits were read.
    pub(crate) at: usize,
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
            let mut own = rest.iter().copied();
            std::array::from_fn(|_| own.next().unwrap_or(0))
        });
        let skip = u32::try_from(self.at & 7).unwrap_or(0);
        let own = u64::from_be_bytes(eight).wrapping_shl(skip).wrapping_shr(32);
        u32::try_from(own).unwrap_or(0)
    }

    /// The number that the next bits are: up to 32 of them.
    #[inline]
    pub(crate) fn read(&mut self, bits: u32) -> u32 {
        let own = self.next().checked_shr(32u32.wrapping_sub(bits)).unwrap_or(0);
        self.skip(usize::try_from(bits).unwrap_or(0));
        own
    }

    /// The number that the next bits are, the first of which says that it is less than 0.
    #[inline]
    pub(crate) fn signed(&mut self, bits: u32) -> i32 {
        let own = self.next().cast_signed().checked_shr(32u32.wrapping_sub(bits)).unwrap_or(0);
        self.skip(usize::try_from(bits).unwrap_or(0));
        own
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// A number that counts something, or says where it is in a table.
    #[inline]
    pub(crate) fn count(&mut self, bits: u32) -> usize {
        usize::try_from(self.read(bits)).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn skip(&mut self, bits: usize) {
        self.at = self.at.saturating_add(bits);
    }

    /// Whether more was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}
