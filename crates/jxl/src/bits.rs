//! Bits, the lowest of each byte first, and the ways headers have to write numbers (Annex B); and what work may still
//! be done for them.

use crate::num::{long, low, size};
use crate::{Error, Work};

/// One of the four ways a number may be written: so many bits, and what is added to them.
pub(crate) type Way = (u32, u32);

#[derive(Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    /// How many bits were read.
    at: usize,
    pub(crate) work: Work,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8], work: Work) -> Self {
        Self { data, at: 0, work }
    }

    /// The next bits, 25 at least; zeros after the end.
    #[inline]
    fn ahead(&self) -> u64 {
        let rest = self.data.get(self.at / 8..).unwrap_or_default();
        let word = match rest.first_chunk::<8>() {
            Some(word) => u64::from_le_bytes(*word),
            None => rest.iter().rev().fold(0u64, |v, &b| v.wrapping_shl(8) | u64::from(b)),
        };
        word.wrapping_shr(low(long(self.at)) & 7)
    }

    /// The next `count` bits, 32 at most, without passing them.
    #[inline]
    pub(crate) fn peek(&self, count: u32) -> u32 {
        low(self.ahead() & 1u64.wrapping_shl(count).wrapping_sub(1))
    }

    #[inline]
    pub(crate) fn pass(&mut self, count: u32) -> Result<(), Error> {
        self.at = self.at.saturating_add(size(count));
        if self.at > self.data.len().saturating_mul(8) { Err(Error::Truncated) } else { Ok(()) }
    }

    /// 32 bits at most.
    #[inline]
    pub(crate) fn read(&mut self, count: u32) -> Result<u32, Error> {
        let v = self.peek(count);
        self.pass(count)?;
        Ok(v)
    }

    pub(crate) fn flag(&mut self) -> Result<bool, Error> {
        Ok(self.read(1)? == 1)
    }

    /// `U32`.
    pub(crate) fn number(&mut self, ways: [Way; 4]) -> Result<u32, Error> {
        let which = self.read(2)?;
        let (bits, more) = ways.get(size(which)).copied().unwrap_or_default();
        self.read(bits)?.checked_add(more).ok_or(Error::Corrupt("a number too large"))
    }

    /// `U64`.
    pub(crate) fn long(&mut self) -> Result<u64, Error> {
        let short = |v: u32, more: u64| u64::from(v).wrapping_add(more);
        Ok(match self.read(2)? {
            0 => 0,
            1 => short(self.read(4)?, 1),
            2 => short(self.read(8)?, 17),
            _ => {
                let mut v = u64::from(self.read(12)?);
                let mut shift = 12u32;
                while self.flag()? {
                    let more = u64::from(self.read(if shift == 60 { 4 } else { 8 })?);
                    v |= more.wrapping_shl(shift);
                    if shift == 60 {
                        break;
                    }
                    shift = shift.wrapping_add(8);
                }
                v
            }
        })
    }

    /// `Enum`.
    pub(crate) fn kind(&mut self) -> Result<u32, Error> {
        self.number([(0, 0), (0, 1), (4, 2), (6, 18)])
    }

    /// `F16`.
    pub(crate) fn half(&mut self) -> Result<f32, Error> {
        let v = self.read(16)?;
        let (sign, exponent, rest) = (v & 0x8000, v.wrapping_shr(10) & 31, v & 1023);
        let sized = match exponent {
            31 => return Err(Error::Corrupt("a number without end")),
            // (Smaller than any with an exponent: so many of the least there is.)
            0 => crate::num::real(rest.cast_signed()) * 2f32.powi(-24),
            _ => {
                f32::from_bits(exponent.wrapping_add(112).wrapping_shl(23) | rest.wrapping_shl(13))
            }
        };
        Ok(if sign == 0 { sized } else { -sized })
    }

    pub(crate) fn halves(&mut self, to: &mut [f32]) -> Result<(), Error> {
        for v in to {
            *v = self.half()?;
        }
        Ok(())
    }

    /// To the next whole byte: there are only zeros before it.
    pub(crate) fn align(&mut self) -> Result<(), Error> {
        let spare = self.at.wrapping_neg() & 7;
        if self.read(u32::try_from(spare).unwrap_or(0))? != 0 {
            return Err(Error::Corrupt("padding that is something"));
        }
        Ok(())
    }

    /// What comes after the byte the last bit read was in.
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.data.get(self.at.div_ceil(8)..).unwrap_or_default()
    }

    /// Passes what later versions of the format may have to say.
    pub(crate) fn extensions(&mut self) -> Result<(), Error> {
        let which = self.long()?;
        let mut total = 0usize;
        for _ in 0..which.count_ones() {
            let one = usize::try_from(self.long()?).unwrap_or(usize::MAX);
            total = total.saturating_add(one);
        }
        self.at = self.at.saturating_add(total);
        self.pass(0)
    }
}
