//! Bits of DTS Express, the first of a byte being its lowest, and codes of them.

use crate::express_numbers as numbers;
use crate::express_numbers::Code;

/// Bits that are looked up at once: nearly all codes that are used have no more.
const QUICK: u32 = 7;
/// As many numbers are of so many bits.
const QUICKS: usize = 1 << QUICK;
/// Bits that the longest code has less than: codes are compared as numbers of so many.
const LONGEST: u32 = 16;

/// The bits of a chunk. Past its end they are 0, and that is told.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Low<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Low<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next 24 bits at least, which are not taken.
    #[inline]
    fn next(&self) -> u32 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let four = rest.first_chunk::<4>().copied().unwrap_or_else(|| {
            let mut own = rest.iter().copied();
            std::array::from_fn(|_| own.next().unwrap_or(0))
        });
        u32::from_le_bytes(four).wrapping_shr(u32::try_from(self.at & 7).unwrap_or(0))
    }

    /// The number that the next bits are: up to 24 of them.
    #[inline]
    pub(crate) fn read(&mut self, bits: u32) -> u32 {
        let own = self.next() & 1u32.wrapping_shl(bits).wrapping_sub(1);
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(0));
        own
    }

    #[inline]
    pub(crate) fn flag(&mut self) -> bool {
        self.read(1) == 1
    }

    /// The number that the next eight bits or less are.
    #[inline]
    pub(crate) fn byte(&mut self, bits: u32) -> u8 {
        self.read(bits.min(8)).to_le_bytes()[0]
    }

    /// Bits that were not read yet.
    #[inline]
    pub(crate) fn left(&self) -> usize {
        self.data.len().saturating_mul(8).saturating_sub(self.at)
    }

    /// Whether so many are left. If not, all of them are passed: the chunk ends here.
    #[inline]
    pub(crate) fn has(&mut self, bits: usize) -> bool {
        let is_there = self.left() >= bits;
        if !is_there {
            self.at = self.at.max(self.data.len().saturating_mul(8));
        }
        is_there
    }

    /// Whether more was read than there is.
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }
}

/// The code that some bits begin with, by going over all of a book: they are in the order of their bits.
fn found(codes: &[Code], bits: u32) -> Code {
    let own = bits.reverse_bits().wrapping_shr(32u32.wrapping_sub(LONGEST));
    let mut start = 0u32;
    for code in codes {
        start = start.wrapping_add(1u32.wrapping_shl(LONGEST.wrapping_sub(code.1.into())));
        if own < start {
            return *code;
        }
    }
    (0, 0)
}

#[derive(Clone, Debug)]
pub(crate) struct Book {
    codes: &'static [Code],
    /// For the next bits the code that they begin with, or one of no bits if it is longer.
    quick: [Code; QUICKS],
}

impl Book {
    fn new(codes: &'static [Code]) -> Self {
        let mut quick = [(0, 0); QUICKS];
        for (bits, to) in (0u32..).zip(&mut quick) {
            *to =
                Some(found(codes, bits)).filter(|own| u32::from(own.1) <= QUICK).unwrap_or((0, 0));
        }
        Self { codes, quick }
    }

    /// Reads a code, and returns what the book has for it.
    #[inline]
    pub(crate) fn plain(&self, bits: &mut Low<'_>) -> u8 {
        let next = bits.next();
        let first = usize::try_from(next).unwrap_or(0) & (QUICKS - 1);
        let mut code = self.quick.get(first).copied().unwrap_or((0, 0));
        if code.1 == 0 {
            code = found(self.codes, next);
        }
        bits.at = bits.at.saturating_add(code.1.into());
        code.0
    }

    /// Reads a code, or the number that follows one which says that it is rare: at most 255.
    #[inline]
    pub(crate) fn read(&self, bits: &mut Low<'_>) -> u8 {
        if let Some(own) = self.plain(bits).checked_sub(1) {
            return own;
        }
        let long = bits.read(3).wrapping_add(1);
        bits.byte(long)
    }
}

/// All books there are.
#[derive(Clone, Debug)]
pub(crate) struct Books {
    pub(crate) far: [Book; 5],
    pub(crate) loud: Book,
    pub(crate) less: Book,
    pub(crate) turned: Book,
    pub(crate) first: Book,
    pub(crate) apart: Book,
    pub(crate) next: Book,
    pub(crate) mean: Book,
    pub(crate) sides: Book,
    pub(crate) quickly: Book,
    pub(crate) slowly: Book,
    pub(crate) eight: Book,
}

impl Books {
    pub(crate) fn new() -> Self {
        let far: [&'static [Code]; 5] =
            [&numbers::FAR_0, &numbers::FAR_1, &numbers::FAR_2, &numbers::FAR_3, &numbers::FAR_4];
        Self {
            far: far.map(Book::new),
            loud: Book::new(&numbers::LOUD),
            less: Book::new(&numbers::LESS),
            turned: Book::new(&numbers::TURNED),
            first: Book::new(&numbers::FIRST),
            apart: Book::new(&numbers::APART),
            next: Book::new(&numbers::NEXT),
            mean: Book::new(&numbers::MEAN),
            sides: Book::new(&numbers::SIDES),
            quickly: Book::new(&numbers::QUICKLY),
            slowly: Book::new(&numbers::SLOWLY),
            eight: Book::new(&numbers::EIGHT),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Codes of a book leave nothing over, and each is read as what it stands for.
    #[test]
    fn every_code_of_express_is_read() {
        let books = Books::new();
        let more = [
            &books.loud,
            &books.less,
            &books.turned,
            &books.first,
            &books.apart,
            &books.next,
            &books.mean,
            &books.sides,
            &books.quickly,
            &books.slowly,
            &books.eight,
        ];
        for book in books.far.iter().chain(more) {
            let mut start = 0u32;
            for (what, long) in book.codes.iter().copied() {
                let size = 1u32 << (LONGEST - u32::from(long));
                for own in [start, start + size - 1] {
                    let bytes = (own << 16).reverse_bits().to_le_bytes();
                    let mut bits = Low::new(&bytes);
                    assert_eq!(book.plain(&mut bits), what);
                    assert_eq!(bits.at, usize::from(long));
                }
                start += size;
            }
            assert_eq!(start, 1 << LONGEST);
        }
    }

    #[test]
    fn bits_end_where_the_chunk_does() {
        let mut bits = Low::new(&[0b1010_0110, 0xFF]);
        assert_eq!((bits.read(3), bits.read(5), bits.left()), (0b110, 0b10100, 8));
        assert!(bits.has(8) && !bits.has(9) && bits.left() == 0 && !bits.is_over());
        assert_eq!((bits.read(4), bits.is_over()), (0, true));
    }
}
