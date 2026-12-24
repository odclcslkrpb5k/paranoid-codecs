//! PIZ: what values there are, a wavelet over them, and Huffman's code.

use crate::unpack::Block;
use crate::{Error, Meter, many};

/// How many values 16 bits have.
const VALUES: usize = 1 << 16;
/// The longest code there can be, and how many bits are looked up at once.
const LONGEST: usize = 58;
const QUICK: u32 = 12;
/// Units of work a value of the code's table; and one unpacked.
const TABLE_WORK: u64 = 2;
const VALUE_WORK: u64 = 6;
/// And one that goes through the wavelet.
const WAVE_WORK: u64 = 8;

/// Bits, the highest first.
struct Bits<'a> {
    rest: &'a [u8],
    held: u64,
    count: u32,
    /// How many were taken.
    used: u64,
}

impl Bits<'_> {
    /// Holds 57 at least, while there are any. (Those after the last are 0.)
    fn fill(&mut self) {
        while self.count <= 56 {
            let (v, rest) = self.rest.split_first().map_or((0, self.rest), |(&v, rest)| (v, rest));
            self.rest = rest;
            self.held |= u64::from(v).wrapping_shl(56u32.wrapping_sub(self.count));
            self.count = self.count.wrapping_add(8);
        }
    }

    fn drop(&mut self, bits: u32) {
        self.held = self.held.wrapping_shl(bits);
        self.count = self.count.saturating_sub(bits);
        self.used = self.used.wrapping_add(bits.into());
    }

    fn take(&mut self, bits: u32) -> u32 {
        self.fill();
        let v = self.held.wrapping_shr(64u32.wrapping_sub(bits));
        self.drop(bits);
        u32::try_from(v).unwrap_or(0)
    }
}

/// Huffman's code, of which files say only how long each value's is.
struct Code {
    /// By the next bits: how many of them are a code, and its value. None (0) is one that is longer.
    quick: Vec<(u8, u32)>,
    /// By length: the first code; how many there are; where their values begin.
    first: [u64; LONGEST + 1],
    count: [u32; LONGEST + 1],
    start: [usize; LONGEST + 1],
    values: Vec<u32>,
}

impl Code {
    /// Reads the lengths, from the least value there is to the greatest. (Those not there have none.)
    /// `None` if it is no code.
    fn read(bits: &mut Bits<'_>, least: u32, most: u32) -> Result<Option<Self>, Error> {
        let mut lengths = many(VALUES + 1, 0u8)?;
        let mut at = least;
        while at <= most {
            let len = bits.take(6);
            // As many without: 6 and more, or 2 to 5.
            let none = match len {
                63 => bits.take(8).saturating_add(6),
                59..=62 => len.saturating_sub(57),
                _ => 0,
            };
            if none > 0 {
                at = at.saturating_add(none);
                continue;
            }
            let slot = usize::try_from(at).ok().and_then(|at| lengths.get_mut(at));
            let Some(slot) = slot else { return Ok(None) };
            *slot = u8::try_from(len).unwrap_or(0);
            at = at.saturating_add(1);
        }
        let mut code = Self {
            quick: many(1 << QUICK, (0, 0))?,
            first: [0; LONGEST + 1],
            count: [0; LONGEST + 1],
            start: [0; LONGEST + 1],
            values: Vec::new(),
        };
        for &len in lengths.iter().filter(|&&len| len > 0) {
            if let Some(slot) = code.count.get_mut(usize::from(len)) {
                *slot = slot.wrapping_add(1);
            }
        }
        // The longest have the lowest codes.
        let mut next = 0u64;
        for (first, &count) in code.first.iter_mut().zip(&code.count).skip(1).rev() {
            *first = next;
            next = next.wrapping_add(count.into()).wrapping_shr(1);
        }
        let mut all = 0usize;
        for (start, &count) in code.start.iter_mut().zip(&code.count) {
            *start = all;
            all = all.wrapping_add(usize::try_from(count).unwrap_or(0));
        }
        code.values = many(all, 0)?;
        let mut taken = [0usize; LONGEST + 1];
        for (value, &len) in (0..u32::MAX).zip(&lengths).filter(|(_, len)| **len > 0) {
            let len = usize::from(len);
            let (Some(taken), Some(&start), Some(&first)) =
                (taken.get_mut(len), code.start.get(len), code.first.get(len))
            else {
                continue;
            };
            let number = *taken;
            *taken = number.wrapping_add(1);
            if let Some(slot) = code.values.get_mut(start.wrapping_add(number)) {
                *slot = value;
            }
            let short = u32::try_from(len).unwrap_or(0);
            if short <= QUICK {
                // All that begin with it.
                let spare = QUICK.wrapping_sub(short);
                let own = first.wrapping_add(u64::try_from(number).unwrap_or(0));
                let from = usize::try_from(own.wrapping_shl(spare)).unwrap_or(usize::MAX);
                let to = from.saturating_add(1usize.wrapping_shl(spare));
                let Some(slots) = code.quick.get_mut(from..to) else { return Ok(None) };
                slots.fill((u8::try_from(len).unwrap_or(0), value));
            }
        }
        Ok(Some(code))
    }

    /// The next value; `None` if there is no such code.
    fn next(&self, bits: &mut Bits<'_>) -> Option<u32> {
        bits.fill();
        let quick = usize::try_from(bits.held.wrapping_shr(64u32.wrapping_sub(QUICK))).ok()?;
        let &(len, value) = self.quick.get(quick)?;
        if len > 0 {
            bits.drop(len.into());
            return Some(value);
        }
        let all = self.first.iter().zip(&self.count).zip(&self.start).zip(0u32..59);
        for (((&first, &count), &start), len) in all.skip(13) {
            let own = bits.held.wrapping_shr(64u32.wrapping_sub(len));
            let number = own.wrapping_sub(first);
            if own >= first && number < u64::from(count) {
                bits.drop(len);
                return self.values.get(start.wrapping_add(usize::try_from(number).ok()?)).copied();
            }
        }
        None
    }
}

/// What Huffman's code has packed, into `out`; whether all of it was there.
pub(crate) fn huffman(data: &[u8], out: &mut [u16], meter: &mut Meter) -> Result<bool, Error> {
    let long = |at| crate::head::long(data, at);
    let (Some(least), Some(most), Some(count), Some(rest)) =
        (long(0), long(4), long(12), data.get(20..))
    else {
        return Ok(out.is_empty());
    };
    if most > 1 << 16 || least > most {
        return Ok(false);
    }
    meter.each(VALUES, TABLE_WORK)?;
    meter.each(out.len(), VALUE_WORK)?;
    let mut bits = Bits { rest, held: 0, count: 0, used: 0 };
    let Some(code) = Code::read(&mut bits, least, most)? else { return Ok(false) };
    // The values begin with the next whole byte.
    let from = usize::try_from(bits.used.div_ceil(8)).unwrap_or(usize::MAX);
    let rest = rest.get(from..).unwrap_or_default();
    let known = u64::from(count).min(u64::try_from(rest.len()).unwrap_or(0).saturating_mul(8));
    let mut bits = Bits { rest, held: 0, count: 0, used: 0 };
    let mut slots = out.iter_mut();
    let mut before = 0u16;
    while slots.len() > 0 {
        if bits.used >= known {
            return Ok(false);
        }
        let Some(value) = code.next(&mut bits) else { return Ok(false) };
        if value == most {
            let times = usize::try_from(bits.take(8)).unwrap_or(0);
            slots.by_ref().take(times).for_each(|slot| *slot = before);
        } else {
            before = u16::try_from(value).unwrap_or(0);
            if let Some(slot) = slots.next() {
                *slot = before;
            }
        }
    }
    Ok(true)
}

/// Two values from their middle and how far apart they are, where neither needs all 16 bits.
fn small(middle: u16, apart: u16) -> (u16, u16) {
    let (middle, apart) = (middle.cast_signed(), apart.cast_signed());
    let a = middle.wrapping_add(apart & 1).wrapping_add(apart.wrapping_shr(1));
    (a.cast_unsigned(), a.wrapping_sub(apart).cast_unsigned())
}

/// The same for any.
fn large(middle: u16, apart: u16) -> (u16, u16) {
    let b = middle.wrapping_sub(apart.wrapping_shr(1));
    (apart.wrapping_add(b).wrapping_sub(0x8000), b)
}

/// Undoes the wavelet over a plane whose values are `each` apart in rows that are `row` long. `at` is which of
/// `each` it is.
fn unwave(
    plane: &mut [u16],
    (at, each): (usize, usize),
    (columns, rows): (usize, usize),
    undo: impl Fn(u16, u16) -> (u16, u16),
) {
    let row = columns.saturating_mul(each);
    let side = columns.min(rows);
    let mut half = 1usize;
    while half.saturating_mul(2) <= side {
        half = half.saturating_mul(2);
    }
    // From pairs that are far apart to those that are next to each other.
    while {
        half /= 2;
        half > 0
    } {
        let (wide, step) = (half.saturating_mul(2), half.saturating_mul(each));
        let across = wide.saturating_mul(each);
        for rows in plane.chunks_mut(wide.saturating_mul(row).max(1)) {
            let last = rows.len() < wide.saturating_mul(row);
            let Some((upper, lower)) = rows.split_at_mut_checked(half.saturating_mul(row)) else {
                continue;
            };
            let upper = upper.get_mut(..row).unwrap_or_default().chunks_mut(across.max(1));
            if last {
                // Rows without others: only from side to side. (The first of what is left, if there are so many.)
                for four in upper {
                    if four.len() >= across
                        && let Ok([a, b]) = four.get_disjoint_mut([at, step.saturating_add(at)])
                    {
                        (*a, *b) = undo(*a, *b);
                    }
                }
                continue;
            }
            let lower = lower.get_mut(..row).unwrap_or_default().chunks_mut(across.max(1));
            for (upper, lower) in upper.zip(lower) {
                let whole = upper.len() >= across;
                let two = [at, step.saturating_add(at)];
                if !whole {
                    // Columns without others, if there are so many.
                    if upper.len() >= step
                        && let (Some(a), Some(c)) = (upper.get_mut(at), lower.get_mut(at))
                    {
                        (*a, *c) = undo(*a, *c);
                    }
                    continue;
                }
                if let (Ok([a, b]), Ok([c, d])) =
                    (upper.get_disjoint_mut(two), lower.get_disjoint_mut(two))
                {
                    let ((a2, c2), (b2, d2)) = (undo(*a, *c), undo(*b, *d));
                    ((*a, *b), (*c, *d)) = (undo(a2, b2), undo(c2, d2));
                }
            }
        }
    }
}

/// A piece packed so, into its channels, one after the other.
pub(crate) fn unpack(
    data: &[u8],
    block: &Block<'_>,
    out: &mut [u8],
    meter: &mut Meter,
) -> Result<bool, Error> {
    let two =
        |at: usize| data.get(at..)?.first_chunk().map(|two| usize::from(u16::from_le_bytes(*two)));
    let (Some(least), Some(most)) = (two(0), two(2)) else { return Ok(false) };
    // Which values there are, a bit for each: bytes that are all 0 before and after are left out.
    let len = if least <= most { most.saturating_sub(least).saturating_add(1) } else { 0 };
    let known = data.get(4..len.saturating_add(4)).unwrap_or_default();
    if most >= VALUES / 8 || known.len() < len {
        return Ok(false);
    }
    meter.each(VALUES, TABLE_WORK)?;
    let mut table = many(VALUES, 0u16)?;
    let mut slots = table.iter_mut().skip(1);
    let mut count = 1usize;
    for (at, &byte) in (least..VALUES).zip(known) {
        for bit in 0..8u32 {
            let value = at.wrapping_mul(8).wrapping_add(usize::try_from(bit).unwrap_or(0));
            if byte.wrapping_shr(bit) & 1 == 1
                && value > 0
                && let Some(slot) = slots.next()
            {
                *slot = u16::try_from(value).unwrap_or(0);
                count = count.wrapping_add(1);
            }
        }
    }
    let at = len.saturating_add(4);
    let size = crate::head::long(data, at).and_then(|len| usize::try_from(len).ok()).unwrap_or(0);
    let from = at.saturating_add(4);
    let rest = data.get(from..).unwrap_or_default();
    let mut values = many(out.len() / 2, 0u16)?;
    let good = huffman(rest.get(..size).unwrap_or(rest), &mut values, meter)?;
    meter.each(values.len(), WAVE_WORK)?;
    let mut rest = &mut values[..];
    for plane in block.planes() {
        let each = plane.kind.bytes() / 2;
        let len = plane.columns.saturating_mul(plane.rows).saturating_mul(each);
        let Some((own, after)) = rest.split_at_mut_checked(len) else { break };
        rest = after;
        for at in 0..each {
            let size = (plane.columns, plane.rows);
            // (The greatest number a value can have says which way it was done.)
            if count <= 1 << 14 {
                unwave(own, (at, each), size, small);
            } else {
                unwave(own, (at, each), size, large);
            }
        }
    }
    for (two, &v) in out.as_chunks_mut::<2>().0.iter_mut().zip(&values) {
        *two = table.get(usize::from(v)).copied().unwrap_or(0).to_le_bytes();
    }
    Ok(good)
}
