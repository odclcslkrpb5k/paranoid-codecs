//! Bits, the first of a byte being its highest.

/// Bits of data that go on without end: past what there is they are 0.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next 32 bits, the first the highest, and none of them read.
    #[inline]
    pub(crate) fn next(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let eight =
            rest.first_chunk::<8>().map_or_else(|| last(rest), |own| u64::from_be_bytes(*own));
        let eight = eight.wrapping_shl(u32::try_from(self.at & 7).unwrap_or(0));
        u32::try_from(eight.wrapping_shr(32)).unwrap_or(0)
    }

    #[inline]
    pub(crate) fn skip(&mut self, bits: u32) {
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(usize::MAX));
    }

    /// The number that the next bits are: 1 to 32 of them.
    #[inline]
    pub(crate) fn read(&mut self, bits: u32) -> u32 {
        let own = self.next().wrapping_shr(32u32.wrapping_sub(bits));
        self.skip(bits);
        own
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// Whether more was read than there was.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}

/// The last bytes, fewer than 8, and then zeros.
#[cold]
fn last(rest: &[u8]) -> u64 {
    let mut eight = [0; 8];
    for (to, from) in eight.iter_mut().zip(rest) {
        *to = *from;
    }
    u64::from_be_bytes(eight)
}
