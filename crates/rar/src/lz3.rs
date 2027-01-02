//! The packing of RAR 3 and 4: bytes and copies, or a model that predicts each byte, as the file changes. Written after
//! libarchive's `archive_read_support_format_rar.c`, by Andres Mejia, Tim Kientzle and others.

use crate::bits::{Bits, Codes, lengths};
use crate::filters::{Filter, How};
use crate::{Error, Meter};
use paranoid_inflate::crc32;
use paranoid_ppmd::{RarModel, RarRange, Settings};
use paranoid_window::Out;

/// How many symbols there are: bytes and lengths of copies; distances; the lowest bits of distances; lengths of copies from
/// where one of the last four was from.
const MAIN: usize = 299;
const FAR: usize = 60;
const LOW: usize = 17;
const AGAIN: usize = 28;
/// All of them.
const ALL: usize = MAIN + FAR + LOW + AGAIN;
/// Symbols that are no bytes: the end of a table or a file; a filter; the last copy again; the first of four distances; the
/// first of copies of two bytes; the first length.
const END: u16 = 256;
const FILTER: u16 = 257;
const LAST: u16 = 258;
const OLD: u16 = 259;
const SHORT: u16 = 263;
const COPY: u16 = 271;
/// How far back copies of two bytes are, and how many bits say more.
const SHORTS: [(usize, u32); 8] =
    [(0, 2), (4, 2), (8, 3), (16, 4), (32, 5), (64, 6), (128, 6), (192, 6)];
/// This one of the lowest bits of distances means that the last ones come again, and so often more.
const LOW_AGAIN: u16 = 16;
const LOW_TIMES: u8 = 15;
/// Units for a byte that is packed: each may be of several symbols. For the codes of a table. And for a symbol of a model,
/// besides what the model takes.
const BYTE_WORK: u64 = 40;
const TABLE_WORK: u64 = 12_000;
const SYMBOL_WORK: u64 = 4;
/// How much is made at once, and how much longer that may become by its last copy: the longest is 289 bytes.
const PIECE: usize = 1 << 16;
const OVER: usize = 400;

/// A program that changes the data, which a file brings along. Only those are known that RAR itself has.
#[derive(Debug, Clone, Copy)]
struct Program {
    what: Option<What>,
    /// How many bytes it was for when it was used last.
    len: usize,
}

#[derive(Debug, Clone, Copy)]
enum What {
    Steps,
    Calls(bool),
    Picture,
    Sound,
}

/// What one file leaves for the next one.
#[derive(Debug)]
pub(crate) struct State {
    main: Codes<MAIN>,
    far: Codes<FAR>,
    low: Codes<LOW>,
    again: Codes<AGAIN>,
    lengths: [u8; ALL],
    /// Where the last copies were from, the last one first.
    old: [usize; 4],
    len: usize,
    last_low: u32,
    low_times: u8,
    /// A table comes first.
    needs_table: bool,
    /// Bytes are predicted by the model, which may be there although they are not.
    is_model: bool,
    model: Option<RarModel>,
    /// The byte that says that something else than a byte follows, where the model is used.
    escape: u8,
    programs: Vec<Program>,
    program: usize,
}

/// Why symbols are not read any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// The file ends.
    End,
    /// Another table follows, or there is enough for now.
    Table,
    Enough,
}

impl State {
    pub(crate) const fn new() -> Self {
        Self {
            main: Codes::none(),
            far: Codes::none(),
            low: Codes::none(),
            again: Codes::none(),
            lengths: [0; ALL],
            old: [0; 4],
            len: 0,
            last_low: 0,
            low_times: 0,
            needs_table: true,
            is_model: false,
            model: None,
            escape: 2,
            programs: Vec::new(),
            program: 0,
        }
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
        meter.spend(data.len(), BYTE_WORK)?;
        let base = out.len();
        let end = base.saturating_add(size);
        let why = self.all(data, (base, end), out, filters, meter);
        match why {
            // (The mark of the end may be left out.)
            Err(why) if out.len() < end || why == Error::WorkLimit => Err(why),
            Err(_) => {
                self.needs_table = true;
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }

    fn all(
        &mut self,
        data: &[u8],
        (base, end): (usize, usize),
        out: &mut Out,
        filters: &mut Vec<Filter>,
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let mut bits = Bits::new(data);
        loop {
            if self.needs_table {
                self.table(&mut bits, meter)?;
            }
            let mut range = RarRange::new(bits.rest());
            loop {
                out.begin_block(PIECE.saturating_add(OVER).min(end.saturating_sub(out.len())))?;
                let before = out.len();
                let enough = before.saturating_add(PIECE);
                let stop = if self.is_model {
                    self.predicted(&mut range, (base, enough), out, filters, meter)?
                } else {
                    self.symbols(&mut bits, (base, enough), out, filters)?
                };
                meter.spend_made(out.len().saturating_sub(before))?;
                let is_short = range.read() > bits.rest().len();
                if if self.is_model { is_short } else { bits.is_over() } {
                    return Err(Error::Damaged("packed data ends too early"));
                }
                match stop {
                    Stop::End => return Ok(()),
                    Stop::Table => break,
                    Stop::Enough => {}
                }
            }
            if self.is_model {
                bits.align();
                bits.skip_bytes(range.read());
            }
            self.needs_table = true;
        }
    }

    /// Reads which of the two ways follows, and its table or its model.
    fn table(&mut self, bits: &mut Bits<'_>, meter: &mut Meter) -> Result<(), Error> {
        bits.align();
        self.is_model = bits.take(1) == 1;
        if !self.is_model {
            meter.spend(1, TABLE_WORK)?;
            if bits.take(1) == 0 {
                self.lengths = [0; ALL];
            }
            lengths(bits, &mut self.lengths, true)?;
            let (main, rest) = self.lengths.split_at_checked(MAIN).unwrap_or_default();
            let (far, rest) = rest.split_at_checked(FAR).unwrap_or_default();
            let (low, again) = rest.split_at_checked(LOW).unwrap_or_default();
            self.main.set(main)?;
            self.far.set(far)?;
            self.low.set(low)?;
            self.again.set(again)?;
            self.needs_table = false;
            return Ok(());
        }
        let [flags, ..] = bits.take(7).to_le_bytes();
        let is_new = flags & 0x20 != 0;
        // (In megabytes.)
        let memory = if is_new { bits.take(8).wrapping_add(1) } else { 0 };
        // (Else it is as before, also in a new model.)
        if flags & 0x40 != 0 {
            self.escape = bits.take(8).to_le_bytes()[0];
        }
        if is_new {
            let order = (flags & 0x1F).wrapping_add(1);
            let more = order.saturating_sub(16);
            let order = if more > 0 { more.wrapping_mul(3).wrapping_add(16) } else { order };
            // (The one before is given back first.)
            self.model = None;
            let settings = Settings { order, memory: memory.wrapping_mul(1 << 20) };
            self.model = Some(RarModel::new(settings, meter.left())?);
        } else if self.model.is_none() {
            return Err(Error::Damaged("a model that is not there"));
        }
        self.needs_table = false;
        Ok(())
    }

    /// Until the table or the file ends, or enough is there.
    fn symbols(
        &mut self,
        bits: &mut Bits<'_>,
        (base, enough): (usize, usize),
        out: &mut Out,
        filters: &mut Vec<Filter>,
    ) -> Result<Stop, Error> {
        while out.len() < enough {
            let symbol = self.main.read(bits)?;
            if let Ok(byte) = u8::try_from(symbol) {
                out.push_byte(byte)?;
                continue;
            }
            match symbol {
                END => {
                    if bits.take(1) == 1 {
                        return Ok(Stop::Table);
                    }
                    self.needs_table = bits.take(1) == 1;
                    return Ok(Stop::End);
                }
                FILTER => {
                    let bad = Error::Damaged("packed data ends too early");
                    self.filter(base, out.len(), filters, || {
                        let own = bits.take(8).to_le_bytes()[0];
                        if bits.is_over() { Err(bad) } else { Ok(own) }
                    })?;
                    continue;
                }
                LAST => {}
                OLD..SHORT => {
                    let [a, b, c, d] = self.old;
                    self.old = match symbol {
                        OLD => [a, b, c, d],
                        260 => [b, a, c, d],
                        261 => [c, a, b, d],
                        _ => [d, a, b, c],
                    };
                    let slot = self.again.read(bits)?;
                    self.len = length(bits, slot.into()).wrapping_add(2);
                }
                SHORT..COPY => {
                    let at = usize::from(symbol.wrapping_sub(SHORT));
                    let (first, count) = SHORTS.get(at).copied().unwrap_or_default();
                    let more = usize::try_from(bits.take(count)).unwrap_or(0);
                    self.put_far(first.wrapping_add(more).wrapping_add(1));
                    self.len = 2;
                }
                _ => {
                    let len = length(bits, symbol.wrapping_sub(COPY).into()).wrapping_add(3);
                    let far = self.distance(bits)?;
                    // (From far away, short copies are not worth it.)
                    let more =
                        usize::from(far >= 0x2000).wrapping_add(usize::from(far >= 0x4_0000));
                    self.len = len.wrapping_add(more);
                    self.put_far(far);
                }
            }
            if self.len > 0 {
                let [far, ..] = self.old;
                out.copy(far, self.len)?;
            }
        }
        Ok(Stop::Enough)
    }

    fn put_far(&mut self, far: usize) {
        let [a, b, c, _] = self.old;
        self.old = [far, a, b, c];
    }

    fn distance(&mut self, bits: &mut Bits<'_>) -> Result<usize, Error> {
        let slot = u32::from(self.far.read(bits)?);
        // Twice as far with each second slot, until 2^18; then in steps of 2^16, and from 2^20 on of 2^18.
        let (first, count) = match slot {
            0..4 => (slot, 0),
            4..36 => {
                let count = (slot / 2).wrapping_sub(1);
                ((2 | slot & 1).wrapping_shl(count), count)
            }
            36..48 => (slot.wrapping_sub(32).wrapping_shl(16), 16),
            _ => (slot.wrapping_sub(44).wrapping_shl(18), 18),
        };
        let more = if count < 4 {
            bits.take(count)
        } else {
            let high = bits.take(count.wrapping_sub(4)).wrapping_mul(16);
            if self.low_times > 0 {
                self.low_times = self.low_times.wrapping_sub(1);
            } else {
                let low = self.low.read(bits)?;
                if low == LOW_AGAIN {
                    self.low_times = LOW_TIMES;
                } else {
                    self.last_low = low.into();
                }
            }
            high | self.last_low
        };
        Ok(usize::try_from(first.wrapping_add(more).wrapping_add(1)).unwrap_or(usize::MAX))
    }

    /// As [`State::symbols`], where the model is used.
    fn predicted(
        &mut self,
        range: &mut RarRange<'_>,
        (base, enough): (usize, usize),
        out: &mut Out,
        filters: &mut Vec<Filter>,
        meter: &mut Meter,
    ) -> Result<Stop, Error> {
        let Some(mut model) = self.model.take() else {
            return Err(Error::Damaged("a model that is not there"));
        };
        let made = self.by_model(&mut model, range, (base, enough), out, filters, meter);
        self.model = Some(model);
        made
    }

    fn by_model(
        &mut self,
        model: &mut RarModel,
        range: &mut RarRange<'_>,
        (base, enough): (usize, usize),
        out: &mut Out,
        filters: &mut Vec<Filter>,
        meter: &mut Meter,
    ) -> Result<Stop, Error> {
        let mut next = || {
            let own = model.byte(range)?;
            meter.spend_units(model.take_work().saturating_add(SYMBOL_WORK))?;
            Ok::<u8, Error>(own)
        };
        while out.len() < enough {
            let byte = next()?;
            if byte != self.escape {
                out.push_byte(byte)?;
                continue;
            }
            match next()? {
                0 => return Ok(Stop::Table),
                2 => {
                    self.needs_table = true;
                    return Ok(Stop::End);
                }
                3 => self.filter(base, out.len(), filters, &mut next)?,
                4 => {
                    let (a, b, c, len) = (next()?, next()?, next()?, next()?);
                    let far = usize::try_from(u32::from_be_bytes([0, a, b, c])).unwrap_or(0);
                    out.copy(far.wrapping_add(2), usize::from(len).wrapping_add(32))?;
                }
                5 => out.copy(1, usize::from(next()?).wrapping_add(4))?,
                _ => out.push_byte(byte)?,
            }
        }
        Ok(Stop::Enough)
    }

    /// Reads what is to be done to a piece of the data, and perhaps the program for that; `at` is where the data is now.
    fn filter(
        &mut self,
        base: usize,
        at: usize,
        filters: &mut Vec<Filter>,
        mut next: impl FnMut() -> Result<u8, Error>,
    ) -> Result<(), Error> {
        let bad = Error::Damaged("a filter");
        let flags = next()?;
        let len = match flags & 7 {
            6 => usize::from(next()?).wrapping_add(7),
            7 => u16::from_be_bytes([next()?, next()?]).into(),
            own => usize::from(own).wrapping_add(1),
        };
        let mut code = Vec::new();
        code.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
        for _ in 0..len {
            code.push(next()?);
        }
        let mut bits = Bits::new(&code);
        if flags & 0x80 != 0 {
            let own = number(&mut bits);
            if own == 0 {
                self.programs.clear();
            }
            self.program = own.saturating_sub(1);
        }
        let before = self.programs.get(self.program).copied();
        if before.is_none() && self.program != self.programs.len() {
            return Err(bad);
        }
        let more = if flags & 0x40 != 0 { 258 } else { 0 };
        let from = at.saturating_add(number(&mut bits)).saturating_add(more);
        let len =
            if flags & 0x20 != 0 { number(&mut bits) } else { before.map_or(0, |own| own.len) };
        // Numbers for the program: the first two are of use for those that are known, and the fifth is the length.
        let mut numbers = [0, 0, 0, 0, len, 0, 0];
        if flags & 0x10 != 0 {
            let which = bits.take(7);
            for (to, at) in numbers.iter_mut().zip(0..u32::MAX) {
                if which.wrapping_shr(at) & 1 != 0 {
                    *to = number(&mut bits);
                }
            }
        }
        let mut program = match before {
            Some(own) => own,
            None => Program { what: program(&mut bits)?, len },
        };
        program.len = len;
        if let Some(own) = self.programs.get_mut(self.program) {
            *own = program;
        } else {
            self.programs.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.programs.push(program);
        }
        // (Data for the program may follow, which those that are known do not use.)
        if bits.is_over() {
            return Err(bad);
        }
        let [lots, first, _, _, own, ..] = numbers;
        let what = program.what.filter(|_| own == len);
        let how = match what.ok_or(Error::Unsupported("a filter that is not known"))? {
            What::Steps => How::Steps(lots),
            What::Calls(jumps) => How::Calls { jumps, wraps: false },
            What::Picture => How::Picture { width: lots, first },
            What::Sound => How::Sound(lots),
        };
        filters.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        filters.push(Filter { from, len, base, how });
        Ok(())
    }
}

/// The program that a filter brings along, which is known by its size and its checksum (after libarchive).
fn program(bits: &mut Bits<'_>) -> Result<Option<What>, Error> {
    /// The longest program.
    const LONGEST: usize = 1 << 16;
    let len = number(bits);
    if len == 0 || len > LONGEST {
        return Err(Error::Damaged("a filter"));
    }
    let mut code = Vec::new();
    code.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    for _ in 0..len {
        if bits.is_over() {
            return Err(Error::Damaged("a filter"));
        }
        code.push(bits.take(8).to_le_bytes()[0]);
    }
    Ok(match (len, crc32(&[&code])) {
        (0x1D, 0x0E06_077D) => Some(What::Steps),
        (0x35, 0xAD57_6887) => Some(What::Calls(false)),
        (0x39, 0x3CD7_E57E) => Some(What::Calls(true)),
        (0x95, 0x1C2C_5DC8) => Some(What::Picture),
        (0xD8, 0xBC85_E701) => Some(What::Sound),
        _ => None,
    })
}

/// A number of a filter, in one of four sizes.
fn number(bits: &mut Bits<'_>) -> usize {
    let own = match bits.take(2) {
        0 => bits.take(4),
        1 => match bits.take(8) {
            // (Small ones below zero.)
            own @ 0..16 => 0xFFFF_FF00 | own.wrapping_mul(16) | bits.take(4),
            own => own,
        },
        2 => bits.take(16),
        _ => bits.take(32),
    };
    usize::try_from(own).unwrap_or(usize::MAX)
}

/// The length of a copy, without what is added to all.
fn length(bits: &mut Bits<'_>, slot: u32) -> usize {
    let own = if slot < 8 {
        slot
    } else {
        // (5 bits at most.)
        let count = (slot / 4).wrapping_sub(1);
        (4 | slot & 3).wrapping_shl(count) | bits.take(count)
    };
    usize::try_from(own).unwrap_or(0)
}
