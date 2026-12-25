//! Bits of headers, the highest first, and the units they are in (§7.3.1, §9.2).

use crate::{Error, many};

/// What a unit holds, without the bytes that keep it from looking like the start of another (§7.3.1.1): 3 after two zeros.
pub(crate) fn plain(unit: &[u8]) -> Result<Vec<u8>, Error> {
    let mut out: Vec<u8> = many(0, 0)?;
    out.try_reserve_exact(unit.len()).map_err(|_e| Error::OutOfMemory)?;
    let mut zeros = 0u8;
    for &byte in unit {
        if zeros >= 2 && byte == 3 {
            zeros = 0;
            continue;
        }
        zeros = if byte == 0 { zeros.saturating_add(1) } else { 0 };
        out.push(byte);
    }
    Ok(out)
}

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

    /// `u(n)`: a number of up to 32 bits.
    pub(crate) fn number(&mut self, count: u32) -> Result<u32, Error> {
        let mut v = 0u32;
        for _ in 0..count.min(32) {
            v = v.wrapping_shl(1) | u32::from(self.flag()?);
        }
        Ok(v)
    }

    pub(crate) fn byte(&mut self, count: u32) -> Result<u8, Error> {
        Ok(u8::try_from(self.number(count.min(8))?).unwrap_or(u8::MAX))
    }

    pub(crate) fn skip(&mut self, count: u32) -> Result<(), Error> {
        for _ in 0..count {
            self.flag()?;
        }
        Ok(())
    }

    /// `ue(v)`: as many zeros as there are bits after the next one.
    pub(crate) fn long(&mut self) -> Result<u32, Error> {
        let mut zeros = 0u32;
        while !self.flag()? {
            zeros = zeros.wrapping_add(1);
            if zeros > 31 {
                return Err(Error::Corrupt("a number in a header that is too large"));
            }
        }
        let v = self.number(zeros)?;
        Ok(v.wrapping_add(1u32.wrapping_shl(zeros)).wrapping_sub(1))
    }

    /// [`Self::long`], which is to be no more than `most`.
    pub(crate) fn most(&mut self, most: u32, wrong: &'static str) -> Result<u32, Error> {
        let v = self.long()?;
        if v > most { Err(Error::Corrupt(wrong)) } else { Ok(v) }
    }

    /// `se(v)`, which is to be within `least` and `most`.
    pub(crate) fn signed(
        &mut self,
        (least, most): (i32, i32),
        wrong: &'static str,
    ) -> Result<i32, Error> {
        let v = self.long()?;
        let size = v.wrapping_add(1).wrapping_shr(1).cast_signed();
        let v = if v & 1 == 1 { size } else { size.wrapping_neg() };
        if v < least || v > most { Err(Error::Corrupt(wrong)) } else { Ok(v) }
    }

    /// The byte after the one the last bit read was in.
    pub(crate) fn next_byte(&self) -> usize {
        self.at.div_ceil(8)
    }
}
