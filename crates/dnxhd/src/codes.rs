//! Bits, and the codes of a block's numbers (§10.3.3 to 10.3.6, annex A).

use crate::tables::{BOOKS, Book, Codes, HAS_MORE, HAS_RUN};

/// How many bits are looked up first: most codes are no longer, and all others begin with as many ones as [`LATER`] leaves out.
const SHORT: u32 = 10;
/// How many of 16 bits say which of the longer codes it is: what comes before these is 1 in all of them (a test looks).
const LATER: u32 = 11;
/// How many bits codes for noughts, and for first numbers, have at the most.
const RUN: u32 = 10;
/// And for sizes of first numbers, of which none is longer than twice that.
const FIRST: u32 = 7;
/// How many bits of an entry say how long its code is; above them is what it stands for.
const LONG: u32 = 5;

/// What the next bits begin with: what that stands for and how long it is. Of sizes the longer ones come after the others.
#[derive(Debug)]
pub(crate) struct Table {
    sizes: [u16; (1 << SHORT) + (1 << LATER)],
    runs: [u16; 1 << RUN],
    firsts: [u16; 1 << FIRST],
}

/// One for each of [`BOOKS`].
pub(crate) static TABLES: [Table; 6] = [
    table(&BOOKS[0]),
    table(&BOOKS[1]),
    table(&BOOKS[2]),
    table(&BOOKS[3]),
    table(&BOOKS[4]),
    table(&BOOKS[5]),
];

const fn table(book: &Book) -> Table {
    Table {
        sizes: lay(&book.sizes, [0; (1 << SHORT) + (1 << LATER)], SHORT),
        runs: lay(&book.runs, [0; 1 << RUN], RUN),
        firsts: lay(&book.firsts, [0; 1 << FIRST], FIRST),
    }
}

/// Lays codes out: each wherever the next bits begin with it. Those that are longer than `short` go after the others, by [`LATER`] of 16 bits.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "done by the compiler, which refuses what is out of bounds or too large; all numbers are of few bits"
)]
const fn lay<const N: usize, const M: usize>(
    codes: &Codes<N>,
    mut all: [u16; M],
    short: u32,
) -> [u16; M] {
    // (All codes one after the other, as numbers of 16 bits: where the next begins.)
    let mut next = 0usize;
    let (mut own, mut long) = (0, 1u32);
    while long <= 16 {
        let mut left = codes.counts[long as usize - 1];
        while left > 0 {
            let entry = codes.own[own] << LONG | long as u16;
            let (from, count) = if long <= short {
                (next >> (16 - short), 1usize << (short - long))
            } else {
                ((1 << short) + (next & ((1 << LATER) - 1)), 1 << (16 - long))
            };
            let mut at = from;
            while at < from + count {
                all[at] = entry;
                at += 1;
            }
            next += 1 << (16 - long);
            own += 1;
            left -= 1;
        }
        long += 1;
    }
    all
}

/// Data that says what cannot be.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Broken;

/// The first bits of 64, as a number: fewer than 32.
#[inline]
pub(crate) fn top(own: u64, bits: u32) -> u32 {
    u32::try_from(own.wrapping_shr(32)).unwrap_or(0).wrapping_shr(32u32.wrapping_sub(bits))
}

/// [`top`], for a place in a table.
#[inline]
fn place(own: u64, bits: u32) -> usize {
    usize::try_from(top(own, bits)).unwrap_or(0)
}

/// What an entry stands for, and how long its code is.
#[inline]
fn told(entry: u16) -> (u16, u32) {
    (entry >> LONG, u32::from(entry & ((1 << LONG) - 1)))
}

/// Reads bits, the highest of a byte first. After the end come noughts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Self { data, at: 0 }
    }

    /// The next 57 at least, from the highest on.
    #[inline]
    fn ahead(&self) -> u64 {
        let rest = self.data.get(self.at.wrapping_shr(3)..).unwrap_or_default();
        let own = match rest.first_chunk::<8>() {
            Some(own) => u64::from_be_bytes(*own),
            None => last(rest),
        };
        own.wrapping_shl(u32::try_from(self.at & 7).unwrap_or(0))
    }

    #[inline]
    fn skip(&mut self, bits: u32) {
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(0));
    }

    /// So many bits as a number: from 1 to 31.
    #[inline]
    pub(crate) fn read(&mut self, bits: u32) -> u32 {
        let own = top(self.ahead(), bits);
        self.skip(bits);
        own
    }

    /// How many bits of this kind come before one of the other, which is read too; 32 at the most.
    pub(crate) fn count(&mut self, ones: bool) -> u32 {
        let own = self.ahead();
        let count = if ones { own.leading_ones() } else { own.leading_zeros() }.min(32);
        self.skip(count.saturating_add(1));
        count
    }

    /// Whether more was read than there is.
    #[inline]
    pub(crate) fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }

    /// How much the first number of a block differs from the one before (§10.3.5).
    #[inline]
    pub(crate) fn first(&mut self, table: &Table) -> i32 {
        let all = self.ahead();
        let entry = table.firsts.get(place(all, FIRST)).copied().unwrap_or(0);
        let (bits, long) = told(entry);
        let bits = u32::from(bits);
        self.skip(long.wrapping_add(bits));
        if bits == 0 {
            return 0;
        }
        let own = top(all.wrapping_shl(long), bits).cast_signed();
        // (The half of them that begins with 0 is below nothing.)
        let is_less = all.wrapping_shl(long).leading_zeros() > 0;
        let less = if is_less { 1i32.wrapping_shl(bits).wrapping_sub(1) } else { 0 };
        own.wrapping_sub(less)
    }

    /// The next number of a block: how many noughts come before it, its size, and whether it is below nothing; `None` at the end of the block.
    /// `more` is how many bits say by how many times 64 a size is larger (§10.3.6, annex A).
    #[inline]
    pub(crate) fn number(&mut self, table: &Table, more: u32) -> Option<(usize, i32, bool)> {
        let all = self.ahead();
        let mut entry = table.sizes.get(place(all, SHORT)).copied().unwrap_or(0);
        if entry == 0 {
            let later = (place(all, 16) & ((1 << LATER) - 1)).wrapping_add(1 << SHORT);
            entry = table.sizes.get(later).copied().unwrap_or(0);
        }
        let (own, mut long) = told(entry);
        if own == 0 {
            self.skip(long);
            return None;
        }
        let is_less = all.wrapping_shl(long).leading_ones() > 0;
        long = long.wrapping_add(1);
        let mut size = i32::from(own & (HAS_RUN - 1));
        if own & HAS_MORE > 0 {
            let times = top(all.wrapping_shl(long), more).cast_signed();
            size = size.wrapping_add(times.wrapping_mul(64));
            long = long.wrapping_add(more);
        }
        let mut run = 0;
        if own & HAS_RUN > 0 {
            let entry = table.runs.get(place(all.wrapping_shl(long), RUN)).copied().unwrap_or(0);
            let (noughts, bits) = told(entry);
            run = usize::from(noughts);
            long = long.wrapping_add(bits);
        }
        self.skip(long);
        Some((run, size, is_less))
    }
}

/// The last bytes, fewer than 8, and then noughts.
#[cold]
fn last(rest: &[u8]) -> u64 {
    let mut eight = [0; 8];
    for (to, from) in eight.iter_mut().zip(rest) {
        *to = *from;
    }
    u64::from_be_bytes(eight)
}

#[cfg(test)]
mod tests {
    use super::{BOOKS, Bits, TABLES};
    use crate::tables::{HAS_MORE, HAS_RUN};

    /// Each code of each table, written out as the standard's rule has it, is read as what it stands for, and as long as it is.
    #[test]
    fn every_code_is_read_as_what_it_stands_for() {
        for (book, table) in BOOKS.iter().zip(&TABLES) {
            let (mut next, mut own) = (0u32, 0);
            for (long, count) in (1u32..).zip(book.sizes.counts) {
                for _ in 0..count {
                    let code = u64::from(next) << 48;
                    next += 1 << (16 - long);
                    let what = book.sizes.own[own];
                    own += 1;
                    // After it a sign, 1; then 5 times 64 more, if it says so; then the code of one nought, which is 0 in all tables.
                    let mut wanted = (0, i32::from(what & 127), true);
                    let mut all = code | 1 << (63 - long);
                    let mut used = long + 1;
                    if what & HAS_MORE > 0 {
                        all |= 5 << (64 - used - 6);
                        used += 6;
                        wanted.1 += 5 * 64;
                    }
                    if what & HAS_RUN > 0 {
                        used += 1;
                        wanted.0 = 1;
                    }
                    let bytes = all.to_be_bytes();
                    let mut bits = Bits::new(&bytes);
                    let found = bits.number(table, 6);
                    let at = u32::try_from(bits.at).unwrap();
                    if what == 0 {
                        assert_eq!((found, at), (None, long));
                    } else {
                        assert_eq!((found, at), (Some(wanted), used), "{next:x}");
                    }
                }
            }
            assert_eq!((next, own), (1 << 16, 257));
        }
    }

    /// So data that is cut off is always found out: a block has 64 numbers.
    #[test]
    fn noughts_never_end_a_block() {
        for table in &TABLES {
            let mut bits = Bits::new(&[]);
            assert!((0..64).all(|_| bits.number(table, 4).is_some()));
        }
    }

    #[test]
    fn first_numbers_go_both_ways() {
        // (Of the first table: 1011 is 2 bits, 1010 none, and 1111111 thirteen.)
        for (bytes, wanted, used) in [
            ([0b1011_0000, 0, 0], -3, 6),
            ([0b1011_0100, 0, 0], -2, 6),
            ([0b1011_1000, 0, 0], 2, 6),
            ([0b1011_1100, 0, 0], 3, 6),
            ([0b1010_1111, 0, 0], 0, 4),
            ([0b1111_1110, 0, 0], -8191, 20),
            ([0b1111_1111, 0xFF, 0xF0], 8191, 20),
        ] {
            let mut bits = Bits::new(&bytes);
            assert_eq!((bits.first(&TABLES[0]), bits.at), (wanted, used), "{bytes:?}");
        }
    }
}
