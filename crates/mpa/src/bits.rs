//! Bits, the first of a byte being its highest.

/// The bits of a frame. Past its end they are 0, and that is told.
#[derive(Clone, Copy, Debug)]
pub struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    pub at: usize,
}

impl<'a> Bits<'a> {
    /// All of these.
    #[must_use]
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The number that the next bits are: up to 16 of them.
    #[inline]
    pub fn read(&mut self, bits: u8) -> u16 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let four = rest.first_chunk::<4>().copied().unwrap_or_else(|| {
            let mut own = rest.iter().copied();
            std::array::from_fn(|_| own.next().unwrap_or(0))
        });
        let skip = u32::try_from(self.at & 7).unwrap_or(0);
        self.at = self.at.saturating_add(bits.into());
        let own = u32::from_be_bytes(four).wrapping_shl(skip).wrapping_shr(16);
        u16::try_from(own.checked_shr(16u32.wrapping_sub(bits.into())).unwrap_or(0)).unwrap_or(0)
    }

    /// The next 32 bits, which are not taken.
    #[inline]
    #[must_use]
    pub fn next(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let eight = rest.first_chunk::<8>().copied().unwrap_or_else(|| {
            let mut own = rest.iter().copied();
            std::array::from_fn(|_| own.next().unwrap_or(0))
        });
        let skip = u32::try_from(self.at & 7).unwrap_or(0);
        let own = u64::from_be_bytes(eight).wrapping_shl(skip).wrapping_shr(32);
        u32::try_from(own).unwrap_or(0)
    }

    /// Whether the next bit is set.
    pub fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// A number that counts something.
    pub fn count(&mut self, bits: u8) -> usize {
        self.read(bits).into()
    }

    /// Whether more was read than there is.
    #[must_use]
    pub fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}
