//! The passes over the blocks: one with all of them, or many that each add a little (T.81, annexes F and G).

use crate::codes::{Codes, Counts, Out, TABLES, Writer};
use crate::planes::Part;
use crate::{Error, head};

/// What a pass writes: of one part or of all, which numbers of each block, and how many of their lowest bits come later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Scan {
    /// `None` for all together.
    pub(crate) part: Option<usize>,
    /// The first and the last number of each block.
    pub(crate) from: usize,
    pub(crate) to: usize,
    /// Bits that are left out: how many it was before, or 0 if these numbers come for the first time; and now.
    pub(crate) before: u32,
    pub(crate) less: u32,
}

const fn scan(part: Option<usize>, (from, to): (usize, usize), before: u32, less: u32) -> Scan {
    Scan { part, from, to, before, less }
}

/// All at once.
const PLAIN: [Scan; 1] = [scan(None, (0, 63), 0, 0)];
/// Finer and finer: first how bright each block is, then the slow waves, of light earlier than of colours, and the lowest bits at last. So is it with most
/// programs, by what libjpeg has.
const COLOURED: [Scan; 10] = [
    scan(None, (0, 0), 0, 1),
    scan(Some(0), (1, 5), 0, 2),
    scan(Some(2), (1, 63), 0, 1),
    scan(Some(1), (1, 63), 0, 1),
    scan(Some(0), (6, 63), 0, 2),
    scan(Some(0), (1, 63), 2, 1),
    scan(None, (0, 0), 1, 0),
    scan(Some(2), (1, 63), 1, 0),
    scan(Some(1), (1, 63), 1, 0),
    scan(Some(0), (1, 63), 1, 0),
];
const GREY: [Scan; 6] = [
    scan(None, (0, 0), 0, 1),
    scan(Some(0), (1, 5), 0, 2),
    scan(Some(0), (6, 63), 0, 2),
    scan(Some(0), (1, 63), 2, 1),
    scan(None, (0, 0), 1, 0),
    scan(Some(0), (1, 63), 1, 0),
];

/// The passes of a picture of so many parts.
pub(crate) fn of(parts: usize, is_progressive: bool) -> &'static [Scan] {
    match (is_progressive, parts) {
        (false, _) => &PLAIN,
        (true, 1) => &GREY,
        (true, _) => &COLOURED,
    }
}

/// How many bits a number takes, and these bits: those of a negative one are of the number less 1 (F.1.2.1).
#[inline]
fn bits(own: i32) -> (u32, u32) {
    let count = 32u32.wrapping_sub(own.unsigned_abs().leading_zeros());
    let own = own.wrapping_add(own.wrapping_shr(31)).cast_unsigned();
    (own & 1u32.wrapping_shl(count).wrapping_sub(1), count)
}

/// How many ones after the other can be told to have nothing more.
const EMPTY_MOST: u32 = 0x7FFF;
/// How many bits are kept at the most until it is told what they are for: those of a block more fit in.
const KEPT: usize = 1024;

/// What is not written yet: blocks with nothing more, and lowest bits of numbers in them.
struct Later {
    empty: u32,
    bits: [u8; KEPT],
    count: usize,
}

impl Later {
    fn keep(&mut self, own: u32) {
        if let Some(to) = self.bits.get_mut(self.count) {
            *to = own.to_le_bytes()[0] & 1;
            self.count = self.count.saturating_add(1);
        }
    }

    /// Writes the blocks that had nothing more, and then their bits (G.1.2.2).
    fn write(&mut self, table: usize, to: &mut impl Out) {
        if self.empty > 0 {
            let count = self.empty.checked_ilog2().unwrap_or(0);
            let own = self.empty & 1u32.wrapping_shl(count).wrapping_sub(1);
            to.number(table, number(count, 0), own, count);
            self.empty = 0;
        }
        self.flush(0, to);
    }

    /// Writes the bits from one on, and forgets them.
    fn flush(&mut self, from: usize, to: &mut impl Out) {
        for own in self.bits.get(from..self.count).unwrap_or_default() {
            to.bits((*own).into(), 1);
        }
        self.count = self.count.min(from);
    }
}

/// How many zeros come before a number, or what stands for many blocks, and how many bits the number has.
#[inline]
fn number(before: u32, count: u32) -> u8 {
    u8::try_from(before.wrapping_shl(4) | count).unwrap_or(0)
}

/// Zeros that are told at once, sixteen.
const SIXTEEN: u8 = 0xF0;

/// The numbers of a block for the first time, from the second on.
#[inline]
fn first(
    own: &[i16],
    less: u32,
    is_plain: bool,
    table: usize,
    later: &mut Later,
    to: &mut impl Out,
) {
    let mut zeros = 0u32;
    for own in own {
        if *own == 0 {
            zeros = zeros.wrapping_add(1);
            continue;
        }
        // (What is left out is cut off, towards 0.)
        let size = i32::from(own.unsigned_abs().wrapping_shr(less));
        if size == 0 {
            zeros = zeros.wrapping_add(1);
            continue;
        }
        later.write(table, to);
        while zeros > 15 {
            to.number(table, SIXTEEN, 0, 0);
            zeros = zeros.wrapping_sub(16);
        }
        let (own, count) = bits(if *own < 0 { size.wrapping_neg() } else { size });
        to.number(table, number(zeros, count), own, count);
        zeros = 0;
    }
    if zeros > 0 {
        later.empty = later.empty.wrapping_add(1);
        if is_plain || later.empty == EMPTY_MOST {
            later.write(table, to);
        }
    }
}

/// One more bit for each number of a block (G.1.2.3).
fn finer(own: &[i16], less: u32, table: usize, later: &mut Later, to: &mut impl Out) {
    let size = |own: &i16| own.unsigned_abs().wrapping_shr(less);
    // After the last number that is new, zeros need not be told.
    let last = own.iter().rposition(|own| size(own) == 1);
    let mut zeros = 0u32;
    // The bits of this block come after those that were kept before.
    let mut from = later.count;
    for (at, own) in (0..usize::MAX).zip(own.iter()) {
        let size = size(own);
        if size == 0 {
            zeros = zeros.wrapping_add(1);
            continue;
        }
        while zeros > 15 && last.is_some_and(|last| at <= last) {
            let rest = take(later, from, table, to);
            to.number(table, SIXTEEN, 0, 0);
            rest.write(to);
            from = 0;
            zeros = zeros.wrapping_sub(16);
        }
        if size > 1 {
            later.keep(size.into());
            continue;
        }
        let rest = take(later, from, table, to);
        to.number(table, number(zeros, 1), u32::from(*own > 0), 1);
        rest.write(to);
        from = 0;
        zeros = 0;
    }
    if zeros > 0 || later.count > from {
        later.empty = later.empty.wrapping_add(1);
        // (So that the bits of another block fit in.)
        if later.empty == EMPTY_MOST || later.count > KEPT.saturating_sub(64) {
            later.write(table, to);
        }
    }
}

/// Bits of one block.
struct Rest {
    own: [u8; 64],
    count: usize,
}

impl Rest {
    fn write(&self, to: &mut impl Out) {
        self.own.iter().take(self.count).for_each(|own| to.bits((*own).into(), 1));
    }
}

/// Writes all that was kept before this block, and takes out its own bits, which come after the next number.
fn take(later: &mut Later, from: usize, table: usize, to: &mut impl Out) -> Rest {
    let mut rest = Rest { own: [0; 64], count: later.count.saturating_sub(from).min(64) };
    let own = later.bits.get(from..later.count).unwrap_or_default();
    rest.own.iter_mut().zip(own).for_each(|(to, own)| *to = *own);
    later.count = from;
    later.write(table, to);
    rest
}

/// Goes over the blocks of a pass.
fn go<O: Out>(scan: Scan, parts: &[Part], is_plain: bool, to: &mut O) {
    let mut before = [0i32; 3];
    let mut later = Later { empty: 0, bits: [0; KEPT], count: 0 };
    let mut block = |at: usize, own: &[i16; 64], to: &mut O| {
        let is_colour = usize::from(at > 0);
        if scan.from == 0 {
            let own = i32::from(own[0]).wrapping_shr(scan.less);
            if scan.before > 0 {
                to.bits(own.cast_unsigned() & 1, 1);
            } else if let Some(before) = before.get_mut(at) {
                let (more, count) = bits(own.wrapping_sub(*before));
                to.number(is_colour, number(0, count), more, count);
                *before = own;
            }
        }
        let Some(rest) = own.get(scan.from.max(1)..=scan.to).filter(|own| !own.is_empty()) else {
            return;
        };
        let table = is_colour.saturating_add(2);
        if scan.before > 0 {
            finer(rest, scan.less, table, &mut later, to);
        } else {
            first(rest, scan.less, is_plain, table, &mut later, to);
        }
    };
    let alone = if parts.len() == 1 { Some(0) } else { scan.part };
    if let Some((at, part)) = alone.and_then(|at| Some((at, parts.get(at)?))) {
        for line in part.blocks.chunks_exact(part.wide.max(1)).take(part.seen.1) {
            line.iter().take(part.seen.0).for_each(|own| block(at, own, to));
        }
        later.write(usize::from(at > 0).saturating_add(2), to);
        return;
    }
    // All parts together, piece by piece.
    let Some(first) = parts.first() else { return };
    let pieces = first.wide.checked_div(first.across).unwrap_or(0);
    let lines = first.blocks.len().checked_div(first.wide.saturating_mul(first.down)).unwrap_or(0);
    for line in 0..lines {
        for piece in 0..pieces {
            for (at, part) in (0..usize::MAX).zip(parts.iter()) {
                for y in 0..part.down {
                    let y = line.saturating_mul(part.down).saturating_add(y);
                    let from = y
                        .saturating_mul(part.wide)
                        .saturating_add(piece.saturating_mul(part.across));
                    let own = part.blocks.get(from..from.saturating_add(part.across));
                    own.unwrap_or_default().iter().for_each(|own| block(at, own, to));
                }
            }
        }
    }
}

/// Writes a pass, with the codes that fit it.
pub(crate) fn write(
    scan: &Scan,
    parts: &[Part],
    is_progressive: bool,
    to: &mut Vec<u8>,
) -> Result<(), Error> {
    let mut counts = Counts([[0; 256]; TABLES]);
    go(*scan, parts, !is_progressive, &mut counts);
    let codes = counts.0.each_ref().map(Codes::of);
    head::scan(scan, parts.len(), &codes, to)?;
    let mut writer = Writer::new(&codes, to);
    go(*scan, parts, !is_progressive, &mut writer);
    writer.end()
}
