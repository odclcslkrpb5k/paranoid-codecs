//! Codes for what is written, and the bits that are written with them.

use crate::{Error, reserve};
use paranoid_deflate::code_lengths;

/// The longest code of JPEG.
const LONGEST: usize = 16;
/// Tables of a scan: those of light and of colours, for the first number of a block and for the others. A scan has one kind or both.
pub(crate) const TABLES: usize = 4;

/// Where the numbers of a scan go: once they are counted, and once they are written.
pub(crate) trait Out {
    /// A number of a table, and bits that follow it, 16 at the most.
    fn number(&mut self, table: usize, own: u8, more: u32, count: u32);
    /// Only bits, 16 at the most.
    fn bits(&mut self, own: u32, count: u32);
}

/// How often each number is there.
pub(crate) struct Counts(pub(crate) [[u32; 256]; TABLES]);

impl Out for Counts {
    #[inline]
    fn number(&mut self, table: usize, own: u8, _: u32, _: u32) {
        let count = self.0.get_mut(table).and_then(|all| all.get_mut(usize::from(own)));
        if let Some(count) = count {
            *count = count.saturating_add(1);
        }
    }

    fn bits(&mut self, _: u32, _: u32) {}
}

/// The codes of a table: each with how many bits it has.
pub(crate) struct Codes {
    own: [(u32, u32); 256],
    /// How long each is, 0 if it is not there.
    lengths: [u8; 256],
}

impl Codes {
    /// None at all.
    pub(crate) const NONE: Self = Self { own: [(0, 0); 256], lengths: [0; 256] };

    pub(crate) fn of(counts: &[u32; 256]) -> Self {
        // (One more that is rarer than all others: it gets the last code, of ones alone, which JPEG forbids.)
        let mut all = [1u32; 257];
        all.iter_mut().zip(counts).for_each(|(to, own)| *to = own.saturating_mul(2));
        let long = code_lengths(&all, LONGEST);
        let mut to = Self::NONE;
        to.lengths.iter_mut().zip(long).for_each(|(to, own)| *to = own);
        let mut code = 0u32;
        for bits in 1u8..=16 {
            code = code.wrapping_shl(1);
            for (to, _) in to.own.iter_mut().zip(to.lengths).filter(|own| own.1 == bits) {
                *to = (code, bits.into());
                code = code.wrapping_add(1);
            }
        }
        to
    }

    /// Writes how many codes there are of each length, and their numbers, the shortest first (B.2.4.2).
    pub(crate) fn say(&self, to: &mut Vec<u8>) -> Result<(), Error> {
        reserve(to, 272)?;
        for bits in 1u8..=16 {
            let all = self.lengths.iter().filter(|own| **own == bits);
            to.extend_from_slice(&[all.fold(0u8, |count, _| count.saturating_add(1))]);
        }
        for bits in 1u8..=16 {
            for (number, _) in (0u8..=255).zip(self.lengths).filter(|own| own.1 == bits) {
                to.extend_from_slice(&[number]);
            }
        }
        Ok(())
    }

    pub(crate) fn count(&self) -> usize {
        self.lengths.iter().filter(|own| **own > 0).fold(0usize, |count, _| count.saturating_add(1))
    }
}

/// Writes bits, the first one highest. After a byte of ones comes one of zeros, as it would be a marker else (F.1.2.3).
pub(crate) struct Writer<'a> {
    pub(crate) codes: &'a [Codes; TABLES],
    pub(crate) to: &'a mut Vec<u8>,
    own: u64,
    count: u32,
    /// There was no memory: nothing is written any more.
    pub(crate) is_lost: bool,
}

impl<'a> Writer<'a> {
    pub(crate) fn new(codes: &'a [Codes; TABLES], to: &'a mut Vec<u8>) -> Self {
        Self { codes, to, own: 0, count: 0, is_lost: false }
    }

    #[inline]
    fn put(&mut self, own: u32, count: u32) {
        self.own = self.own.wrapping_shl(count) | u64::from(own);
        self.count = self.count.wrapping_add(count);
        if self.count >= 32 {
            self.count = self.count.wrapping_sub(32);
            let [a, b, c, d, ..] = self.own.wrapping_shr(self.count).to_le_bytes();
            self.bytes([d, c, b, a]);
        }
    }

    #[inline]
    fn bytes(&mut self, own: [u8; 4]) {
        if self.to.capacity().saturating_sub(self.to.len()) < 8 && reserve(self.to, 8).is_err() {
            self.is_lost = true;
            return;
        }
        if own.contains(&0xFF) {
            for own in own {
                self.to.extend_from_slice(if own == 0xFF {
                    &[0xFF, 0]
                } else {
                    std::slice::from_ref(&own)
                });
            }
        } else {
            self.to.extend_from_slice(&own);
        }
    }

    /// Fills the last byte up with ones.
    pub(crate) fn end(mut self) -> Result<(), Error> {
        let more = 0u32.wrapping_sub(self.count) & 7;
        self.put(1u32.wrapping_shl(more).wrapping_sub(1), more);
        reserve(self.to, 8)?;
        while self.count >= 8 {
            self.count = self.count.wrapping_sub(8);
            let own = self.own.wrapping_shr(self.count).to_le_bytes()[0];
            self.to.extend_from_slice(if own == 0xFF {
                &[0xFF, 0]
            } else {
                std::slice::from_ref(&own)
            });
        }
        if self.is_lost { Err(Error::AllocationFailed) } else { Ok(()) }
    }
}

impl Out for Writer<'_> {
    #[inline]
    fn number(&mut self, table: usize, own: u8, more: u32, count: u32) {
        let code = self.codes.get(table).and_then(|all| all.own.get(usize::from(own)));
        let (code, long) = code.copied().unwrap_or((0, 0));
        self.put(code.wrapping_shl(count) | more, long.wrapping_add(count));
    }

    #[inline]
    fn bits(&mut self, own: u32, count: u32) {
        self.put(own, count);
    }
}
