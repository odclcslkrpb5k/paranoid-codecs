//! Numbers as tokens and bits after them (Annex C): tokens by ranges (ANS) or by codes of whole bits, a code for each
//! cluster of contexts; and copies of numbers that were before.

use crate::bits::Bits;
use crate::num::{at, bits_for, byte, long, low, rem, size};
use crate::{Error, many, push};
use std::cmp::Ordering;

/// All likelihoods of a table add up to 2 to this power.
const LOG_RANGE: u32 = 12;
const RANGE: u32 = 1 << LOG_RANGE;
/// What is left when a stream has ended as it should.
const FINAL: u32 = 0x13 << 16;
/// How many numbers back a copy may begin.
const WINDOW: usize = 1 << 20;
/// The longest code of whole bits, and how many of them are looked up at once.
const LONGEST: u32 = 15;
const QUICK: u32 = 10;
/// Work for each entry of a table made, and for each context.
const ENTRY_WORK: u64 = 4;
const CONTEXT_WORK: u64 = 24;

const fn bad(what: &'static str) -> Error {
    Error::Corrupt(what)
}

/// How a number is made of a token: small ones are tokens themselves, of others some bits at the top and at the end
/// are in the token.
#[derive(Clone, Copy, Debug, Default)]
struct Config {
    split: u32,
    top: u32,
    end: u32,
}

impl Config {
    fn read(bits: &mut Bits<'_>, log_alphabet: u32) -> Result<Self, Error> {
        let few = |most: u32| bits_for(most.wrapping_add(1));
        let split = bits.read(few(log_alphabet))?;
        let (mut top, mut end) = (0, 0);
        if split != log_alphabet {
            top = bits.read(few(split))?;
            let left = split.checked_sub(top).ok_or(bad("a way to make numbers"))?;
            end = bits.read(few(left))?;
            if end > left {
                return Err(bad("a way to make numbers"));
            }
        }
        Ok(Self { split, top, end })
    }

    #[inline]
    fn number(self, token: u32, bits: &mut Bits<'_>) -> Result<u32, Error> {
        let more = token.wrapping_sub(1u32.wrapping_shl(self.split));
        if more.cast_signed() < 0 {
            return Ok(token);
        }
        let known = self.top.wrapping_add(self.end);
        let count = self.split.wrapping_sub(known).wrapping_add(more.wrapping_shr(known)) & 31;
        let mask = |bits: u32| 1u32.wrapping_shl(bits).wrapping_sub(1);
        let end = token & mask(self.end);
        let first = 1u32.wrapping_shl(self.top);
        let top = token.wrapping_shr(self.end) & mask(self.top) | first;
        let middle = bits.read(count)?;
        // (What has more than 32 bits loses them, as in libjxl.)
        let v = u64::from(top).wrapping_shl(count) | u64::from(middle);
        Ok(low(v.wrapping_shl(self.end)) | end)
    }
}

/// A place in a table of ranges: which of two symbols it is of, and where in the symbol's own range.
#[derive(Clone, Copy, Debug, Default)]
struct Entry {
    /// From here on it is `other`'s.
    cutoff: u16,
    offset: u16,
    own_much: u16,
    other_much: u16,
    other: u8,
}

#[derive(Debug)]
struct Alias {
    entries: Vec<Entry>,
    log_entry: u32,
}

/// So many bits, if any: up to 2 to the power of 2 to the power of `count`.
fn small(bits: &mut Bits<'_>, count: u32) -> Result<u32, Error> {
    if !bits.flag()? {
        return Ok(0);
    }
    let n = bits.read(count)?;
    Ok(1u32.wrapping_shl(n).wrapping_add(bits.read(n)?))
}

/// How large a likelihood is, about: its logarithm and one, or 13 for more of the one before.
fn logarithm(bits: &mut Bits<'_>) -> Result<u8, Error> {
    let next = bits.peek(7);
    let either = |a: u8, b: u8| if next & 8 == 0 { a } else { b };
    let (length, v) = match (next & 7, next.wrapping_shr(4)) {
        (0, _) => (3, 10),
        (2, _) => (3, 7),
        (4, _) => (3, 6),
        (5, _) => (3, 8),
        (6, _) => (3, 9),
        (3, _) => (4, either(3, 1)),
        (7, _) => (4, either(5, 2)),
        _ if next & 8 != 0 => (4, 4),
        (_, 1 | 3 | 5 | 7) => (5, 0),
        (_, 2 | 6) => (6, 11),
        (_, 0) => (7, 12),
        _ => (7, 13),
    };
    bits.pass(length)?;
    Ok(v)
}

/// The likelihood of each symbol, of which there are 256 at most; they add up to [`RANGE`].
type Counts = [u16; 256];

fn histogram(bits: &mut Bits<'_>) -> Result<Counts, Error> {
    /// What is said of a file where the likelihoods of all symbols are not 4096 together.
    const SUM: Error = bad("likelihoods that do not add up");
    let mut counts = [0u16; 256];
    let mut put = |symbol: u32, much: u32| {
        if let Some(slot) = counts.get_mut(size(symbol)) {
            *slot = slot.wrapping_add(u16::try_from(much).unwrap_or(0));
        }
    };
    if bits.flag()? {
        let two = bits.flag()?;
        let first = small(bits, 3)?;
        if !two {
            put(first, RANGE);
            return Ok(counts);
        }
        let second = small(bits, 3)?;
        if first == second {
            return Err(bad("one symbol twice"));
        }
        let much = bits.read(LOG_RANGE)?;
        put(first, much);
        put(second, RANGE.wrapping_sub(much));
        return Ok(counts);
    }
    if bits.flag()? {
        let all = small(bits, 3)?.wrapping_add(1);
        let (each, more) = (RANGE.checked_div(all), RANGE.checked_rem(all));
        for i in 0..all.min(256) {
            put(i, each.unwrap_or(0).wrapping_add(u32::from(i < more.unwrap_or(0))));
        }
        return Ok(counts);
    }
    let mut ones = 0;
    while ones < 3 && bits.flag()? {
        ones = u32::wrapping_add(ones, 1);
    }
    let shift = (bits.read(ones)? | 1u32.wrapping_shl(ones)).wrapping_sub(1);
    if shift > LOG_RANGE.wrapping_add(1) {
        return Err(bad("how exact likelihoods are"));
    }
    let length = size(small(bits, 3)?).wrapping_add(3);
    // (A length may be more than 256 by a few, whose likelihoods are then none.)
    let mut logs = [0u8; 259];
    let logs = logs.get_mut(..length).ok_or(bad("too many symbols"))?;
    let mut same = [0usize; 259];
    let mut left_out: Option<(u8, usize)> = None;
    let mut i = 0usize;
    while i < length {
        let v = logarithm(bits)?;
        if let Some(slot) = logs.get_mut(i) {
            *slot = v;
        }
        if v == 13 {
            let run = size(small(bits, 3)?);
            if let Some(slot) = same.get_mut(i) {
                *slot = run.wrapping_add(4);
            }
            i = i.wrapping_add(run).wrapping_add(4);
            continue;
        }
        if v > 0 && left_out.is_none_or(|(most, _)| v > most) {
            left_out = Some((v, i));
        }
        i = i.wrapping_add(1);
    }
    let (_, left_out) = left_out.ok_or(SUM)?;
    if logs.get(left_out.wrapping_add(1)) == Some(&13) {
        return Err(bad("more of what is left out"));
    }
    let (mut before, mut repeat, mut total) = (0u32, 0usize, 0u32);
    for (i, &log) in (0usize..usize::MAX).zip(&*logs) {
        repeat = match at(&same, i) {
            0 => repeat,
            more => more,
        };
        let much = if repeat > 0 {
            repeat = repeat.wrapping_sub(1);
            before
        } else if i == left_out || log == 0 {
            0
        } else {
            let whole = u32::from(log).wrapping_sub(1);
            let first = 1u32.wrapping_shl(whole);
            let far = LOG_RANGE.saturating_sub(whole).wrapping_shr(1);
            let more = whole.min(shift.saturating_sub(far));
            let rest = if shift == 0 { 0 } else { bits.read(more)? };
            let more = if shift == 0 { 0 } else { more };
            first.wrapping_add(rest.wrapping_shl(whole.wrapping_sub(more)))
        };
        before = much;
        total = total.wrapping_add(much);
        if much > 0 && i > 255 {
            return Err(bad("too many symbols"));
        }
        put(u32::try_from(i).unwrap_or(u32::MAX), much);
    }
    let rest = RANGE.checked_sub(total).filter(|&v| v > 0).ok_or(SUM)?;
    put(u32::try_from(left_out).unwrap_or(u32::MAX), rest);
    Ok(counts)
}

/// Symbols, the last put there being the first to be taken.
struct Pile([u8; 256], usize);

impl Default for Pile {
    fn default() -> Self {
        Self([0; 256], 0)
    }
}

impl Pile {
    fn push(&mut self, symbol: u8) {
        if let Some(slot) = self.0.get_mut(self.1) {
            (*slot, self.1) = (symbol, self.1.wrapping_add(1));
        }
    }

    fn pop(&mut self) -> Option<u8> {
        self.1 = self.1.checked_sub(1)?;
        self.0.get(self.1).copied()
    }
}

impl Alias {
    fn new(counts: &Counts, log_alphabet: u32) -> Result<Self, Error> {
        /// What is said of a file where the likelihoods of all symbols are not 4096 together.
        const SUM: Error = bad("likelihoods that do not add up");
        let all = 1usize.wrapping_shl(log_alphabet);
        let (counts, over) = counts.split_at_checked(all).unwrap_or((counts, &[]));
        if over.iter().any(|&v| v > 0) {
            return Err(bad("too many symbols"));
        }
        let log_entry = LOG_RANGE.wrapping_sub(log_alphabet);
        let entry = u16::try_from(1u32.wrapping_shl(log_entry)).unwrap_or(0);
        let range = u16::try_from(RANGE).unwrap_or(0);
        let mut entries = many(all, Entry::default())?;
        if let Some(only) = (0u8..=255).zip(counts).find_map(|(i, &v)| (v == range).then_some(i)) {
            for (e, i) in entries.iter_mut().zip(0..u16::MAX) {
                *e = Entry { other: only, offset: entry.wrapping_mul(i), other_much: range, ..*e };
            }
            return Ok(Self { entries, log_entry });
        }
        // What symbols have too much of for their own entry goes where there is room.
        let mut cut = [0u16; 256];
        cut.iter_mut().zip(counts).for_each(|(slot, &v)| *slot = v);
        let (mut over, mut under) = (Pile::default(), Pile::default());
        for (i, v) in (0u8..=255).zip(counts) {
            match v.cmp(&entry) {
                Ordering::Greater => over.push(i),
                Ordering::Less => under.push(i),
                Ordering::Equal => {}
            }
        }
        while let Some(rich) = over.pop() {
            let poor = under.pop().ok_or(SUM)?;
            let needs = entry.wrapping_sub(at(&cut, poor));
            let left = at(&cut, rich).wrapping_sub(needs);
            if let Some(slot) = cut.get_mut(usize::from(rich)) {
                *slot = left;
            }
            if let Some(e) = entries.get_mut(usize::from(poor)) {
                (e.other, e.offset) = (rich, left);
            }
            match left.cmp(&entry) {
                Ordering::Greater => over.push(rich),
                Ordering::Less => under.push(rich),
                Ordering::Equal => {}
            }
        }
        for (e, (i, &cut)) in entries.iter_mut().zip((0u8..=255).zip(&cut)) {
            if cut == entry {
                (e.other, e.offset, e.cutoff) = (i, 0, 0);
            } else {
                // (May go below 0, until the place in the entry is added.)
                (e.offset, e.cutoff) = (e.offset.wrapping_sub(cut), cut);
            }
            (e.own_much, e.other_much) = (at(counts, i), at(counts, e.other));
        }
        Ok(Self { entries, log_entry })
    }
}

/// A code of whole bits: short ones by a table, others by counting.
#[derive(Debug, Default)]
struct Prefix {
    /// For the next bits: the symbol, and how many bits it takes (0: longer than the table knows).
    quick: Vec<(u16, u8)>,
    width: u32,
    /// How many codes there are of each length, and all symbols, those with the shortest first.
    counts: [u32; 16],
    symbols: Vec<u16>,
}

impl Prefix {
    fn of(lengths: &[u8]) -> Result<Self, Error> {
        let mut counts = [0u32; 16];
        for &length in lengths {
            if let Some(slot) = counts.get_mut(usize::from(length)) {
                *slot = slot.wrapping_add(1);
            }
        }
        if let Some(none) = counts.first_mut() {
            *none = 0;
        }
        // Where the symbols of each length begin.
        let mut starts = [0u32; 16];
        let mut total = 0u32;
        for (start, &count) in starts.iter_mut().zip(&counts) {
            *start = total;
            total = total.wrapping_add(count);
        }
        let mut symbols = many(size(total), 0u16)?;
        for (symbol, &length) in (0u16..u16::MAX).zip(lengths).filter(|(_, length)| **length > 0) {
            if let Some(start) = starts.get_mut(usize::from(length)) {
                if let Some(slot) = symbols.get_mut(size(*start)) {
                    *slot = symbol;
                }
                *start = start.wrapping_add(1);
            }
        }
        let longest = (0u32..16).zip(&counts).filter(|(_, c)| **c > 0).map(|(l, _)| l).max();
        let width = longest.unwrap_or(0).min(QUICK);
        let mut own = Self { quick: Vec::new(), width, counts, symbols };
        if own.symbols.len() > 1 {
            let mut quick = many(1usize.wrapping_shl(width), (0u16, 0u8))?;
            for (next, slot) in (0u32..u32::MAX).zip(&mut quick) {
                if let Some((symbol, length)) = own.counted(next, width) {
                    *slot = (symbol, byte(length));
                }
            }
            own.quick = quick;
        }
        Ok(own)
    }

    /// The symbol that `next` begins with, if its code is no longer than `most`, and how long that is.
    fn counted(&self, next: u32, most: u32) -> Option<(u16, u32)> {
        let (mut code, mut first, mut index) = (0u32, 0u32, 0u32);
        for (length, &count) in (1u32..=most).zip(self.counts.iter().skip(1)) {
            code |= next.wrapping_shr(length.wrapping_sub(1)) & 1;
            let own = code.wrapping_sub(first);
            if own < count {
                return Some((at(&self.symbols, size(index.wrapping_add(own))), length));
            }
            index = index.wrapping_add(count);
            first = first.wrapping_add(count).wrapping_shl(1);
            code = code.wrapping_shl(1);
        }
        None
    }

    #[inline]
    fn symbol(&self, bits: &mut Bits<'_>) -> Result<u32, Error> {
        if self.quick.is_empty() {
            return Ok(at(&self.symbols, 0usize).into());
        }
        let next = bits.peek(LONGEST);
        let short = next & 1u32.wrapping_shl(self.width).wrapping_sub(1);
        let (symbol, length) = match at(&self.quick, size(short)) {
            (_, 0) => self.counted(next, LONGEST).ok_or(bad("a code there is none of"))?,
            (symbol, length) => (symbol, length.into()),
        };
        bits.pass(length)?;
        Ok(symbol.into())
    }

    /// As Brotli has it (RFC 7932, 3.4 and 3.5).
    fn read(bits: &mut Bits<'_>, all: usize) -> Result<Self, Error> {
        /// What is said of a file where the lengths of prefix codes make no code.
        const LENGTHS: Error = bad("lengths of codes");
        /// The order in which the lengths of lengths are stored: Brotli's (RFC 7932, 3.5).
        const ORDER: [u8; 18] = [1, 2, 3, 4, 0, 5, 17, 6, 16, 7, 8, 9, 10, 11, 12, 13, 14, 15];
        bits.work.spend(long(all).saturating_mul(ENTRY_WORK).saturating_add(1 << QUICK))?;
        let mut lengths = many(all, 0u8)?;
        let skip = bits.read(2)?;
        if skip == 1 {
            Self::read_simple(bits, &mut lengths)?;
            return Self::of(&lengths);
        }
        let mut inner = [0u8; 18];
        let (mut room, mut codes) = (32i32, 0u32);
        for &place in ORDER.iter().skip(size(skip)) {
            if room <= 0 {
                break;
            }
            let next = bits.peek(4);
            let (length, v) = match (next & 3, next.wrapping_shr(2)) {
                (0, _) => (2, 0),
                (1, _) => (2, 4),
                (2, _) => (2, 3),
                (_, 0 | 2) => (3, 2),
                (_, 1) => (4, 1),
                _ => (4, 5),
            };
            bits.pass(length)?;
            if let Some(slot) = inner.get_mut(usize::from(place)) {
                *slot = v;
            }
            if v != 0 {
                room = room.wrapping_sub(32i32.wrapping_shr(v.into()));
                codes = codes.wrapping_add(1);
            }
        }
        if codes != 1 && room != 0 {
            return Err(LENGTHS);
        }
        let inner = Self::of(&inner)?;
        let mut room = 1i32 << LONGEST;
        let (mut from, mut last, mut repeat, mut repeated) = (0usize, 8u8, 0u32, 0u8);
        while from < all && room > 0 {
            let code = inner.symbol(bits)?;
            let (run, length) = if code < 16 {
                repeat = 0;
                if code != 0 {
                    last = byte(code);
                }
                (1, byte(code))
            } else {
                let extra = code.wrapping_sub(14);
                let own = if code == 16 { last } else { 0 };
                if repeated != own {
                    (repeat, repeated) = (0, own);
                }
                let old = repeat;
                repeat = repeat.saturating_sub(2).checked_shl(extra).ok_or(LENGTHS)?;
                repeat = repeat.saturating_add(bits.read(extra)?).saturating_add(3);
                (size(repeat.saturating_sub(old)), own)
            };
            let end = from.saturating_add(run);
            lengths.get_mut(from..end).ok_or(LENGTHS)?.fill(length);
            from = end;
            if length != 0 {
                let each = (1i64 << LONGEST).wrapping_shr(length.into());
                let taken = i64::try_from(run).unwrap_or(i64::MAX).saturating_mul(each);
                room = room.saturating_sub(i32::try_from(taken).unwrap_or(i32::MAX));
            }
        }
        if room != 0 { Err(LENGTHS) } else { Self::of(&lengths) }
    }

    fn read_simple(bits: &mut Bits<'_>, lengths: &mut [u8]) -> Result<(), Error> {
        let width = bits_for(u32::try_from(lengths.len()).unwrap_or(u32::MAX));
        let count = bits.read(2)?;
        let mut symbols = [None; 4];
        for i in 0..=size(count) {
            let symbol = Some(size(bits.read(width)?));
            if symbols.contains(&symbol) {
                return Err(bad("one symbol twice"));
            }
            symbols.iter_mut().skip(i).take(1).for_each(|slot| *slot = symbol);
        }
        let shape: [u8; 4] = match count {
            0 => [1, 0, 0, 0],
            1 => [1, 1, 0, 0],
            2 => [1, 2, 2, 0],
            _ if bits.flag()? => [1, 2, 3, 3],
            _ => [2; 4],
        };
        for (symbol, length) in symbols.iter().flatten().zip(shape) {
            *lengths.get_mut(*symbol).ok_or(bad("too many symbols"))? = length;
        }
        Ok(())
    }
}

#[derive(Debug)]
enum Codes {
    Ranges(Vec<Alias>),
    Prefix(Vec<Prefix>),
}

/// What the numbers of a stream are written with.
#[derive(Debug)]
pub(crate) struct Coding {
    codes: Codes,
    configs: Vec<Config>,
    clusters: Vec<u8>,
    /// Tokens from the first on are lengths of copies, of at least the second.
    copies: Option<(u32, u32, Config)>,
}

impl Coding {
    pub(crate) fn read(bits: &mut Bits<'_>, contexts: usize) -> Result<Self, Error> {
        Self::nested(bits, contexts, true)
    }

    fn nested(bits: &mut Bits<'_>, contexts: usize, may_copy: bool) -> Result<Self, Error> {
        let mut contexts = contexts;
        let mut copies = None;
        if bits.flag()? {
            if !may_copy {
                return Err(bad("copies where none may be"));
            }
            let from = bits.number([(0, 224), (0, 512), (0, 4096), (15, 8)])?;
            let least = bits.number([(0, 3), (0, 4), (2, 5), (8, 9)])?;
            contexts = contexts.saturating_add(1);
            copies = Some((from, least, Config::read(bits, 8)?));
        }
        bits.work.spend(long(contexts).saturating_mul(CONTEXT_WORK))?;
        let mut clusters = many(contexts, 0u8)?;
        if contexts > 1 {
            read_clusters(bits, &mut clusters)?;
        }
        let count = usize::from(clusters.iter().copied().max().unwrap_or(0)).saturating_add(1);
        let prefix = bits.flag()?;
        let log_alphabet = if prefix { LONGEST } else { bits.read(2)?.wrapping_add(5) };
        let mut configs = many(count, Config::default())?;
        for slot in &mut configs {
            *slot = Config::read(bits, log_alphabet)?;
        }
        let codes = if prefix {
            let mut sizes = many(count, 0usize)?;
            for slot in &mut sizes {
                *slot = size(small(bits, 4)?).saturating_add(1);
            }
            let mut codes = Vec::new();
            for all in sizes {
                push(
                    &mut codes,
                    match all {
                        1 => Prefix::default(),
                        _ if all > 1 << LONGEST => return Err(bad("too many symbols")),
                        _ => Prefix::read(bits, all)?,
                    },
                )?;
            }
            Codes::Prefix(codes)
        } else {
            let mut tables = Vec::new();
            for _ in 0..count {
                bits.work.spend(ENTRY_WORK.wrapping_shl(log_alphabet))?;
                push(&mut tables, Alias::new(&histogram(bits)?, log_alphabet)?)?;
            }
            Codes::Ranges(tables)
        };
        Ok(Self { codes, configs, clusters, copies })
    }
}

/// Which cluster each context is in.
pub(crate) fn read_clusters(bits: &mut Bits<'_>, clusters: &mut [u8]) -> Result<(), Error> {
    if bits.flag()? {
        let width = bits.read(2)?;
        for c in clusters.iter_mut() {
            *c = byte(bits.read(width)?);
        }
    } else {
        let to_front = bits.flag()?;
        let coding = Coding::nested(bits, 1, clusters.len() > 2)?;
        let mut numbers = Numbers::new(&coding, bits, 0)?;
        for c in clusters.iter_mut() {
            *c = u8::try_from(numbers.next(bits, 0)?).map_err(|_e| bad("too many clusters"))?;
        }
        numbers.end()?;
        if to_front {
            let mut order: [u8; 256] = std::array::from_fn(|i| u8::try_from(i).unwrap_or(0));
            for c in clusters.iter_mut() {
                if let Some(part) = order.get_mut(..=usize::from(*c)) {
                    part.rotate_right(1);
                }
                *c = at(&order, 0usize);
            }
        }
    }
    let mut seen = [false; 256];
    for &c in clusters.iter() {
        if let Some(slot) = seen.get_mut(usize::from(c)) {
            *slot = true;
        }
    }
    let used = seen.iter().take_while(|s| **s).count();
    if seen.iter().skip(used).any(|s| *s) {
        return Err(bad("a cluster without a context"));
    }
    Ok(())
}

/// Places near by, across and up, that the shortest distances of copies mean.
#[rustfmt::skip]
const NEAR: [(i8, i8); 120] = [
    (0,1),(1,0),(1,1),(-1,1),(0,2),(2,0),(1,2),(-1,2),(2,1),(-2,1),(2,2),(-2,2),(0,3),(3,0),(1,3),(-1,3),
    (3,1),(-3,1),(2,3),(-2,3),(3,2),(-3,2),(0,4),(4,0),(1,4),(-1,4),(4,1),(-4,1),(3,3),(-3,3),(2,4),(-2,4),
    (4,2),(-4,2),(0,5),(3,4),(-3,4),(4,3),(-4,3),(5,0),(1,5),(-1,5),(5,1),(-5,1),(2,5),(-2,5),(5,2),(-5,2),
    (4,4),(-4,4),(3,5),(-3,5),(5,3),(-5,3),(0,6),(6,0),(1,6),(-1,6),(6,1),(-6,1),(2,6),(-2,6),(6,2),(-6,2),
    (4,5),(-4,5),(5,4),(-5,4),(3,6),(-3,6),(6,3),(-6,3),(0,7),(7,0),(1,7),(-1,7),(5,5),(-5,5),(7,1),(-7,1),
    (4,6),(-4,6),(6,4),(-6,4),(2,7),(-2,7),(7,2),(-7,2),(3,7),(-3,7),(7,3),(-7,3),(5,6),(-5,6),(6,5),(-6,5),
    (8,0),(4,7),(-4,7),(7,4),(-7,4),(8,1),(8,2),(6,6),(-6,6),(8,3),(5,7),(-5,7),(7,5),(-7,5),(8,4),(6,7),
    (-6,7),(7,6),(-7,6),(8,5),(7,7),(-7,7),(8,6),(8,7),
];

/// The numbers of one stream. Each is worth a few units of work, which who asks for them pays.
#[derive(Debug)]
pub(crate) struct Numbers<'c> {
    coding: &'c Coding,
    state: u32,
    /// The last [`WINDOW`] numbers, kept only where there are copies.
    past: Vec<u32>,
    count: usize,
    copy_from: usize,
    copy_left: u32,
    /// Numbers in a row, for distances given as places near by; 0 for none.
    row: u32,
}

impl<'c> Numbers<'c> {
    pub(crate) fn new(coding: &'c Coding, bits: &mut Bits<'_>, row: u32) -> Result<Self, Error> {
        let state = if matches!(coding.codes, Codes::Ranges(_)) { bits.read(32)? } else { FINAL };
        Ok(Self { coding, state, past: Vec::new(), count: 0, copy_from: 0, copy_left: 0, row })
    }

    #[inline]
    fn token(&mut self, bits: &mut Bits<'_>, cluster: usize) -> Result<u32, Error> {
        /// What is said of a file where a context names a cluster that has no code.
        const NONE: Error = bad("a cluster there is none of");
        let table = match &self.coding.codes {
            Codes::Ranges(tables) => tables.get(cluster).ok_or(NONE)?,
            Codes::Prefix(codes) => return codes.get(cluster).ok_or(NONE)?.symbol(bits),
        };
        let place = self.state & RANGE.wrapping_sub(1);
        let which = place.wrapping_shr(table.log_entry);
        let place = place & 1u32.wrapping_shl(table.log_entry).wrapping_sub(1);
        let e = at(&table.entries, size(which));
        let (symbol, offset, much) = if place >= e.cutoff.into() {
            (e.other.into(), place.wrapping_add(e.offset.into()) & 0xffff, e.other_much)
        } else {
            (which, place, e.own_much)
        };
        let state = u32::from(much).wrapping_mul(self.state.wrapping_shr(LOG_RANGE));
        self.state = state.wrapping_add(offset);
        if self.state < 1 << 16 {
            self.state = self.state.wrapping_shl(16) | bits.read(16)?;
        }
        Ok(symbol)
    }

    fn keep(&mut self, v: u32) -> Result<(), Error> {
        if self.past.len() < WINDOW {
            push(&mut self.past, v)?;
        } else if let Some(slot) = self.past.get_mut(rem(self.count, WINDOW)) {
            *slot = v;
        }
        self.count = self.count.wrapping_add(1);
        Ok(())
    }

    fn copied(&mut self) -> Result<u32, Error> {
        let v = at(&self.past, rem(self.copy_from, WINDOW));
        self.copy_from = self.copy_from.wrapping_add(1);
        self.copy_left = self.copy_left.wrapping_sub(1);
        self.keep(v)?;
        Ok(v)
    }

    #[inline]
    pub(crate) fn next(&mut self, bits: &mut Bits<'_>, context: usize) -> Result<u32, Error> {
        let cluster = usize::from(at(&self.coding.clusters, context));
        if self.coding.copies.is_some() {
            return self.next_or_copy(bits, cluster);
        }
        let token = self.token(bits, cluster)?;
        at(&self.coding.configs, cluster).number(token, bits)
    }

    fn next_or_copy(&mut self, bits: &mut Bits<'_>, cluster: usize) -> Result<u32, Error> {
        if self.copy_left > 0 {
            return self.copied();
        }
        let coding = self.coding;
        let (from, least, lengths) = coding.copies.unwrap_or_default();
        let token = self.token(bits, cluster)?;
        let Some(token) = token.checked_sub(from) else {
            let v = at(&coding.configs, cluster).number(token, bits)?;
            self.keep(v)?;
            return Ok(v);
        };
        let length = lengths.number(token, bits)?;
        let length = length.checked_add(least).ok_or(bad("a copy too long"))?;
        let cluster = usize::from(coding.clusters.last().copied().unwrap_or(0));
        let token = self.token(bits, cluster)?;
        let distance = size(at(&coding.configs, cluster).number(token, bits)?);
        let distance = match (self.row, NEAR.get(distance)) {
            (0, _) => distance.saturating_add(1),
            (row, Some(&(x, y))) => {
                let far = i64::from(row).wrapping_mul(y.into()).wrapping_add(x.into());
                usize::try_from(far).unwrap_or(1).max(1)
            }
            (_, None) => distance.wrapping_sub(NEAR.len()).saturating_add(1),
        };
        self.copy_from = self.count.wrapping_sub(distance.min(self.count).min(WINDOW));
        self.copy_left = length;
        self.copied()
    }

    /// Whether all is as it should be at the end.
    pub(crate) fn end(&self) -> Result<(), Error> {
        if self.state == FINAL { Ok(()) } else { Err(bad("a stream that ends otherwise")) }
    }
}

/// An order of `all` things, of which the first `skip` stay where they are.
pub(crate) fn order(
    bits: &mut Bits<'_>,
    numbers: &mut Numbers<'_>,
    all: usize,
    skip: usize,
) -> Result<Vec<u32>, Error> {
    let context = |v: u32| size(32u32.wrapping_sub(v.leading_zeros()).min(7));
    let whole = u32::try_from(all).unwrap_or(u32::MAX);
    let moved = size(numbers.next(bits, context(whole))?);
    if moved > all.saturating_sub(skip) {
        return Err(bad("an order too long"));
    }
    // For each there is something to look up in a tree of counts.
    let width = bits_for(whole);
    bits.work.spend(long(all).saturating_mul(u64::from(width).saturating_add(4)))?;
    let mut left = Left::new(all, width)?;
    let mut order = many(all, 0u32)?;
    let mut last = 0;
    for (i, slot) in (0usize..usize::MAX).zip(&mut order) {
        let which = if i < skip || i >= skip.saturating_add(moved) {
            0
        } else {
            last = numbers.next(bits, context(last))?;
            last
        };
        *slot = left.take(which).ok_or(bad("an order's place"))?;
    }
    Ok(order)
}

/// Things not taken yet: a tree of how many there are in each half, quarter... of them all.
struct Left {
    counts: Vec<u32>,
    first: usize,
    width: u32,
}

impl Left {
    fn new(all: usize, width: u32) -> Result<Self, Error> {
        let first = 1usize.checked_shl(width).ok_or(Error::OutOfMemory)?;
        let mut counts = many(first.saturating_mul(2), 0u32)?;
        counts.iter_mut().skip(first).take(all).for_each(|slot| *slot = 1);
        for i in (1..first).rev() {
            let twice = i.saturating_mul(2);
            let sum = at(&counts, twice).wrapping_add(at(&counts, twice | 1));
            if let Some(slot) = counts.get_mut(i) {
                *slot = sum;
            }
        }
        Ok(Self { counts, first, width })
    }

    /// Takes the one that has `which` before it.
    fn take(&mut self, which: u32) -> Option<u32> {
        let mut which = which;
        if which >= at(&self.counts, 1usize) {
            return None;
        }
        let mut i = 1usize;
        for _ in 0..=self.width {
            if let Some(slot) = self.counts.get_mut(i) {
                *slot = slot.wrapping_sub(1);
            }
            if i >= self.first {
                break;
            }
            i = i.wrapping_mul(2);
            let before = at(&self.counts, i);
            if which >= before {
                which = which.wrapping_sub(before);
                i |= 1;
            }
        }
        u32::try_from(i.wrapping_sub(self.first)).ok()
    }
}
