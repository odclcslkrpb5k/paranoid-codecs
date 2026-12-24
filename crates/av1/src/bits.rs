//! Bits of headers, the highest first (§4.10).

use crate::Error;

#[derive(Clone, Copy)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    pub(crate) fn flag(&mut self) -> Result<bool, Error> {
        let byte = self.data.get(self.at / 8).ok_or(Error::Truncated)?;
        let shift = 7u32.wrapping_sub(u32::try_from(self.at % 8).unwrap_or(0));
        self.at = self.at.saturating_add(1);
        Ok(byte.wrapping_shr(shift) & 1 == 1)
    }

    /// `f(n)`: a number of up to 32 bits.
    pub(crate) fn number(&mut self, count: u32) -> Result<u32, Error> {
        let mut v = 0u32;
        for _ in 0..count.min(32) {
            v = v.wrapping_shl(1) | u32::from(self.flag()?);
        }
        Ok(v)
    }

    pub(crate) fn small(&mut self, count: u32) -> Result<u8, Error> {
        Ok(u8::try_from(self.number(count.min(8))?).unwrap_or(u8::MAX))
    }

    /// `su(n)`: with a sign, which is the highest bit.
    pub(crate) fn signed(&mut self, count: u32) -> Result<i32, Error> {
        let spare = 32u32.wrapping_sub(count);
        Ok(self.number(count)?.wrapping_shl(spare).cast_signed().wrapping_shr(spare))
    }

    /// `ns(n)`: a number less than `most`, in no more bits than it takes.
    pub(crate) fn below(&mut self, most: u32) -> Result<u32, Error> {
        let bits = 32u32.wrapping_sub(most.leading_zeros());
        if bits == 0 {
            return Ok(0);
        }
        let short = 1u32.checked_shl(bits).unwrap_or(0).wrapping_sub(most);
        let v = self.number(bits.wrapping_sub(1))?;
        if v < short {
            return Ok(v);
        }
        let more = u32::from(self.flag()?);
        Ok(v.wrapping_mul(2).wrapping_sub(short).wrapping_add(more))
    }

    /// `uvlc()`: as many zeros as there are bits after the next one.
    pub(crate) fn long(&mut self) -> Result<u32, Error> {
        let mut zeros = 0u32;
        while !self.flag()? {
            zeros = zeros.wrapping_add(1);
        }
        if zeros >= 32 {
            return Ok(u32::MAX);
        }
        let v = self.number(zeros)?;
        Ok(v.wrapping_add(1u32.wrapping_shl(zeros)).wrapping_sub(1))
    }

    /// What is after the byte the last bit read was in.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.at.div_ceil(8)..).unwrap_or_default()
    }
}
