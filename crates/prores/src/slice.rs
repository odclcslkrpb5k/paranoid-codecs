//! Slices of a picture: up to eight macroblocks in a row (§7).

use crate::header::Header;
use paranoid_dct::fine;

/// Numbers of the largest slice's brightness: eight macroblocks of four blocks.
const NUMBERS: usize = MOST_BLOCKS * 64;
/// How many blocks that is.
const MOST_BLOCKS: usize = 8 * 4;

/// Codes as they are made for small numbers and for large ones (§7.1.1.1): for how many zeros at the most they are of the first
/// kind, and how many bits follow the 1 then; and how many at least in the second.
type Book = (u32, u32, u32);

/// For the difference of a first number to the last one, by the size of the last difference (table 9).
const FIRSTS: [Book; 4] = [(0, 0, 1), (0, 1, 2), (1, 2, 3), (0, 3, 4)];
/// For the very first number.
const START: Book = (0, 5, 6);
/// The ways in which the codes of noughts and of sizes are made (tables 10 and 11), each once.
const BOOKS: [Book; 7] =
    [(2, 0, 1), (1, 0, 1), (0, 0, 1), (1, 1, 2), (0, 1, 2), (0, 2, 3), (2, 0, 2)];
/// Which of [`BOOKS`] says how many noughts come before a number, by how many came before the last (table 10); for more it is as for the last here.
const RUNS: [u8; 16] = [0, 0, 1, 1, 2, 3, 3, 3, 3, 4, 4, 4, 4, 4, 4, 5];
/// And which the size of a number, less one, by that of the last (table 11).
const LEVELS: [u8; 16] = [6, 1, 0, 2, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 5, 5];

/// How many bits are looked up at once: nearly all codes of a film are no longer, and the tables are small enough to be always at hand.
const SHORT_BITS: u32 = 9;
/// How many bits of an entry of a [`Table`] say how long the code is, and how many which book is next; above them is what it stands for.
const LONG_BITS: u32 = 4;
const NEXT_BITS: u32 = 3;
/// For each of [`BOOKS`] (and one that is none) what the next [`SHORT_BITS`] bits begin with, or 0 if that is a longer code.
type Table = [u16; 8 << SHORT_BITS];
static SHORT_RUNS: Table = table(&RUNS);
static SHORT_LEVELS: Table = table(&LEVELS);

/// A table of short codes, after which the next of the same kind is by the book that `next` says.
#[expect(
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "done by the compiler, which refuses what is out of bounds; all numbers are of few bits"
)]
const fn table(next: &[u8; 16]) -> Table {
    let mut all = [0; 8 << SHORT_BITS];
    let mut at = 0;
    while at < BOOKS.len() << SHORT_BITS {
        let first = (at as u32).wrapping_shl(32 - SHORT_BITS);
        if let Some((own, long)) = split(first, BOOKS[at >> SHORT_BITS])
            && long <= SHORT_BITS
        {
            let book = next[if own < 15 { own as usize } else { 15 }] as u32;
            all[at] = (own << (LONG_BITS + NEXT_BITS) | book << LONG_BITS | long) as u16;
        }
        at = at.wrapping_add(1);
    }
    all
}

/// What a code at the beginning of these bits stands for, and how long it is: 32 at the most.
#[inline]
const fn split(next: u32, (last, small, large): Book) -> Option<(u32, u32)> {
    let zeros = next.leading_zeros();
    let more = zeros.wrapping_sub(last).wrapping_sub(1);
    let (long, off) = if zeros <= last {
        // (So many times 2 to `small`, and the rest.)
        let off = 1u32.wrapping_shl(small).wrapping_sub(zeros.wrapping_shl(small));
        (zeros.wrapping_add(1).wrapping_add(small), off)
    } else {
        let off = 1u32.wrapping_shl(large).wrapping_sub(last.wrapping_add(1).wrapping_shl(small));
        (zeros.wrapping_add(more).wrapping_add(1).wrapping_add(large), off)
    };
    if long > 32 {
        return None;
    }
    Some((next.wrapping_shr(32u32.wrapping_sub(long)).wrapping_sub(off), long))
}

/// What is next in a table: what it stands for, how long it is (0 if it isn't there) and which book comes after it.
#[inline]
fn look(table: &Table, book: u32, next: u64) -> (u32, u32, u32) {
    let at = usize::try_from(next.wrapping_shr(64 - SHORT_BITS)).unwrap_or(0);
    let at = usize::try_from(book).unwrap_or(0).wrapping_shl(SHORT_BITS) | at;
    let own = u32::from(table.get(at).copied().unwrap_or(0));
    let long = own & ((1 << LONG_BITS) - 1);
    (own >> (LONG_BITS + NEXT_BITS), long, own >> LONG_BITS & ((1 << NEXT_BITS) - 1))
}

/// The most noughts and the largest number that are looked at: far more than there is room for in a slice, and than a number can be.
const MOST: u32 = 1 << 24;

/// Data that says what cannot be.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Broken;

/// Reads bits, the highest of a byte first. After the end come noughts.
#[derive(Clone, Copy, Debug)]
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
}

impl Bits<'_> {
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

    /// The next 32.
    #[inline]
    fn next(&self) -> u32 {
        high(self.ahead())
    }

    #[inline]
    fn skip(&mut self, bits: u32) {
        self.at = self.at.saturating_add(usize::try_from(bits).unwrap_or(0));
    }

    fn read(&mut self, bits: u32) -> u32 {
        let own = self.next().wrapping_shr(32u32.wrapping_sub(bits));
        self.skip(bits);
        own
    }

    fn left(&self) -> usize {
        self.data.len().saturating_mul(8).saturating_sub(self.at)
    }

    fn is_over(&self) -> bool {
        self.at > self.data.len().saturating_mul(8)
    }

    /// Whether there is nothing but some noughts (§4.3, `endOfData`).
    #[inline]
    fn ends(&self) -> bool {
        self.left() < 32 && self.next() == 0
    }

    #[inline]
    fn code(&mut self, book: Book) -> Result<i32, Broken> {
        let (own, long) = split(self.next(), book).ok_or(Broken)?;
        self.skip(long);
        i32::try_from(own).map_err(|_large| Broken)
    }
}

/// The first 32 of 64 bits.
#[inline]
fn high(own: u64) -> u32 {
    u32::try_from(own.wrapping_shr(32)).unwrap_or(0)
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

/// 0, -1, 1, -2, 2 and so on (table 8).
#[inline]
fn signed(own: i32) -> i32 {
    own.wrapping_shr(1) ^ (own & 1).wrapping_neg()
}

/// A number of this size, less one.
#[inline]
fn sized(own: u32, is_less: bool) -> i32 {
    let own = own.wrapping_add(1).cast_signed();
    if is_less { own.wrapping_neg() } else { own }
}

/// Where a slice's samples go in a plane, and how: the first line, and how far it is to the next.
#[derive(Debug)]
pub(crate) struct Goal<'a> {
    pub(crate) samples: &'a mut [u16],
    pub(crate) step: usize,
    /// How many samples and lines there are from here on: fewer than the slice has at the right and at the bottom.
    pub(crate) wide: usize,
    pub(crate) high: usize,
}

impl Goal<'_> {
    /// All the same, so far across.
    fn fill(&mut self, across: usize, own: u16) {
        let wide = across.min(self.wide);
        for line in self.samples.chunks_mut(self.step.max(1)).take(self.high) {
            line.iter_mut().take(wide).for_each(|to| *to = own);
        }
    }
}

/// Where the blocks of a macroblock are, in blocks to the right and down.
type Places = &'static [(usize, usize)];
const LIGHT: Places = &[(0, 0), (1, 0), (0, 1), (1, 1)];
/// Colour of half the width: one under the other.
const HALF: Places = &[(0, 0), (0, 1)];
/// And of all of it (figure 8): these go down first.
const FULL: Places = &[(0, 0), (0, 1), (1, 0), (1, 1)];

/// The numbers of blocks of a slice, of one plane.
#[derive(Debug)]
struct Numbers {
    own: [i16; NUMBERS],
    /// Whether each block has any but its first.
    has_more: [bool; MOST_BLOCKS],
}

impl Numbers {
    /// Reads those of so many blocks, a power of two, and multiplies them: in eighths of what the transform wants.
    fn read(
        &mut self,
        data: &[u8],
        blocks: usize,
        (scan, weights): (&[u8; 64], &[i32; 64]),
    ) -> Result<(), Broken> {
        let mut bits = Bits { data, at: 0 };
        let shift = blocks.max(1).ilog2();
        let all = blocks.wrapping_shl(6).min(NUMBERS);
        let mut put = |at: usize, own: i32| {
            if at >= all {
                return Err(Broken);
            }
            let place = usize::from(scan.get(at.wrapping_shr(shift)).copied().unwrap_or(0));
            let block = at & blocks.wrapping_sub(1);
            // (What is larger cannot be: the transform wants 12 bits.)
            let own =
                own.clamp(-0x7FFF, 0x7FFF).wrapping_mul(weights.get(place).copied().unwrap_or(0));
            let own = i16::try_from(own.clamp(-0x7FFF, 0x7FFF)).unwrap_or(0);
            let more = self.has_more.get_mut(block).ok_or(Broken)?;
            *more |= place > 0;
            *self.own.get_mut(block.wrapping_shl(6) | place).ok_or(Broken)? = own;
            Ok(())
        };
        let mut own = signed(bits.code(START)?);
        put(0, own)?;
        let mut last = 3i32;
        for at in 1..blocks {
            let size = usize::try_from(last.wrapping_abs()).unwrap_or(0).min(3);
            let book = FIRSTS.get(size).copied().unwrap_or(START);
            let new = signed(bits.code(book)?);
            last = if last < 0 { new.wrapping_neg() } else { new };
            own = own.wrapping_add(last);
            put(at, own)?;
        }
        let mut at = blocks;
        let (mut run, mut level) = (u32::from(RUNS[4]), u32::from(LEVELS[1]));
        loop {
            // As long as there are 8 bytes, so that the end is far, and codes are short. The next bits, the highest first, and how many: all
            // before `from`.
            let skipped = u32::try_from(bits.at & 7).unwrap_or(0);
            let mut from = bits.at.wrapping_shr(3).wrapping_add(1);
            let first = data.get(from.wrapping_sub(1)).copied().map_or(0, u64::from);
            let mut held = first.wrapping_shl(skipped.wrapping_add(56));
            let mut count = 8u32.wrapping_sub(skipped);
            'short: while let Some(more) = data.get(from..).and_then(|own| own.first_chunk::<8>()) {
                held |= u64::from_be_bytes(*more).wrapping_shr(count);
                // (As many whole bytes as there is room for: then there are 56 bits or more.)
                let bytes = 63u32.wrapping_sub(count).wrapping_shr(3);
                from = from.wrapping_add(usize::try_from(bytes).unwrap_or(0));
                count |= 0b11_1000;
                // (Enough for two, of 19 bits at the most.)
                for _ in 0..2 {
                    let (before, long, next_run) = look(&SHORT_RUNS, run, held);
                    let rest = held.wrapping_shl(long);
                    let (own, own_long, next_level) = look(&SHORT_LEVELS, level, rest);
                    if long == 0 || own_long == 0 {
                        break 'short;
                    }
                    let rest = rest.wrapping_shl(own_long);
                    (run, level) = (next_run, next_level);
                    at = at.wrapping_add(usize::try_from(before).unwrap_or(0));
                    put(at, sized(own, rest.leading_ones() > 0))?;
                    at = at.wrapping_add(1);
                    held = rest.wrapping_shl(1);
                    count = count.wrapping_sub(long.wrapping_add(own_long).wrapping_add(1));
                }
            }
            bits.at = from.wrapping_mul(8).wrapping_sub(usize::try_from(count).unwrap_or(0));
            // One of any kind.
            if bits.ends() {
                break;
            }
            let mut any = |book: u32, books: &[u8; 16]| {
                let book = usize::try_from(book).ok().and_then(|own| BOOKS.get(own));
                let (own, long) = split(bits.next(), *book.ok_or(Broken)?).ok_or(Broken)?;
                bits.skip(long);
                let next = usize::try_from(own).unwrap_or(15).min(15);
                let next = books.get(next).copied().unwrap_or(0);
                if own > MOST { Err(Broken) } else { Ok((own, u32::from(next))) }
            };
            let (before, next_run) = any(run, &RUNS)?;
            let (own, next_level) = any(level, &LEVELS)?;
            (run, level) = (next_run, next_level);
            let is_less = bits.read(1) == 1;
            if bits.is_over() {
                return Err(Broken);
            }
            at = at.wrapping_add(usize::try_from(before).unwrap_or(0));
            put(at, sized(own, is_less))?;
            at = at.wrapping_add(1);
        }
        if bits.is_over() { Err(Broken) } else { Ok(()) }
    }

    /// Makes samples of them.
    fn show(&self, places: Places, blocks: usize, bits: u32, to: &mut Goal<'_>) {
        let across = if places.len() > 2 { 2 } else { 1 };
        let all = self.own.as_chunks::<64>().0.iter().zip(self.has_more).take(blocks);
        for ((own, has_more), block) in all.zip(0..usize::MAX) {
            let within = block.checked_rem(places.len()).and_then(|own| places.get(own));
            let (x, y) = within.copied().unwrap_or_default();
            let group = block.checked_div(places.len()).unwrap_or(0);
            let x = group.wrapping_mul(across).wrapping_add(x).wrapping_mul(8);
            let y = y.wrapping_mul(8);
            let (Some(wide), Some(high)) = (to.wide.checked_sub(x), to.high.checked_sub(y)) else {
                continue;
            };
            let samples = if has_more { fine::samples(own, bits) } else { fine::flat(own, bits) };
            let start = y.saturating_mul(to.step).saturating_add(x);
            let lines = to.samples.get_mut(start..).unwrap_or_default().chunks_mut(to.step.max(1));
            for (line, own) in lines.zip(&samples).take(high) {
                if let (Some(line), true) = (line.first_chunk_mut::<8>(), wide >= 8) {
                    *line = *own;
                    continue;
                }
                for (to, own) in line.iter_mut().zip(own).take(wide) {
                    *to = *own;
                }
            }
        }
    }
}

/// A slice of so many macroblocks: whether it is whole. What is not there of it is grey.
pub(crate) fn slice(
    header: &Header,
    data: &[u8],
    macroblocks: usize,
    planes: &mut [Goal<'_>; 3],
    mut alpha: Option<&mut Goal<'_>>,
) -> bool {
    if let Some(is_whole) = all(header, data, macroblocks, planes, alpha.as_deref_mut()) {
        return is_whole;
    }
    let across = macroblocks.saturating_mul(16);
    let colour = if header.is_full { across } else { macroblocks.saturating_mul(8) };
    let [light, blue, red] = planes;
    for (to, across) in [(light, across), (blue, colour), (red, colour)] {
        to.fill(across, header.grey());
    }
    if let Some(to) = alpha {
        to.fill(across, header.opaque());
    }
    false
}

fn all(
    header: &Header,
    data: &[u8],
    macroblocks: usize,
    planes: &mut [Goal<'_>; 3],
    alpha: Option<&mut Goal<'_>>,
) -> Option<bool> {
    let &[own, index, y0, y1, cb0, cb1, ref rest @ ..] = data else { return None };
    let size = |high: u8, low: u8| usize::from(u16::from_be_bytes([high, low]));
    let mut parts = data.get(usize::from(own.wrapping_shr(3))..)?;
    let light = parts.split_off(..size(y0, y1))?;
    let blue = parts.split_off(..size(cb0, cb1))?;
    // (The size of the last is only told if there is something after it.)
    let red = match (rest, header.alpha > 0) {
        (&[cr0, cr1, ..], true) => parts.split_off(..size(cr0, cr1))?,
        _ => std::mem::take(&mut parts),
    };
    let step = i32::from(index).clamp(1, 224);
    let step = if step > 128 { step.wrapping_sub(96).wrapping_mul(4) } else { step };
    let mut is_whole = true;
    let (order, count) = if header.is_full { (FULL, 4) } else { (HALF, 2) };
    let all = [(light, LIGHT, 4), (blue, order, count), (red, order, count)];
    let [weights, others] = header.weights;
    let weights = [weights, others].map(|own| own.map(|own| i32::from(own).wrapping_mul(step)));
    let [light_weights, colour_weights] = &weights;
    let both = [light_weights, colour_weights, colour_weights];
    for (((data, order, count), weights), to) in all.into_iter().zip(both).zip(planes) {
        let mut numbers = Numbers { own: [0; NUMBERS], has_more: [false; MOST_BLOCKS] };
        let blocks = macroblocks.saturating_mul(count);
        is_whole &= numbers.read(data, blocks, (header.scan(), weights)).is_ok();
        numbers.show(order, blocks, header.depth(), to);
    }
    if let Some(to) = alpha {
        let across = macroblocks.saturating_mul(16);
        is_whole &= read_alpha(parts, header, across, to).is_ok();
    }
    Some(is_whole)
}

/// How opaque each sample is: runs of the same, and differences between them (§7.1.2).
fn read_alpha(
    data: &[u8],
    header: &Header,
    across: usize,
    to: &mut Goal<'_>,
) -> Result<(), Broken> {
    let mut bits = Bits { data, at: 0 };
    let (mask, small, large) = if header.alpha > 1 { (0xFFFFu32, 7, 16) } else { (0xFF, 4, 8) };
    // (One less than nothing.)
    let mut own = mask;
    let mut left = 0u32;
    let mut all = Ok(());
    let (step, wide) = (to.step.max(1), to.wide);
    for line in to.samples.chunks_mut(step).take(to.high) {
        for x in 0..across {
            if left == 0 {
                let change = if bits.read(1) == 1 {
                    bits.read(large)
                } else {
                    let change = bits.read(small);
                    let size = change.wrapping_shr(1).wrapping_add(1);
                    if change & 1 == 1 { size.wrapping_neg() } else { size }
                };
                own = own.wrapping_add(change) & mask;
                left = 1;
                if bits.read(1) == 0 {
                    left = bits.read(4);
                    if left == 0 {
                        left = bits.read(11);
                    }
                    left = left.wrapping_add(1);
                }
                if bits.is_over() {
                    // (And so to the end: that is more than a slice has.)
                    (own, left, all) = (mask, u32::MAX, Err(Broken));
                }
            }
            left = left.wrapping_sub(1);
            if let Some(to) = line.get_mut(x).filter(|_| x < wide) {
                *to = u16::try_from(own).unwrap_or(0);
            }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::{BOOKS, LEVELS, RUNS, SHORT_BITS, SHORT_LEVELS, SHORT_RUNS, look, split};

    /// What is looked up is what the code says, and only what is longer is not there.
    #[test]
    fn short_codes_are_looked_up() {
        for (number, book) in (0u32..).zip(BOOKS) {
            for next in 0..1u32 << 16 {
                let (own, long) = split(next << 16, book).unwrap_or((0, u32::MAX));
                for (table, books) in [(&SHORT_RUNS, &RUNS), (&SHORT_LEVELS, &LEVELS)] {
                    let found = look(table, number, u64::from(next) << 48);
                    let after = usize::try_from(own).unwrap().min(15);
                    let wanted = (own, long, u32::from(books[after]));
                    let wanted = if long > SHORT_BITS { (0, 0, 0) } else { wanted };
                    assert_eq!(found, wanted, "{number} {next:b}");
                }
            }
        }
    }
}
