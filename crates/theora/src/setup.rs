//! What a film says of itself before its first frame (6): its size, how coarse numbers are, and codes.

use crate::bits::Bits;
use crate::{Error, Limits, many, size};

/// What the first packet says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Head {
    /// The picture that is to be shown.
    pub width: u32,
    pub height: u32,
    /// Frames in units of 16 by 16 samples: they may be larger.
    pub squares: (u32, u32),
    /// How many columns of a frame are to the left of the picture, and how many rows are below it.
    pub offset: (u32, u32),
    /// Frames in so many seconds: the first number divided by the second.
    pub rate: (u32, u32),
    /// How wide a sample is to its height; nothing is known of that if one of them is 0.
    pub ratio: (u32, u32),
    /// 1 for the colours of ITU-R BT.470 M, 2 for those of BT.470 BG; else they are not told.
    pub colours: u8,
    /// Whether colours have half the columns, and half the rows.
    pub halves: (bool, bool),
    /// Bits a second, if the encoder said so.
    pub bits: u32,
    /// How good it is of 63, as the encoder sees it.
    pub quality: u8,
}

/// How many kinds of numbers have a table of their own for each coarseness: three planes, of blocks that are made of another frame or not.
const KINDS: usize = 6;
/// Degrees of coarseness.
const DEGREES: usize = 64;
/// How many books there are: 16 for each of five groups of places.
const BOOKS: usize = 80;
/// The most codes that a book may have.
const CODES: usize = 32;
/// The most base tables there can be.
const TABLES: u32 = 384;
/// As many bits of a code are looked up at once.
const QUICK: u32 = 8;

/// Where the numbers of a block belong, in the order in which they are stored (figure 2.8): in columns, as the first half of the transform takes
/// eight rows at once.
#[rustfmt::skip]
pub(crate) const PLACES: [u8; 64] = [
    0, 8, 1, 2, 9, 16, 24, 17, 10, 3, 4, 11, 18, 25, 32, 40,
    33, 26, 19, 12, 5, 6, 13, 20, 27, 34, 41, 48, 56, 49, 42, 35,
    28, 21, 14, 7, 15, 22, 29, 36, 43, 50, 57, 58, 51, 44, 37, 30,
    23, 31, 38, 45, 52, 59, 60, 53, 46, 39, 47, 54, 61, 62, 55, 63,
];

/// The codes of a book.
#[derive(Clone, Debug)]
pub(crate) struct Book {
    /// For the next bits: what they stand for, and how many of them. None, if more are needed.
    quick: [(u8, u8); 1 << QUICK],
    /// All codes, as numbers of 32 bits: the first that is above the next bits is the one after theirs.
    all: [(u32, u8, u8); CODES],
}

impl Book {
    /// Reads a tree: a flag for each knot, and what it stands for at each end.
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut own = Self { quick: [(0, 0); 1 << QUICK], all: [(u32::MAX, 0, 0); CODES] };
        let mut slots = own.all.iter_mut();
        let (mut code, mut long) = (0u32, 0u32);
        loop {
            while !bits.flag() {
                long = long.wrapping_add(1);
                if long > 32 || bits.is_over() {
                    return Err(CODE);
                }
            }
            let what = bits.byte(5);
            let slot = slots.next().ok_or(CODE)?;
            *slot = (code, what, u8::try_from(long).unwrap_or(0));
            if long <= QUICK {
                let from = size(code.wrapping_shr(32u32.wrapping_sub(QUICK)));
                let count = 1usize.wrapping_shl(QUICK.wrapping_sub(long));
                for to in own.quick.iter_mut().skip(from).take(count) {
                    *to = (what, slot.2);
                }
            }
            // To the next end: from the last branch where the way was to the 0.
            let step = if long == 0 { 0 } else { 1u32.wrapping_shl(32u32.wrapping_sub(long)) };
            let (next, is_done) = code.overflowing_add(step);
            if is_done || long == 0 {
                return if bits.is_over() { Err(CODE) } else { Ok(own) };
            }
            code = next;
            long = 32u32.wrapping_sub(code.trailing_zeros());
        }
    }

    /// What the next bits stand for: one of 32.
    #[inline]
    pub(crate) fn token(&self, bits: &mut Bits<'_>) -> u8 {
        let next = bits.next();
        let quick = self.quick.get(size(next.wrapping_shr(32u32.wrapping_sub(QUICK))));
        let (what, long) = quick.copied().filter(|own| own.1 > 0).unwrap_or_else(|| {
            let mut own = (0, 0);
            for (code, what, long) in &self.all {
                if *code > next || (*long == 0 && *code > 0) {
                    break;
                }
                own = (*what, *long);
            }
            own
        });
        bits.skip(long.into());
        what
    }
}

/// A book that cannot be.
const CODE: Error = Error::Corrupt("a book of codes");

/// All that frames are read with.
#[derive(Debug)]
pub(crate) struct Setup {
    pub(crate) head: Head,
    /// How strongly edges are smoothed, by coarseness.
    pub(crate) smooth: [i16; DEGREES],
    /// What numbers are multiplied by, for each kind and coarseness, by their place.
    tables: Vec<[i16; 64]>,
    books: Vec<Book>,
}

/// The first bytes of the packets of a head, but for the very first, which says which it is.
const NAME: &[u8] = b"theora";

impl Head {
    pub(crate) fn read(data: &[u8], limits: Limits) -> Result<Self, Error> {
        let rest = data.strip_prefix(&[0x80]).and_then(|own| own.strip_prefix(NAME));
        let bits = &mut Bits::new(rest.ok_or(Error::Corrupt("the first packet"))?);
        if (bits.read(8), bits.read(8)) != (3, 2) {
            return Err(Error::Unsupported("another version than 3.2"));
        }
        bits.skip(8);
        let squares = (bits.read(16), bits.read(16));
        let (width, height) = (bits.read(24), bits.read(24));
        let offset = (bits.read(8), bits.read(8));
        let rate = (bits.read(32), bits.read(32));
        let ratio = (bits.read(24), bits.read(24));
        let colours = bits.byte(8);
        let (rate_of_bits, quality) = (bits.read(24), bits.byte(6));
        // (How times are told is for who reads the film.)
        bits.skip(5);
        let halves = match bits.read(2) {
            0 => (true, true),
            2 => (true, false),
            3 => (false, false),
            _ => return Err(Error::Unsupported("a kind of colours that is not known")),
        };
        if bits.read(3) != 0 {
            return Err(Error::Unsupported("bits that are not used"));
        }
        if bits.is_over() {
            return Err(Error::Truncated);
        }
        let (wide, high) = (squares.0.wrapping_mul(16), squares.1.wrapping_mul(16));
        let is_in = |own: u32, from: u32, all: u32| own > 0 && own.saturating_add(from) <= all;
        if !is_in(width, offset.0, wide) || !is_in(height, offset.1, high) {
            return Err(Error::Corrupt("the size of the picture"));
        }
        let pixels = u64::from(wide).wrapping_mul(high.into());
        if width.max(height) > limits.max_side || pixels > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(Self {
            width,
            height,
            squares,
            offset,
            rate,
            ratio,
            colours,
            halves,
            bits: rate_of_bits,
            quality,
        })
    }

    /// How many samples a frame has that say how light it is.
    pub(crate) fn pixels(&self) -> u64 {
        u64::from(self.squares.0).wrapping_mul(self.squares.1.into()).wrapping_mul(256)
    }
}

/// How coarse numbers are, as it is stored.
struct Scales {
    /// By how much the tables are multiplied, for the first number of a block and for the others.
    first: [u32; DEGREES],
    others: [u32; DEGREES],
    tables: Vec<[u8; 64]>,
}

/// For a kind of numbers: up to which coarseness each of its ranges goes, and the tables at its ends.
#[derive(Clone, Copy)]
struct Ranges {
    all: [(u32, u32, usize, usize); 63],
    count: usize,
}

/// How many bits a number has.
fn long(own: u32) -> u32 {
    32u32.wrapping_sub(own.leading_zeros())
}

impl Scales {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut some = || {
            let count = bits.read(4).wrapping_add(1);
            let mut own = [0; DEGREES];
            own.fill_with(|| bits.read(count));
            own
        };
        let (others, first) = (some(), some());
        let count = bits.read(9).wrapping_add(1);
        if count > TABLES || bits.is_over() {
            return Err(Error::Corrupt("how many tables there are"));
        }
        let mut tables = many(size(count), [0u8; 64])?;
        for table in &mut tables {
            table.fill_with(|| bits.byte(8));
        }
        Ok(Self { first, others, tables })
    }

    /// The ranges of a kind (6.4.2, 7(a)iv).
    fn ranges(&self, bits: &mut Bits<'_>) -> Result<Ranges, Error> {
        let which = long(u32::try_from(self.tables.len()).unwrap_or(0).wrapping_sub(1));
        let mut own = Ranges { all: [(0, 0, 0, 0); 63], count: 0 };
        let mut one = size(bits.read(which));
        let mut from = 0u32;
        for to in &mut own.all {
            let end = from.wrapping_add(bits.read(long(62u32.wrapping_sub(from)))).wrapping_add(1);
            let other = size(bits.read(which));
            *to = (from, end, one, other);
            own.count = own.count.wrapping_add(1);
            (from, one) = (end, other);
            if end >= 63 {
                break;
            }
        }
        let mut used = own.all.iter().take(own.count);
        let is_there = used.all(|own| own.2.max(own.3) < self.tables.len());
        if from == 63 && is_there { Ok(own) } else { Err(Error::Corrupt("the ranges of tables")) }
    }

    /// What numbers are multiplied by (6.4.3), in columns as [`PLACES`] has them.
    fn table(&self, ranges: &Ranges, degree: usize, is_made_of_others: bool) -> [i16; 64] {
        let at = u32::try_from(degree).unwrap_or(0);
        let mut to = [0; 64];
        let known = ranges.all.iter().take(ranges.count).find(|own| at <= own.1);
        let Some((from, end, one, other)) = known.copied() else { return to };
        let (Some(one), Some(other)) = (self.tables.get(one), self.tables.get(other)) else {
            return to;
        };
        let span = end.wrapping_sub(from).max(1);
        let double = span.wrapping_mul(2);
        for ((one, other), place) in one.iter().zip(other).zip(0usize..) {
            let sum = end.wrapping_sub(at).wrapping_mul(2).wrapping_mul(u32::from(*one));
            let more = at.wrapping_sub(from).wrapping_mul(2).wrapping_mul(u32::from(*other));
            let sum = sum.wrapping_add(more).wrapping_add(span);
            let base = sum.checked_div(double).unwrap_or(0);
            let by = if place == 0 { &self.first } else { &self.others };
            let least: u32 = match (place, is_made_of_others) {
                (0, false) | (1.., true) => 16,
                (0, true) => 32,
                (1.., false) => 8,
            };
            let own = base.wrapping_mul(by.get(degree).copied().unwrap_or(0)) / 100;
            let own = own.wrapping_mul(4).min(COARSEST).max(least);
            let column = place.wrapping_rem(8).wrapping_mul(8).wrapping_add(place / 8);
            if let Some(to) = to.get_mut(column) {
                *to = i16::try_from(own).unwrap_or(i16::MAX);
            }
        }
        to
    }
}

/// The most that a number is multiplied by.
const COARSEST: u32 = 4096;

impl Setup {
    /// From the first packet of a film, and its third.
    pub(crate) fn read(first: &[u8], third: &[u8], limits: Limits) -> Result<Self, Error> {
        let head = Head::read(first, limits)?;
        let rest = third.strip_prefix(&[0x82]).and_then(|own| own.strip_prefix(NAME));
        let bits = &mut Bits::new(rest.ok_or(Error::Corrupt("the third packet"))?);
        let count = bits.read(3);
        let mut smooth = [0; DEGREES];
        smooth.fill_with(|| i16::from(bits.byte(count)));
        let scales = Scales::read(bits)?;
        let mut kinds = [Ranges { all: [(0, 0, 0, 0); 63], count: 0 }; KINDS];
        for kind in 0..KINDS {
            // (One is as that before it, or as that of the same plane in blocks that are made of nothing.)
            let own = if kind == 0 || bits.flag() {
                scales.ranges(bits)?
            } else {
                let back = if kind >= 3 && bits.flag() { 3 } else { 1 };
                kinds.get(kind.wrapping_sub(back)).copied().ok_or(Error::Truncated)?
            };
            if let Some(to) = kinds.get_mut(kind) {
                *to = own;
            }
        }
        let mut tables = Vec::new();
        tables.try_reserve_exact(KINDS.wrapping_mul(DEGREES)).map_err(|_e| Error::OutOfMemory)?;
        for (ranges, kind) in kinds.iter().zip(0usize..) {
            tables.extend((0..DEGREES).map(|degree| scales.table(ranges, degree, kind >= 3)));
        }
        let mut books = Vec::new();
        books.try_reserve_exact(BOOKS).map_err(|_e| Error::OutOfMemory)?;
        for _ in 0..BOOKS {
            books.push(Book::read(bits)?);
        }
        Ok(Self { head, smooth, tables, books })
    }

    /// What numbers of a plane are multiplied by.
    #[inline]
    pub(crate) fn table(&self, plane: usize, is_made_of_others: bool, degree: u8) -> &[i16; 64] {
        let kind = if is_made_of_others { plane.wrapping_add(3) } else { plane };
        let at = kind.wrapping_mul(DEGREES).wrapping_add(degree.into());
        self.tables.get(at).unwrap_or(&[0; 64])
    }

    /// One of the 16 books of a group.
    pub(crate) fn book(&self, group: usize, which: u8) -> Result<&Book, Error> {
        let at = group.wrapping_mul(16).wrapping_add(which.into());
        self.books.get(at).ok_or(CODE)
    }
}

/// The three packets of a head that are stored as one: as Matroska has them, with how long the first two are before them; or with
/// the length of each before it, as some programs hand them on.
pub(crate) fn packets(own: &[u8]) -> Option<[&[u8]; 3]> {
    if let Some(rest) = own.strip_prefix(&[2]) {
        let mut rest = rest;
        let mut longs = [0usize; 2];
        for long in &mut longs {
            loop {
                let (own, after) = rest.split_first()?;
                rest = after;
                *long = long.checked_add(usize::from(*own))?;
                if *own < u8::MAX {
                    break;
                }
            }
        }
        let (one, rest) = rest.split_at_checked(longs[0])?;
        let (two, three) = rest.split_at_checked(longs[1])?;
        return Some([one, two, three]);
    }
    let mut rest = own;
    let mut all: [&[u8]; 3] = [&[]; 3];
    for to in &mut all {
        let (long, after) = rest.split_first_chunk::<2>()?;
        let (own, after) = after.split_at_checked(u16::from_be_bytes(*long).into())?;
        (*to, rest) = (own, after);
    }
    Some(all)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A film of so many squares, all of which is shown.
    #[expect(clippy::arithmetic_side_effects, reason = "a test: small numbers")]
    pub(crate) fn head(squares: (u32, u32), halves: (bool, bool)) -> Head {
        Head {
            width: squares.0 * 16,
            height: squares.1 * 16,
            squares,
            offset: (0, 0),
            rate: (25, 1),
            ratio: (1, 1),
            colours: 0,
            halves,
            bits: 0,
            quality: 0,
        }
    }

    /// A book of three codes, one of them long; and trees that cannot be.
    #[test]
    #[expect(clippy::unusual_byte_groupings, reason = "grouped by the codes in them")]
    fn books_are_trees() {
        // 0: 1 00101 (5), 1: 0 (10: 1 00011 (3), 11: 1 11111 (31)).
        let data = [0b0_1_00101_0, 0b1_00011_1_1, 0b1111_0000];
        let book = Book::read(&mut Bits::new(&data)).unwrap();
        let bits = &mut Bits::new(&[0b11_0_10_0_0_0]);
        assert_eq!([(); 4].map(|()| book.token(bits)), [31, 5, 3, 5]);
        // One code of no bits.
        let book = Book::read(&mut Bits::new(&[0b1_00111_00])).unwrap();
        let bits = &mut Bits::new(&[0xFF; 4]);
        assert_eq!((book.token(bits), bits.read(1)), (7, 1));
        // Codes of up to 31 bits: each has one 1 more before its 0.
        let mut flags: Vec<bool> = Vec::new();
        for at in 0..31u8 {
            flags.extend([false, true]);
            flags.extend((0..5).rev().map(|bit| at >> bit & 1 == 1));
        }
        flags.extend([true; 6]);
        let pack = |flags: &[bool]| -> Vec<u8> {
            let byte = |own: &[bool]| own.iter().fold(0, |sum, own| sum << 1 | u8::from(*own));
            let mut flags = flags.to_vec();
            flags.resize(flags.len().next_multiple_of(8), false);
            flags.chunks(8).map(byte).collect()
        };
        let book = Book::read(&mut Bits::new(&pack(&flags))).unwrap();
        for ones in 0..32u32 {
            let next = !(u32::MAX.checked_shr(ones).unwrap_or(0));
            assert_eq!(u32::from(book.token(&mut Bits::new(&next.to_be_bytes()))), ones);
        }
        // More than 32 codes, longer ones, and none.
        for data in [vec![0x20; 60], vec![0; 9], Vec::new()] {
            assert!(Book::read(&mut Bits::new(&data)).is_err());
        }
    }

    /// Between two tables at each coarseness, and no more and no less than there may be.
    #[test]
    fn tables_are_between_others() {
        let tables = vec![[100; 64], [200; 64], [255; 64]];
        let (first, mut others) = ([100; 64], [50; 64]);
        others[63] = 0xFFFF;
        let scales = Scales { first, others, tables };
        // Tables 0 and 1 at the ends of 62 steps, then 2: of the last step nothing is told, as it can only be one.
        let bits = &mut Bits::new(&[0b0011_1101, 0b0110_1111]);
        let ranges = scales.ranges(bits).unwrap();
        assert_eq!(ranges.all[..ranges.count], [(0, 62, 0, 1), (62, 63, 1, 2)]);
        assert!(bits.flag());
        let ends = |degree, is_inter| {
            let own = scales.table(&ranges, degree, is_inter);
            (own[0], own[1], own[63])
        };
        assert_eq!(ends(0, false), (400, 200, 200));
        assert_eq!(ends(31, false), (600, 300, 300));
        assert_eq!(ends(62, true), (800, 400, 400));
        assert_eq!(ends(63, true), (1020, 4096, 4096));
        // The least of each kind.
        let least = Scales { first: [0; 64], others: [0; 64], tables: vec![[1; 64]; 3] };
        let own = [false, true].map(|own| least.table(&ranges, 5, own));
        assert_eq!(own.map(|own| (own[0], own[1])), [(16, 8), (32, 16)]);
        // More steps than there are, and a table that is not there.
        assert!(scales.ranges(&mut Bits::new(&[0b0011_1111, 0b0110_1111])).is_err());
        assert!(scales.ranges(&mut Bits::new(&[0b1111_1101, 0b0110_1111])).is_err());
    }

    #[test]
    fn heads_are_one_or_three() {
        let long = |own: &[u8]| [&[0, 3][..], own].concat();
        let apart = [long(b"abc"), long(b"def"), long(b"ghi")].concat();
        let whole = [&[2, 3, 3][..], b"abcdefghi"].concat();
        assert_eq!(packets(&whole), Some([&b"abc"[..], b"def", b"ghi"]));
        assert_eq!(packets(&apart), packets(&whole));
        assert_eq!(packets(&whole[..7]), None);
        assert_eq!(packets(&apart[..12]), None);
    }
}
