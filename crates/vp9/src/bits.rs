//! The bits of a frame's header (§9.1).

use crate::Error;

pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many are read.
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub(crate) fn flag(&mut self) -> Result<bool, Error> {
        let own = self.data.get(self.at / 8).ok_or(Error::Truncated)?;
        let bit = u32::try_from(self.at & 7).unwrap_or(0);
        self.at = self.at.saturating_add(1);
        Ok(own.wrapping_shl(bit) & 0x80 != 0)
    }

    /// So many bits, the first of which counts most; no more than 32.
    pub(crate) fn number(&mut self, bits: u32) -> Result<u32, Error> {
        let mut own = 0u32;
        for _ in 0..bits {
            own = own.wrapping_shl(1) | u32::from(self.flag()?);
        }
        Ok(own)
    }

    pub(crate) fn small(&mut self, bits: u32) -> Result<u8, Error> {
        Ok(u8::try_from(self.number(bits)?).unwrap_or(u8::MAX))
    }

    /// So many bits, and whether it is less than nothing (`s(n)`).
    pub(crate) fn signed(&mut self, bits: u32) -> Result<i16, Error> {
        let own = i16::try_from(self.number(bits)?).unwrap_or(0);
        Ok(if self.flag()? { own.wrapping_neg() } else { own })
    }

    /// How many bytes are begun.
    pub(crate) fn bytes(&self) -> usize {
        self.at.div_ceil(8)
    }
}
