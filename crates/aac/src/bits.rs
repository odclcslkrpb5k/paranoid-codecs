//! Bits, the first of a byte being its highest.

/// The bits of a frame, or of a part of one. Past their end they are 0, and that is told.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The next that is read, and the first that is not of this part: counted from the first of the bytes.
    pub(crate) at: usize,
    pub(crate) end: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0, end: data.len().saturating_mul(8) }
    }

    /// The next 32 bits, which are not taken yet. (What is past the end is told by [`Self::is_over`] alone.)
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
    pub(crate) fn read(&mut self, bits: u8) -> u32 {
        let own = self.next().checked_shr(32u32.wrapping_sub(bits.into())).unwrap_or(0);
        self.at = self.at.saturating_add(bits.into());
        own
    }

    /// Whether the next bit is 1.
    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// The number that the next bits are, for places in tables and counts.
    #[inline]
    pub(crate) fn count(&mut self, bits: u8) -> usize {
        usize::try_from(self.read(bits)).unwrap_or(0)
    }

    /// The low eight of the next bits: all of them if there are up to 8.
    #[inline]
    pub(crate) fn small(&mut self, bits: u8) -> u8 {
        let [.., low] = self.read(bits).to_be_bytes();
        low
    }

    /// The next bits as a number that is counted with, up to 16 of them.
    #[inline]
    pub(crate) fn number(&mut self, bits: u8) -> i32 {
        i32::try_from(self.read(bits)).unwrap_or(0)
    }

    pub(crate) fn skip(&mut self, bits: usize) {
        self.at = self.at.saturating_add(bits);
    }

    /// Goes on where a byte begins.
    pub(crate) fn align(&mut self) {
        self.at = self.at.saturating_add(7) & !7;
    }

    /// Those that are left.
    pub(crate) fn left(&self) -> usize {
        self.end.saturating_sub(self.at)
    }

    /// Takes the next bits as a part of their own.
    pub(crate) fn part(&mut self, bits: usize) -> Self {
        let end = self.at.saturating_add(bits).min(self.end);
        let own = Self { end, ..*self };
        self.skip(bits);
        own
    }

    /// Whether more was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.end
    }
}
