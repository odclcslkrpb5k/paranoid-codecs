//! Codes read by a table for the short ones and by a search for the others.

use crate::bits::Bits;
use crate::codes::{CHANGES, Codes, LEVELS, SCALES, SIZES, ZERO};

/// Bits that are looked up at once: nearly all codes that are used have no more.
const QUICK: u8 = 7;
/// Codes of a kind, at the most: levels of -64 to 64.
const MOST: usize = 129;

#[derive(Clone, Debug)]
pub(crate) struct Book {
    codes: Codes,
    /// For the next bits what [`Codes`] has of their code, or 0 if it is longer.
    quick: [u16; 1 << QUICK],
    /// The first number of 32 bits that begins with each code.
    starts: [u32; MOST],
}

impl Book {
    fn new(codes: Codes) -> Self {
        let mut own = Self { codes, quick: [0; 1 << QUICK], starts: [u32::MAX; MOST] };
        let mut start = 0u32;
        for (code, to) in codes.iter().zip(&mut own.starts) {
            *to = start;
            let long = u32::from(code.wrapping_shr(8));
            if long <= u32::from(QUICK) {
                let from = start.wrapping_shr(32u32.wrapping_sub(QUICK.into()));
                let from = usize::try_from(from).unwrap_or(0);
                let count = 1usize.wrapping_shl(u32::from(QUICK).wrapping_sub(long));
                own.quick.iter_mut().skip(from).take(count).for_each(|to| *to = *code);
            }
            start = start.wrapping_add(1u32.wrapping_shl(32u32.wrapping_sub(long)));
        }
        own
    }

    /// Reads a code, and returns what it stands for.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Bits<'_>) -> i32 {
        let next = bits.next();
        let first = next.wrapping_shr(32u32.wrapping_sub(QUICK.into()));
        let first = usize::try_from(first).unwrap_or(0);
        let mut code = self.quick.get(first).copied().unwrap_or(0);
        if code == 0 {
            let after = self.starts.partition_point(|own| *own <= next);
            let last = self.codes.len().saturating_sub(1);
            code = self.codes.get(after.saturating_sub(1).min(last)).copied().unwrap_or(0);
        }
        let [long, what] = code.to_be_bytes();
        bits.skip(long.into());
        i32::from(what).wrapping_sub(ZERO)
    }
}

/// All books there are.
#[derive(Clone, Debug)]
pub(crate) struct Books {
    pub(crate) levels: [Book; LEVELS.len()],
    pub(crate) scales: [Book; SCALES.len()],
    pub(crate) sizes: [Book; SIZES.len()],
    pub(crate) changes: [Book; CHANGES.len()],
}

impl Books {
    pub(crate) fn new() -> Self {
        Self {
            levels: LEVELS.map(Book::new),
            scales: SCALES.map(Book::new),
            sizes: SIZES.map(Book::new),
            changes: CHANGES.map(Book::new),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codes of a kind leave nothing over, and each is read as what it stands for.
    #[test]
    fn every_code_is_read() {
        for codes in LEVELS.into_iter().chain(SCALES).chain(SIZES).chain(CHANGES) {
            let all: u32 = codes.iter().map(|own| 1u32 << (16 - (own >> 8))).sum();
            assert_eq!(all, 1 << 16);
            let book = Book::new(codes);
            let mut start = 0u32;
            for own in codes {
                let long = own >> 8;
                for bytes in [start, start.wrapping_add((1 << (32 - long)) - 1)] {
                    let bytes = bytes.to_be_bytes();
                    let mut bits = Bits::new(&bytes);
                    assert_eq!(book.read(&mut bits), i32::from(own & 255) - ZERO);
                    assert_eq!(bits.at, usize::from(long));
                }
                start = start.wrapping_add(1 << (32 - long));
            }
        }
    }
}
