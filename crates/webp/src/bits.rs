//! Bits as lossless data has them: the lowest of each byte first.

pub(crate) struct Bits<'a> {
    rest: &'a [u8],
    held: u64,
    count: u32,
    over: bool,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { rest: data, held: 0, count: 0, over: false }
    }

    /// Holds 32 bits or more, if there are so many.
    #[inline]
    fn fill(&mut self) {
        if self.count >= 32 {
            return;
        }
        if let Some((four, rest)) = self.rest.split_first_chunk::<4>() {
            self.held |= u64::from(u32::from_le_bytes(*four)).wrapping_shl(self.count);
            self.count = self.count.wrapping_add(32);
            self.rest = rest;
            return;
        }
        while let Some((&byte, rest)) = self.rest.split_first()
            && self.count < 56
        {
            self.held |= u64::from(byte).wrapping_shl(self.count);
            self.count = self.count.wrapping_add(8);
            self.rest = rest;
        }
    }

    /// The next bits, of which not more than 32 are looked at; past the end they are 0.
    #[inline]
    pub(crate) fn window(&mut self) -> u32 {
        self.fill();
        let [a, b, c, d, ..] = self.held.to_le_bytes();
        u32::from_le_bytes([a, b, c, d])
    }

    /// Goes on by so many, fewer than 32.
    #[inline]
    pub(crate) fn skip(&mut self, count: u32) {
        if count > self.count {
            (self.over, self.held, self.count) = (true, 0, 0);
            return;
        }
        self.held = self.held.wrapping_shr(count);
        self.count = self.count.wrapping_sub(count);
    }

    /// The next `count` bits as a number, 24 at most.
    #[inline]
    pub(crate) fn read(&mut self, count: u32) -> u32 {
        let bits = self.window() & 1u32.wrapping_shl(count).wrapping_sub(1);
        self.skip(count);
        bits
    }

    /// Whether more was asked for than there was.
    pub(crate) fn is_over(&self) -> bool {
        self.over
    }
}
