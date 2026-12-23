//! Bits as lossless data has them: the lowest of each byte first.

pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// The next byte to be held; and what is held already, from its lowest bit on.
    at: usize,
    held: u64,
    /// How many of them count; less than 0 when more was asked for than there was.
    count: i32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0, held: 0, count: 0 }
    }

    /// Holds 56 bits or more, if there are so many. (It is to be called before fewer than none are left:
    /// after 56 bits at most.)
    #[inline]
    pub(crate) fn fill(&mut self) {
        if let Some(eight) = self.data.get(self.at..).and_then(|rest| rest.first_chunk::<8>()) {
            // As many whole bytes as there is room for; those of the next that come with them come again,
            // the same, the next time. (No branch on how many: it is as good as random.)
            let count = self.count.cast_unsigned();
            self.held |= u64::from_le_bytes(*eight).wrapping_shl(count);
            let bytes = 63u32.wrapping_sub(count).wrapping_shr(3);
            self.at = self.at.wrapping_add(usize::try_from(bytes).unwrap_or(0));
            self.count |= 0x38;
            return;
        }
        while (0..56).contains(&self.count)
            && let Some(&byte) = self.data.get(self.at)
        {
            self.held |= u64::from(byte).wrapping_shl(self.count.cast_unsigned());
            self.count = self.count.wrapping_add(8);
            self.at = self.at.wrapping_add(1);
        }
    }

    /// The next bits of those held already, of which not more than 32 are looked at; past the end they
    /// are 0.
    #[inline]
    pub(crate) fn held(&self) -> u32 {
        let [a, b, c, d, ..] = self.held.to_le_bytes();
        u32::from_le_bytes([a, b, c, d])
    }

    /// Goes on by so many, fewer than 32.
    #[inline]
    pub(crate) fn skip(&mut self, count: u32) {
        // (Past the end nothing comes any more, and what is asked for once more is still too much.)
        self.held = self.held.wrapping_shr(count);
        self.count = self.count.saturating_sub_unsigned(count);
    }

    /// The next `count` bits as a number, 24 at most.
    #[inline]
    pub(crate) fn read(&mut self, count: u32) -> u32 {
        self.fill();
        let bits = self.held() & 1u32.wrapping_shl(count).wrapping_sub(1);
        self.skip(count);
        bits
    }

    /// Whether more was asked for than there was.
    pub(crate) fn is_over(&self) -> bool {
        self.count < 0
    }
}
