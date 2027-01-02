//! One block: codes, a list of bytes of which the last one used is the first, and the sorting of Burrows and Wheeler undone.

use crate::bits::Bits;
use crate::codes::Codes;
use crate::{Error, Meter};
use paranoid_window::Out;

/// The most tables of codes.
const MOST_TABLES: usize = 6;
/// How many symbols are read by one table, before the next is chosen.
const GROUP: usize = 50;
/// How many bytes are written before more room is made.
const PIECE: usize = 1 << 16;
/// How many equal bytes there are before the number of more.
const RUN: u32 = 4;

/// Units for a block, however small; for a step of a length of a code, and for a table.
const BLOCK_WORK: u64 = 2000;
const STEP_WORK: u64 = 3;
const TABLE_WORK: u64 = 12_000;
/// Units for a choice of a table, and for a symbol; for each place that a byte moves in the list, and for what a run fills in.
const CHOICE_WORK: u64 = 12;
const SYMBOL_WORK: u64 = 14;
const MOVE_WORK: u64 = 1;
const FILL_WORK: u64 = 1;
/// Units for each byte of a block to be put back to its place, and for each that is written.
const SORT_WORK: u64 = 14;
const OUT_WORK: u64 = 2;

/// The tables, before one is chosen.
const FIRST: [u8; MOST_TABLES] = [0, 1, 2, 3, 4, 5];

/// What is used for block after block.
#[derive(Debug)]
pub(crate) struct Tables {
    codes: [Codes; MOST_TABLES],
    /// Each byte as it was sorted; and, from the eighth bit on, the place of the one that comes after it.
    sorted: Vec<u32>,
}

#[expect(
    clippy::large_stack_arrays,
    reason = "17 KB, made once for a file, and never in a thread's deeper calls"
)]
impl Tables {
    pub(crate) const fn new() -> Self {
        Self { codes: [Codes::NONE; MOST_TABLES], sorted: Vec::new() }
    }
}

/// Moves what is at `at` to the front; None if there is nothing.
#[inline]
fn to_front(list: &mut [u8], at: usize) -> Option<u8> {
    let mut own = *list.get(at)?;
    for to in list.iter_mut().take(at.wrapping_add(1)) {
        std::mem::swap(to, &mut own);
    }
    list.first().copied()
}

/// Reads a block, and writes what it unpacks to. `most` is how long it may be before runs are written out.
pub(crate) fn read(
    bits: &mut Bits<'_>,
    tables: &mut Tables,
    most: usize,
    out: &mut Out,
    meter: &mut Meter,
) -> Result<(), Error> {
    meter.spend(1, BLOCK_WORK)?;
    if bits.take(1) != 0 {
        return Err(Error::Unsupported("a block that was mixed, as bzip2 did before 0.9.5"));
    }
    let origin = bits.take(24);
    // Which bytes there are: of 16 parts, which have any; and of these, which.
    let (mut list, mut used) = ([0u8; 256], 0usize);
    let parts = bits.take(16);
    for part in 0..16u8 {
        if parts.wrapping_shr(15u32.wrapping_sub(part.into())) % 2 == 0 {
            continue;
        }
        let own = bits.take(16);
        for low in 0..16u8 {
            if own.wrapping_shr(15u32.wrapping_sub(low.into())) % 2 == 1 {
                if let Some(to) = list.get_mut(used) {
                    *to = part.wrapping_mul(16) | low;
                }
                used = used.wrapping_add(1);
            }
        }
    }
    let bad = Error::Damaged("the head of a block");
    let count = usize::try_from(bits.take(3)).unwrap_or(0);
    let groups = bits.take(15);
    bits.check()?;
    if used == 0 || !(2..=MOST_TABLES).contains(&count) || groups == 0 {
        return Err(bad);
    }
    // The choices are looked through to find what comes behind them, and then read again, one for each group.
    let begin = bits.clone();
    let mut choices = Choices { bits: bits.clone(), list: FIRST, count };
    for _ in 0..groups {
        meter.spend(1, CHOICE_WORK)?;
        choices.next()?;
    }
    std::mem::swap(bits, &mut choices.bits);
    choices = Choices { bits: begin, list: FIRST, count };
    for codes in tables.codes.iter_mut().take(count) {
        let mut steps = 0;
        meter.spend(1, TABLE_WORK)?;
        codes.read(bits, used.wrapping_add(2), &mut steps)?;
        meter.spend(steps, STEP_WORK)?;
    }
    let bytes = Bytes { list, used, run: 0, worth: 1 };
    let counts = symbols(bits, tables, (choices, groups), bytes, most, meter)?;
    write(&mut tables.sorted, &counts, origin, out, meter)
}

/// Which table of codes is next: a place in a list, in ones that end with a zero.
struct Choices<'a> {
    bits: Bits<'a>,
    list: [u8; MOST_TABLES],
    count: usize,
}

impl Choices<'_> {
    fn next(&mut self) -> Result<usize, Error> {
        let ones = self.bits.peek().leading_ones();
        let at = usize::try_from(ones).unwrap_or(usize::MAX);
        if at >= self.count {
            return Err(Error::Damaged("the choice of a table"));
        }
        self.bits.skip(ones.wrapping_add(1));
        self.bits.check()?;
        to_front(&mut self.list, at).map(usize::from).ok_or(Error::Damaged("the choice of a table"))
    }
}

/// The bytes that there are, the last one used first, and how often it is to be repeated.
struct Bytes {
    list: [u8; 256],
    used: usize,
    /// How often.
    run: usize,
    /// What the next symbol for a run is worth.
    worth: usize,
}

/// Reads all symbols, and keeps what they say in `tables.sorted`: how often each byte is there.
fn symbols(
    bits: &mut Bits<'_>,
    tables: &mut Tables,
    (mut choices, groups): (Choices<'_>, u32),
    mut bytes: Bytes,
    most: usize,
    meter: &mut Meter,
) -> Result<[u32; 256], Error> {
    let Tables { codes, sorted } = tables;
    sorted.clear();
    sorted.try_reserve_exact(most).map_err(|_e| Error::OutOfMemory)?;
    let mut counts = [0u32; 256];
    let end = bytes.used.wrapping_add(1);
    for _ in 0..groups {
        meter.spend(GROUP, SYMBOL_WORK)?;
        let codes = codes.get(choices.next()?).ok_or(Error::Damaged("the choice of a table"))?;
        // (What the group costs more than its symbols is known behind it, and is never much.)
        let mut moved = 0usize;
        for _ in 0..GROUP {
            let symbol = usize::from(codes.next(bits)?);
            if symbol < 2 {
                // A run, in digits worth 1, 2, 4 …, of which each is there once or twice.
                bytes.run =
                    bytes.run.saturating_add(bytes.worth.saturating_mul(symbol.wrapping_add(1)));
                bytes.worth = bytes.worth.saturating_mul(2);
                continue;
            }
            if bytes.run > 0 {
                let run = std::mem::take(&mut bytes.run);
                bytes.worth = 1;
                if run > most.saturating_sub(sorted.len()) {
                    return Err(Error::Damaged("a block that is too long"));
                }
                meter.spend(run, FILL_WORK)?;
                let byte = bytes.list.first().copied().unwrap_or(0);
                sorted.resize(sorted.len().saturating_add(run), byte.into());
                if let Some(count) = counts.get_mut(usize::from(byte)) {
                    *count = count.saturating_add(u32::try_from(run).unwrap_or(u32::MAX));
                }
            }
            if symbol == end {
                bits.check()?;
                return Ok(counts);
            }
            if sorted.len() >= most {
                return Err(Error::Damaged("a block that is too long"));
            }
            let at = symbol.wrapping_sub(1);
            moved = moved.saturating_add(at);
            let byte =
                to_front(&mut bytes.list, at).ok_or(Error::Damaged("a code that is none"))?;
            sorted.push(byte.into());
            if let Some(count) = counts.get_mut(usize::from(byte)) {
                *count = count.saturating_add(1);
            }
        }
        meter.spend(moved, MOVE_WORK)?;
        bits.check()?;
    }
    Err(Error::Damaged("a block without an end"))
}

/// Undoes the sorting (2.2.1.2), and writes the bytes, and the runs that are told by a number (2.2.1.1).
fn write(
    sorted: &mut [u32],
    counts: &[u32; 256],
    origin: u32,
    out: &mut Out,
    meter: &mut Meter,
) -> Result<(), Error> {
    meter.spend(sorted.len(), SORT_WORK)?;
    // Where the first of each byte is, when they are in order.
    let (mut places, mut before) = ([0u32; 256], 0u32);
    for (to, count) in places.iter_mut().zip(counts) {
        *to = before;
        before = before.saturating_add(*count);
    }
    // (At most 900 000 places: 20 bits, above the 8 of the byte.)
    for at in 0..sorted.len() {
        let byte = sorted.get(at).map_or(0, |own| own % 256);
        let Some(place) = usize::try_from(byte).ok().and_then(|byte| places.get_mut(byte)) else {
            continue;
        };
        if let Some(to) = usize::try_from(*place).ok().and_then(|place| sorted.get_mut(place)) {
            *to |= u32::try_from(at).unwrap_or(0).wrapping_shl(8);
        }
        *place = place.wrapping_add(1);
    }
    let find = |at: u32| usize::try_from(at).ok().and_then(|at| sorted.get(at)).copied();
    let mut at = find(origin).ok_or(Error::Damaged("where a block begins"))?.wrapping_shr(8);
    // The last byte, as a number that no byte is at first; and how often it came.
    let (mut last, mut same) = (u32::MAX, 0u32);
    let mut left = sorted.len();
    while left > 0 {
        let before = out.len();
        out.begin_piece(PIECE, usize::MAX)?;
        while left > 0 && !out.is_enough() {
            let entry = find(at).unwrap_or(0);
            at = entry.wrapping_shr(8);
            left = left.wrapping_sub(1);
            let [byte, ..] = entry.to_le_bytes();
            if same == RUN {
                out.fill(last.to_le_bytes()[0], byte.into())?;
                (last, same) = (u32::MAX, 0);
                continue;
            }
            same = if last == byte.into() { same.wrapping_add(1) } else { 1 };
            last = byte.into();
            out.push_byte(byte)?;
        }
        meter.spend(out.len().saturating_sub(before), OUT_WORK)?;
    }
    Ok(())
}
