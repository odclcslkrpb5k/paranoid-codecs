//! Bits of a frame, the highest of a byte first. After its end there are zeros, as the format has it.

/// Bits that are read one after the other.
pub(crate) struct Bits<'a> {
    /// The next ones, the first the highest.
    next: u64,
    /// How many of those there are.
    left: u32,
    rest: &'a [u8],
    /// How many bits are missing at the end of what was read.
    over: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(rest: &'a [u8]) -> Self {
        Self { next: 0, left: 0, rest, over: 0 }
    }

    /// The number that the next bits are, up to 32 of them.
    #[inline]
    pub(crate) fn read(&mut self, count: u32) -> u32 {
        if self.left < count {
            self.fill();
        }
        // (Twice, as a shift by 64 is none.)
        let own = self.next.wrapping_shr(1).wrapping_shr(63u32.wrapping_sub(count));
        self.next = self.next.wrapping_shl(count);
        self.left = self.left.wrapping_sub(count);
        u32::try_from(own).unwrap_or(0)
    }

    /// 32 more, if there are fewer than 32.
    fn fill(&mut self) {
        let own = if let Some((own, rest)) = self.rest.split_first_chunk::<4>() {
            self.rest = rest;
            u32::from_be_bytes(*own)
        } else {
            let mut all = [0; 4];
            for (to, own) in all.iter_mut().zip(self.rest) {
                *to = *own;
            }
            let there = u32::try_from(self.rest.len()).unwrap_or(0);
            self.over = self.over.saturating_add(32u32.saturating_sub(there.saturating_mul(8)));
            self.rest = &[];
            u32::from_be_bytes(all)
        };
        self.next |= u64::from(own).wrapping_shl(32u32.wrapping_sub(self.left));
        self.left = self.left.saturating_add(32);
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// A number with a sign, of so many bits.
    pub(crate) fn signed(&mut self, count: u32) -> i32 {
        let up = 32u32.wrapping_sub(count);
        self.read(count).wrapping_shl(up).cast_signed().wrapping_shr(up)
    }

    /// How many bits have not been read; below 0 where more were read than there are.
    pub(crate) fn unread(&self) -> i64 {
        let rest = i64::try_from(self.rest.len()).unwrap_or(i64::MAX).saturating_mul(8);
        rest.saturating_add(self.left.into()).saturating_sub(self.over.into())
    }
}
