//! Codes read by a table for the short ones and by a search for the others.

use crate::bits::Bits;
use crate::codes::Codes;

/// Bits that are looked up at once: nearly all codes that are used have no more.
const QUICK: u8 = 8;
/// Codes of a kind, at the most: pairs of 0 to 15.
const MOST: usize = 256;

/// Codes of one kind, ready to be read.
#[derive(Clone, Debug)]
pub struct Book {
    codes: Codes,
    /// For the next bits what [`Codes`] has of their code, or 0 if it is longer.
    quick: [u16; 1 << QUICK],
    /// The first number of 32 bits that begins with each code.
    starts: [u32; MOST],
}

impl Book {
    /// Of codes that leave nothing over, each of 1 to 16 bits.
    #[must_use]
    pub fn new(codes: Codes) -> Self {
        let mut own = Self { codes, quick: [0; 1 << QUICK], starts: [u32::MAX; MOST] };
        let mut start = 0u32;
        for (code, to) in codes.iter().zip(&mut own.starts) {
            *to = start;
            let long = code.wrapping_shr(8);
            if long <= u16::from(QUICK) {
                let from = usize::try_from(start.wrapping_shr(24)).unwrap_or(0);
                let count = 1usize.wrapping_shl(u32::from(QUICK).wrapping_sub(long.into()));
                own.quick.iter_mut().skip(from).take(count).for_each(|to| *to = *code);
            }
            start = start.wrapping_add(1u32.wrapping_shl(32u32.wrapping_sub(long.into())));
        }
        own
    }

    /// Reads a code, and returns what it stands for.
    #[inline]
    pub fn read(&self, bits: &mut Bits<'_>) -> u8 {
        let next = bits.next();
        let first = usize::try_from(next.wrapping_shr(24)).unwrap_or(0);
        let mut code = self.quick.get(first).copied().unwrap_or(0);
        if code == 0 {
            let after = self.starts.partition_point(|own| *own <= next);
            let last = self.codes.len().saturating_sub(1);
            code = self.codes.get(after.saturating_sub(1).min(last)).copied().unwrap_or(0);
        }
        let [long, what] = code.to_be_bytes();
        bits.at = bits.at.saturating_add(long.into());
        what
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::{P13, P16, P24, QA};

    /// Codes of a kind leave nothing over, and each is read as what it stands for.
    #[test]
    fn every_code_is_read() {
        for codes in [P13, P16, P24, QA].into_iter().chain(crate::third::PAIRS.map(|own| own.0)) {
            let all: u32 = codes.iter().map(|own| 1u32 << (19 - (own >> 8))).sum();
            assert!(codes.is_empty() || all == 1 << 19);
            let book = Book::new(codes);
            let mut start = 0u32;
            for own in codes {
                let long = own >> 8;
                for bytes in [start, start + ((1 << (32 - long)) - 1)] {
                    let bytes = bytes.to_be_bytes();
                    let mut bits = Bits::new(&bytes);
                    assert_eq!(u16::from(book.read(&mut bits)), own & 255);
                    assert_eq!(bits.at, usize::from(long));
                }
                start = start.wrapping_add(1 << (32 - long));
            }
        }
    }
}
