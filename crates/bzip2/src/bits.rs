//! Bits, the highest of each byte first.

use crate::Error;

#[derive(Debug, Clone)]
pub(crate) struct Bits<'a> {
    rest: &'a [u8],
    /// The next bits, from the highest on.
    word: u64,
    /// How many of them there are.
    have: u32,
    /// How many bytes were taken as 0 because there are none.
    missing: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(rest: &'a [u8]) -> Self {
        Self { rest, word: 0, have: 0, missing: 0 }
    }

    /// The next 32 bits, the first being the highest; zeros behind the end.
    #[inline]
    pub(crate) fn peek(&mut self) -> u32 {
        while self.have <= 56 {
            let byte = if let Some((&byte, rest)) = self.rest.split_first() {
                self.rest = rest;
                byte
            } else {
                self.missing = self.missing.saturating_add(1);
                0
            };
            self.word |= u64::from(byte).wrapping_shl(56u32.wrapping_sub(self.have));
            self.have = self.have.wrapping_add(8);
        }
        u32::try_from(self.word.wrapping_shr(32)).unwrap_or(0)
    }

    /// Passes over `count` bits, at most 32, of those that were looked at.
    #[inline]
    pub(crate) fn skip(&mut self, count: u32) {
        self.word = self.word.wrapping_shl(count);
        self.have = self.have.saturating_sub(count);
    }

    /// A number of `count` bits, 1 to 32.
    pub(crate) fn take(&mut self, count: u32) -> u32 {
        let out = self.peek().wrapping_shr(32u32.wrapping_sub(count));
        self.skip(count);
        out
    }

    /// An error if more was taken than there is.
    #[inline]
    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.missing.saturating_mul(8) > self.have { Err(Error::CutShort) } else { Ok(()) }
    }

    /// What comes from the next whole byte on, of all the data that this began with.
    pub(crate) fn rest(&self, all: &'a [u8]) -> &'a [u8] {
        // (Whole bytes that were taken in and not used, less those that are not there.)
        let unused = usize::try_from((self.have / 8).saturating_sub(self.missing)).unwrap_or(0);
        let left = self.rest.len().saturating_add(unused);
        all.get(all.len().saturating_sub(left)..).unwrap_or_default()
    }
}
