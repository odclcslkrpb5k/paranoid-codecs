//! Bits, the last of each byte first.

/// Bits that are held at once, after [`Bits::fill`] never fewer than 56.
const HELD: u32 = 64;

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

    /// How many ones there are before a zero, which is read too.
    #[inline]
    pub(crate) fn ones(&mut self) -> u32 {
        let mut all = 0u32;
        loop {
            let own = self.held.trailing_ones();
            if own < self.count {
                self.drop(own.wrapping_add(1));
                return all.wrapping_add(own);
            }
            all = all.wrapping_add(self.count);
            (self.held, self.count) = (0, 0);
            self.fill();
        }
    }

    /// How many bits are left: fewer than none if more were read than there are.
    pub(crate) fn left(&self) -> i64 {
        let left = i64::try_from(self.data.len()).unwrap_or(i64::MAX);
        let left = left.saturating_sub(i64::try_from(self.next).unwrap_or(i64::MAX));
        left.saturating_mul(8).saturating_add(self.count.into())
    }
}
