//! The packing of RAR 5 to 7: bytes, and copies of what came before, in blocks that have their own codes.

use crate::bits::{Bits, Codes, lengths};
use crate::filters::{Filter, How};
use crate::{Error, Meter};
use paranoid_window::Out;

/// How many symbols there are: bytes and lengths of copies; distances; the lowest bits of distances; lengths of copies from
/// where one of the last four was from.
const MAIN: usize = 306;
const FAR: usize = 64;
const LOW: usize = 16;
const AGAIN: usize = 44;
/// All of them.
const ALL: usize = MAIN + FAR + LOW + AGAIN;
/// Symbols that are no bytes: a filter; the last copy again; the first of four distances; the first length.
const FILTER: u16 = 256;
const LAST: u16 = 257;
const OLD: u16 = 258;
const COPY: u16 = 262;
/// What the sum of a block's head is, with the sum itself.
const SUM: u8 = 0x5A;
/// Units for a byte that is packed: each may be of several symbols. And for the codes of a block.
const BYTE_WORK: u64 = 40;
const TABLE_WORK: u64 = 12_000;
/// How much is made at once, and how much longer that may become by its last copy: the longest is 4,100 bytes.
const PIECE: usize = 1 << 16;
const OVER: usize = 4_200;

/// What one file leaves for the next one.
#[derive(Debug)]
pub(crate) struct State {
    main: Codes<MAIN>,
    far: Codes<FAR>,
    low: Codes<LOW>,
    again: Codes<AGAIN>,
    /// Where the last copies were from, the last one first.
    old: [usize; 4],
    len: usize,
}

impl State {
    pub(crate) const fn new() -> Self {
        Self {
            main: Codes::none(),
            far: Codes::none(),
            low: Codes::none(),
            again: Codes::none(),
            old: [0; 4],
            len: 0,
        }
    }

    fn tables(&mut self, bits: &mut Bits<'_>, meter: &mut Meter) -> Result<(), Error> {
        meter.spend(1, TABLE_WORK)?;
        let mut all = [0; ALL];
        lengths(bits, &mut all, false)?;
        let (main, rest) = all.split_at_checked(MAIN).unwrap_or_default();
        let (far, rest) = rest.split_at_checked(FAR).unwrap_or_default();
        let (low, again) = rest.split_at_checked(LOW).unwrap_or_default();
        self.main.set(main)?;
        self.far.set(far)?;
        self.low.set(low)?;
        self.again.set(again)
    }

    /// Unpacks a file of `size` bytes, and adds its filters to `filters`.
    pub(crate) fn unpack(
        &mut self,
        data: &[u8],
        size: usize,
        out: &mut Out,
        filters: &mut Vec<Filter>,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let end = out.len().saturating_add(size);
        let base = out.len();
        let mut rest = data;
        loop {
            let (&[flags, sum, a, b, c], _) =
                rest.split_first_chunk().ok_or(Error::Damaged("packed data ends too early"))?;
            // The size takes one to three bytes.
            let (size, head) = match flags.wrapping_shr(3) & 3 {
                0 => ([a, 0, 0], 3),
                1 => ([a, b, 0], 4),
                2 => ([a, b, c], 5),
                _ => return Err(Error::Damaged("the head of a block")),
            };
            let [low, middle, high] = size;
            if SUM ^ flags ^ low ^ middle ^ high != sum {
                return Err(Error::Damaged("the head of a block"));
            }
            let size = usize::try_from(u32::from_le_bytes([low, middle, high, 0])).unwrap_or(0);
            let (own, after) = rest
                .get(head..)
                .and_then(|rest| rest.split_at_checked(size))
                .ok_or(Error::Damaged("packed data ends too early"))?;
            rest = after;
            meter.spend(own.len().saturating_add(1), BYTE_WORK)?;
            // Of the last byte only so many bits are of use.
            let used = size.saturating_sub(1).saturating_mul(8);
            let used = used.saturating_add(usize::from(flags & 7)).saturating_add(1);
            let mut bits = Bits::new(own);
            if flags & 0x80 != 0 {
                self.tables(&mut bits, meter)?;
            }
            while size > 0 && bits.at() < used {
                let left = end.saturating_sub(out.len());
                out.begin_block(PIECE.saturating_add(OVER).min(left))?;
                let enough = out.len().saturating_add(PIECE);
                let before = out.len();
                let made = self.symbols(&mut bits, used, (base, enough), out, filters);
                meter.spend_made(out.len().saturating_sub(before))?;
                made?;
            }
            if flags & 0x40 != 0 {
                return Ok(());
            }
        }
    }

    /// Until the block ends, or enough is there.
    fn symbols(
        &mut self,
        bits: &mut Bits<'_>,
        used: usize,
        (base, enough): (usize, usize),
        out: &mut Out,
        filters: &mut Vec<Filter>,
    ) -> Result<(), Error> {
        while bits.at() < used && out.len() < enough {
            let symbol = self.main.read(bits)?;
            if let Ok(byte) = u8::try_from(symbol) {
                out.push_byte(byte)?;
                continue;
            }
            match symbol {
                FILTER => {
                    let filter = filter(bits, base, out.len())?;
                    filters.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                    filters.push(filter);
                    continue;
                }
                LAST => {}
                OLD..COPY => {
                    let [a, b, c, d] = self.old;
                    self.old = match symbol {
                        OLD => [a, b, c, d],
                        259 => [b, a, c, d],
                        260 => [c, a, b, d],
                        _ => [d, a, b, c],
                    };
                    let slot = self.again.read(bits)?;
                    self.len = length(bits, slot.into());
                }
                _ => {
                    let len = length(bits, symbol.wrapping_sub(COPY).into());
                    let far = self.distance(bits)?;
                    // (From far away, short copies are not worth it.)
                    let more = usize::from(far > 0x100)
                        .wrapping_add(usize::from(far > 0x2000))
                        .wrapping_add(usize::from(far > 0x4_0000));
                    self.len = len.wrapping_add(more);
                    let [a, b, c, _] = self.old;
                    self.old = [far, a, b, c];
                }
            }
            // (The last copy again, when there was none, is nothing.)
            if self.len > 0 {
                let [far, ..] = self.old;
                out.copy(far, self.len)?;
            }
        }
        Ok(())
    }

    #[inline]
    fn distance(&self, bits: &mut Bits<'_>) -> Result<usize, Error> {
        let slot = u32::from(self.far.read(bits)?);
        if slot < 4 {
            return Ok(usize::try_from(slot).unwrap_or(0).wrapping_add(1));
        }
        // (30 bits at most.)
        let count = (slot / 2).wrapping_sub(1);
        let first = u64::from(2 | slot & 1).wrapping_shl(count);
        let more = if count < 4 {
            bits.take(count)
        } else {
            let high = bits.take(count.wrapping_sub(4)).wrapping_mul(16);
            high | u32::from(self.low.read(bits)?)
        };
        let far = first.wrapping_add(more.into()).wrapping_add(1);
        Ok(usize::try_from(far).unwrap_or(usize::MAX))
    }
}

/// The length of a copy.
#[inline]
fn length(bits: &mut Bits<'_>, slot: u32) -> usize {
    let own = if slot < 8 {
        slot
    } else {
        // (9 bits at most.)
        let count = (slot / 4).wrapping_sub(1);
        (4 | slot & 3).wrapping_shl(count) | bits.take(count)
    };
    usize::try_from(own).unwrap_or(0).wrapping_add(2)
}

/// A number of one to four bytes, the lowest first.
fn number(bits: &mut Bits<'_>) -> usize {
    let count = bits.take(2);
    let mut out = [0; 4];
    for (to, at) in out.iter_mut().zip(0..u32::MAX) {
        if at <= count {
            *to = bits.take(8).to_le_bytes()[0];
        }
    }
    usize::try_from(u32::from_le_bytes(out)).unwrap_or(usize::MAX)
}

/// The most and the fewest bytes that a filter changes.
const MOST: usize = 1 << 22;
const FEWEST: usize = 4;

fn filter(bits: &mut Bits<'_>, base: usize, at: usize) -> Result<Filter, Error> {
    let (from, len) = (number(bits), number(bits));
    let how = match bits.take(3) {
        0 => How::Steps(usize::try_from(bits.take(5)).unwrap_or(0).wrapping_add(1)),
        1 => How::Calls { jumps: false, wraps: true },
        2 => How::Calls { jumps: true, wraps: true },
        3 => How::Arm,
        _ => return Err(Error::Unsupported("a filter that is not known")),
    };
    if !(FEWEST..=MOST).contains(&len) {
        return Err(Error::Damaged("a filter"));
    }
    Ok(Filter { from: at.saturating_add(from), len, base, how })
}
