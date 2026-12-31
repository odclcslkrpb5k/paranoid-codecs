//! The tables that say where the samples of a track lie and when they are shown, looked up as they lie in the file.
//!
//! No record is made for each sample: a film of three hours has hundreds of thousands, and a table can say that there are
//! four thousand million without a byte for each. Every so many entries a mark says how far the ones before it go.

use crate::Error;
use crate::boxes::{Span, eight, four, two};

/// Entries from one mark to the next: a lookup reads so many at the most, and marks take an eighth of the memory of most of the
/// tables they are of, or as much as the narrowest. (A player looks up hundreds of samples for each picture that it shows: with 64
/// that took a tenth of the time that there is for one.)
const APART: usize = 16;

/// A table: entries of so many numbers of four bytes.
#[derive(Debug, Clone, Copy, Default)]
struct Table {
    span: Span,
    count: usize,
    width: usize,
}

impl Table {
    /// The table in a box, after its version and what else comes before the count of its entries. One that says it has more
    /// than there are has those.
    fn new(data: &[u8], span: Span, before: usize, width: usize) -> Option<Self> {
        let said = usize::try_from(four(span.of(data), before)?).ok()?;
        let span = span.past(before.checked_add(4)?)?;
        let there = span.to.saturating_sub(span.from).checked_div(width)?;
        Some(Self { span, count: said.min(there), width })
    }

    fn entry(self, data: &[u8], number: usize) -> Option<&[u8]> {
        let from = number.checked_mul(self.width)?;
        self.span.of(data).get(from..from.checked_add(self.width)?)
    }

    fn number(self, data: &[u8], number: usize, part: usize) -> u32 {
        self.entry(data, number).and_then(|own| four(own, part)).unwrap_or(0)
    }
}

/// What the entries of a table are, each for some samples that follow each other.
#[derive(Debug, Clone, Copy)]
enum Of {
    /// `stts`: how many, and how long each is.
    Times,
    /// `ctts`: how many, and how much later than decoded they are shown.
    Shifts,
    /// `stsc`: the first chunk, and how many samples each has, up to the next entry's or the last of so many.
    Chunks(u64),
    /// `sbgp`: how many, and which group they are of, or 0. In place of a time it counts the samples up to the last that is of one.
    Groups,
}

/// An entry of a table: which samples it is for, and their first time.
#[derive(Debug, Clone, Copy, Default)]
struct Run {
    entry: usize,
    first: u64,
    count: u64,
    time: i64,
}

#[derive(Debug)]
struct Runs {
    table: Table,
    of: Of,
    /// For each [`APART`]th entry its first sample and its first time.
    marks: Vec<(u64, i64)>,
    /// How many samples it is for, and when they end.
    end: (u64, i64),
}

impl Runs {
    fn new(data: &[u8], table: Table, of: Of) -> Result<Self, Error> {
        let mut own = Self { table, of, marks: Vec::new(), end: (0, 0) };
        let marks = table.count.div_ceil(APART);
        own.marks.try_reserve_exact(marks).map_err(|_unavailable| Error::OutOfMemory)?;
        for entry in 0..table.count {
            if entry.is_multiple_of(APART) && own.marks.len() < marks {
                own.marks.push(own.end);
            }
            own.end = own.after(data, entry, own.end);
        }
        Ok(own)
    }

    /// How many samples an entry is for.
    fn count(&self, data: &[u8], entry: usize) -> u64 {
        let first = self.table.number(data, entry, 0);
        let Of::Chunks(all) = self.of else { return first.into() };
        let next = entry.checked_add(1).filter(|next| *next < self.table.count);
        let past =
            next.map_or(all.saturating_add(1), |next| self.table.number(data, next, 0).into());
        let chunks = past.min(all.saturating_add(1)).saturating_sub(first.into());
        chunks.saturating_mul(self.table.number(data, entry, 4).into())
    }

    /// Where the entry after this one begins, which begins at `from`.
    fn after(&self, data: &[u8], entry: usize, from: (u64, i64)) -> (u64, i64) {
        let count = self.count(data, entry);
        if matches!(self.of, Of::Groups) {
            let to = from.0.saturating_add(count);
            let is_of_one = count > 0 && self.table.number(data, entry, 4) > 0;
            return (to, if is_of_one { i64::try_from(to).unwrap_or(i64::MAX) } else { from.1 });
        }
        let each = match self.of {
            Of::Times => self.table.number(data, entry, 4),
            Of::Shifts | Of::Chunks(_) | Of::Groups => 0,
        };
        let long = i64::try_from(count).unwrap_or(i64::MAX).saturating_mul(each.into());
        (from.0.saturating_add(count), from.1.saturating_add(long))
    }

    /// The last entry that begins as `is_by` says, and is for any samples.
    fn find(&self, data: &[u8], is_by: impl Fn(&(u64, i64)) -> bool) -> Option<Run> {
        // (Marks before which there are none but empty entries lead to no run: so the search goes back by one more.)
        let mark = self.marks.partition_point(&is_by).checked_sub(1)?;
        let mut found = None;
        for mark in [Some(mark), mark.checked_sub(1)].into_iter().flatten() {
            let mut from = *self.marks.get(mark)?;
            let entry = mark.saturating_mul(APART);
            for entry in entry..entry.saturating_add(APART).min(self.table.count) {
                if !is_by(&from) {
                    break;
                }
                let next = self.after(data, entry, from);
                let count = next.0.saturating_sub(from.0);
                if count > 0 {
                    found = Some(Run { entry, first: from.0, count, time: from.1 });
                }
                from = next;
            }
            if found.is_some() {
                break;
            }
        }
        found
    }

    /// The entry that is for a sample.
    fn of(&self, data: &[u8], sample: u64) -> Option<Run> {
        self.find(data, |own| own.0 <= sample)
            .filter(|own| sample.saturating_sub(own.first) < own.count)
    }
}

/// How large samples are.
#[derive(Debug)]
enum Sizes {
    /// All alike.
    Same(u32),
    /// Each its own, of so many bits; and at every [`APART`]th what all before it have together.
    Each { table: Table, bits: u32, marks: Vec<u64> },
}

impl Sizes {
    /// From `stsz` or `stz2`, and of how many samples.
    fn new(data: &[u8], span: Span, is_narrow: bool) -> Result<Option<(Self, u64)>, Error> {
        // Version and flags; then the size of all, or the width of each; then how many.
        let (Some(first), Some(count)) = (four(span.of(data), 4), four(span.of(data), 8)) else {
            return Ok(None);
        };
        if !is_narrow && first != 0 {
            return Ok(Some((Self::Same(first), count.into())));
        }
        let bits = if is_narrow { first & 0xff } else { 32 };
        let Some(own) = span.past(12).filter(|_| matches!(bits, 4 | 8 | 16 | 32)) else {
            return Ok(None);
        };
        let there = own.to.saturating_sub(own.from).saturating_mul(8);
        let there =
            usize::try_from(bits).ok().and_then(|bits| there.checked_div(bits)).unwrap_or(0);
        let count = usize::try_from(count).unwrap_or(usize::MAX).min(there);
        let table = Table { span: own, count, width: 4 };
        let many = count.div_ceil(APART);
        let mut marks = Vec::new();
        marks.try_reserve_exact(many).map_err(|_unavailable| Error::OutOfMemory)?;
        let mut all = 0u64;
        for sample in 0..count {
            if sample.is_multiple_of(APART) && marks.len() < many {
                marks.push(all);
            }
            all = all.saturating_add(one_size(table, bits, data, sample).into());
        }
        Ok(Some((Self::Each { table, bits, marks }, u64::try_from(count).unwrap_or(0))))
    }

    fn one(&self, data: &[u8], sample: u64) -> u32 {
        match self {
            Self::Same(size) => *size,
            Self::Each { table, bits, .. } => {
                usize::try_from(sample).map_or(0, |own| one_size(*table, *bits, data, own))
            }
        }
    }

    /// What all samples before this one have together.
    fn before(&self, data: &[u8], sample: u64) -> u64 {
        let Self::Each { table, bits, marks } = self else {
            return sample.saturating_mul(self.one(data, 0).into());
        };
        let sample = usize::try_from(sample).unwrap_or(usize::MAX);
        let mark = sample.checked_div(APART).unwrap_or(0);
        let from = marks.get(mark).copied().unwrap_or(0);
        (mark.saturating_mul(APART)..sample)
            .take(APART)
            .fold(from, |all, own| all.saturating_add(one_size(*table, *bits, data, own).into()))
    }
}

fn one_size(table: Table, bits: u32, data: &[u8], sample: usize) -> u32 {
    let own = table.span.of(data);
    match bits {
        4 => {
            let both = own.get(sample.wrapping_shr(1)).copied().unwrap_or(0);
            u32::from(if sample & 1 == 0 { both.wrapping_shr(4) } else { both & 15 })
        }
        8 => own.get(sample).copied().unwrap_or(0).into(),
        16 => sample.checked_mul(2).and_then(|at| two(own, at)).unwrap_or(0).into(),
        _ => table.number(data, sample, 0),
    }
}

/// Where a sample lies, how large it is, and which description it goes by.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Place {
    pub(crate) at: u64,
    pub(crate) size: u32,
    pub(crate) form: usize,
}

/// Which samples decoding can begin with.
#[derive(Debug, Clone, Copy)]
enum Keys {
    All,
    /// Those of a list.
    Some(Table),
    /// The list is not in order, so that it cannot be believed.
    Unknown,
}

/// Where decoding can begin for a sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Begin {
    At(usize),
    /// Nowhere before it.
    Nowhere,
    /// The file does not say.
    Unsaid,
}

/// Sound that is kept in packets of one size: how many moments each has, and how many bytes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Packet {
    pub(crate) moments: u32,
    pub(crate) bytes: u32,
}

/// The tables of a track.
#[derive(Debug)]
pub(crate) struct Tables {
    times: Runs,
    shifts: Option<Runs>,
    chunks: Runs,
    /// Where each chunk begins; in entries of four bytes, or of eight.
    offsets: Table,
    sizes: Sizes,
    keys: Keys,
    /// Samples that are not among the keys, but can be begun with too: they stand alone, and only their sound is not all there yet.
    alone: Option<Runs>,
    count: u64,
    /// Of sound whose table counts each moment as a sample: a sample is a whole chunk here, of such packets.
    packet: Option<Packet>,
    /// The least and the most that a sample is shown after it is decoded.
    pub(crate) spread: (i64, i64),
}

impl Tables {
    /// From the boxes in `stbl`; `None` where they make no sense. `packet` is what a size of 1 stands for in sound.
    pub(crate) fn new(
        data: &[u8],
        own: Span,
        packet: Option<Packet>,
    ) -> Result<Option<Self>, Error> {
        let find = |kind: &[u8; 4]| crate::boxes::first(data, own, *kind);
        let table = |kind, width| find(kind).and_then(|own| Table::new(data, own, 4, width));
        let offsets = table(b"stco", 4).or_else(|| table(b"co64", 8));
        let sizes = match (find(b"stsz"), find(b"stz2")) {
            (Some(own), _) => Sizes::new(data, own, false)?,
            (None, Some(own)) => Sizes::new(data, own, true)?,
            (None, None) => None,
        };
        let (Some(times), Some(chunks), Some(offsets), Some((sizes, count))) =
            (table(b"stts", 8), table(b"stsc", 12), offsets, sizes)
        else {
            return Ok(None);
        };
        // Chunks are numbered from 1 on, and each entry's first comes after the one before it.
        let firsts = (0..chunks.count).map(|entry| chunks.number(data, entry, 0));
        if !firsts.clone().is_sorted_by(|a, b| a < b) || firsts.clone().next().unwrap_or(1) != 1 {
            return Ok(None);
        }
        let times = Runs::new(data, times, Of::Times)?;
        let all = u64::try_from(offsets.count).unwrap_or(0);
        let chunks = Runs::new(data, chunks, Of::Chunks(all))?;
        let shifts = table(b"ctts", 8).map(|own| Runs::new(data, own, Of::Shifts)).transpose()?;
        let count = count.min(times.end.0).min(chunks.end.0);
        let keys = match table(b"stss", 4) {
            None => Keys::All,
            Some(own) => {
                let all = (0..own.count).map(|entry| own.number(data, entry, 0));
                if all.is_sorted() { Keys::Some(own) } else { Keys::Unknown }
            }
        };
        let alone = alone(data, own).map(|own| Runs::new(data, own, Of::Groups)).transpose()?;
        let mut own = Self {
            times,
            shifts,
            chunks,
            offsets,
            sizes,
            keys,
            alone,
            count,
            packet: None,
            spread: (0, 0),
        };
        own.spread = own.widest(data);
        own.packet = packet.and_then(|packet| own.packed(data, packet));
        Ok(Some(own))
    }

    /// How sound is packed whose samples are single moments, all of one size.
    fn packed(&self, data: &[u8], packet: Packet) -> Option<Packet> {
        let Sizes::Same(size) = self.sizes else { return None };
        let times = self.times.table;
        let are_moments = (0..times.count).all(|entry| times.number(data, entry, 4) == 1);
        if !are_moments || self.shifts.is_some() {
            return None;
        }
        let is_told = size == 1 && packet.moments > 0 && packet.bytes > 0;
        Some(if is_told { packet } else { Packet { moments: 1, bytes: size } })
    }

    /// The first moment of a chunk, how many it has, and its entry in the table of chunks.
    fn chunk(&self, data: &[u8], chunk: usize) -> Option<(u64, u64, usize)> {
        let table = self.chunks.table;
        let number = u64::try_from(chunk).ok()?.checked_add(1)?;
        let first = |entry| u64::from(table.number(data, entry, 0));
        // The last entry that begins by this chunk, by halving.
        let (mut from, mut to) = (0usize, table.count);
        while from < to {
            let middle = from.midpoint(to);
            if first(middle) <= number {
                from = middle.saturating_add(1);
            } else {
                to = middle;
            }
        }
        let entry = from.checked_sub(1)?;
        let mark = entry.checked_div(APART)?;
        let begins = (mark.saturating_mul(APART)..entry)
            .take(APART)
            .fold(*self.chunks.marks.get(mark)?, |own, entry| self.chunks.after(data, entry, own));
        let each = u64::from(table.number(data, entry, 4));
        let begins =
            begins.0.saturating_add(number.saturating_sub(first(entry)).saturating_mul(each));
        let count = self.count.checked_sub(begins).filter(|left| *left > 0)?.min(each);
        Some((begins, count, entry))
    }

    /// The chunk that a moment is in, or the last one.
    fn chunk_of(&self, data: &[u8], moment: u64) -> Option<usize> {
        let moment = moment.min(self.count.checked_sub(1)?);
        let run = self.chunks.of(data, moment)?;
        let each = u64::from(self.chunks.table.number(data, run.entry, 4));
        let first = u64::from(self.chunks.table.number(data, run.entry, 0)).checked_sub(1)?;
        usize::try_from(first.checked_add(moment.saturating_sub(run.first).checked_div(each)?)?)
            .ok()
    }

    fn offset(&self, data: &[u8], chunk: usize) -> Option<u64> {
        let entry = self.offsets.entry(data, chunk)?;
        eight(entry, 0).or_else(|| four(entry, 0).map(u64::from))
    }

    fn form(&self, data: &[u8], entry: usize) -> usize {
        usize::try_from(self.chunks.table.number(data, entry, 8)).unwrap_or(0).saturating_sub(1)
    }

    fn widest(&self, data: &[u8]) -> (i64, i64) {
        let Some(shifts) = &self.shifts else { return (0, 0) };
        // (Those that the table is not for are shown when they are decoded.)
        let mut spread = if shifts.end.0 < self.count { Some((0, 0)) } else { None };
        for entry in 0..shifts.table.count {
            if shifts.table.number(data, entry, 0) > 0 {
                let own = shift(shifts.table.number(data, entry, 4));
                let (least, most) = spread.unwrap_or((own, own));
                spread = Some((least.min(own), most.max(own)));
            }
        }
        spread.unwrap_or((0, 0))
    }

    pub(crate) fn count(&self, data: &[u8]) -> usize {
        if self.packet.is_some() {
            let last = self.chunk_of(data, self.count);
            return last.map_or(0, |last| last.saturating_add(1));
        }
        usize::try_from(self.count).unwrap_or(usize::MAX)
    }

    /// When all are decoded.
    pub(crate) fn ends(&self) -> i64 {
        self.times.end.1
    }

    /// When a sample is decoded, and when it is shown.
    pub(crate) fn times(&self, data: &[u8], sample: usize) -> Option<(i64, i64)> {
        if self.packet.is_some() {
            let begins = i64::try_from(self.chunk(data, sample)?.0).ok()?;
            return Some((begins, begins));
        }
        let sample = u64::try_from(sample).ok().filter(|own| *own < self.count)?;
        let run = self.times.of(data, sample)?;
        let each = self.times.table.number(data, run.entry, 4);
        let before = i64::try_from(sample.saturating_sub(run.first)).unwrap_or(i64::MAX);
        let decoded = run.time.saturating_add(before.saturating_mul(each.into()));
        let later = self
            .shifts
            .as_ref()
            .and_then(|own| Some(shift(own.table.number(data, own.of(data, sample)?.entry, 4))));
        Some((decoded, decoded.saturating_add(later.unwrap_or(0))))
    }

    /// How long a sample is, as the file says.
    pub(crate) fn long(&self, data: &[u8], sample: usize) -> Option<i64> {
        if self.packet.is_some() {
            return i64::try_from(self.chunk(data, sample)?.1).ok();
        }
        let run = self.times.of(data, u64::try_from(sample).ok()?)?;
        Some(self.times.table.number(data, run.entry, 4).into())
    }

    /// The last sample that is decoded by a time.
    pub(crate) fn decoded_by(&self, data: &[u8], time: i64) -> Option<usize> {
        if self.packet.is_some() {
            return self.chunk_of(data, u64::try_from(time).ok()?);
        }
        let run = self.times.find(data, |own| own.1 <= time)?;
        let past = u64::try_from(time.saturating_sub(run.time)).unwrap_or(0);
        let each = self.times.table.number(data, run.entry, 4).into();
        let last = run.count.saturating_sub(1);
        let own = past.checked_div(each).unwrap_or(last).min(last);
        usize::try_from(run.first.saturating_add(own).min(self.count.checked_sub(1)?)).ok()
    }

    pub(crate) fn place(&self, data: &[u8], sample: usize) -> Option<Place> {
        if let Some(packet) = self.packet {
            let (_, count, entry) = self.chunk(data, sample)?;
            let packets = count.div_ceil(u64::from(packet.moments).max(1));
            let size = u32::try_from(packets.saturating_mul(packet.bytes.into()));
            let form = self.form(data, entry);
            return Some(Place {
                at: self.offset(data, sample)?,
                size: size.unwrap_or(u32::MAX),
                form,
            });
        }
        let sample = u64::try_from(sample).ok().filter(|own| *own < self.count)?;
        let run = self.chunks.of(data, sample)?;
        let own = |part| self.chunks.table.number(data, run.entry, part);
        let each = u64::from(own(4));
        let chunks = sample.saturating_sub(run.first).checked_div(each)?;
        let chunk = u64::from(own(0)).checked_sub(1)?.checked_add(chunks)?;
        let begins = self.offset(data, usize::try_from(chunk).ok()?)?;
        let first = run.first.saturating_add(chunks.saturating_mul(each));
        let before = self.sizes.before(data, sample);
        let within = before.saturating_sub(self.sizes.before(data, first));
        Some(Place {
            at: begins.checked_add(within)?,
            size: self.sizes.one(data, sample),
            form: self.form(data, run.entry),
        })
    }

    /// The last sample up to this one that decoding can begin with.
    pub(crate) fn begin(&self, data: &[u8], sample: usize) -> Begin {
        let table = match self.keys {
            _ if self.packet.is_some() => return Begin::At(sample),
            Keys::All => return Begin::At(sample),
            Keys::Unknown => return Begin::Unsaid,
            Keys::Some(table) => table,
        };
        // Samples are numbered from 1 on.
        let key = |entry| usize::try_from(table.number(data, entry, 0)).unwrap_or(usize::MAX);
        // The first that is past it, by halving.
        let (mut from, mut to) = (0usize, table.count);
        while from < to {
            let middle = from.midpoint(to);
            if key(middle).saturating_sub(1) <= sample {
                from = middle.saturating_add(1);
            } else {
                to = middle;
            }
        }
        let last = from.checked_sub(1).and_then(|entry| key(entry).checked_sub(1));
        last.max(self.alone(data, sample)).map_or(Begin::Nowhere, Begin::At)
    }

    /// The last sample up to this one that stands alone.
    fn alone(&self, data: &[u8], sample: usize) -> Option<usize> {
        let runs = self.alone.as_ref()?;
        let run = runs.of(data, u64::try_from(sample).ok()?);
        if run.is_some_and(|own| runs.table.number(data, own.entry, 4) > 0) {
            return Some(sample);
        }
        // (Past the last entry they are of no group.)
        usize::try_from(run.map_or(runs.end.1, |own| own.time)).ok()?.checked_sub(1)
    }
}

/// The table of samples that stand alone, if there is one: sound that is told from that of the frame before (xHE-AAC) has them in a group
/// (ISO/IEC 14496-12, `sbgp` of `prol`), as only a frame that brings those before it is among the keys.
fn alone(data: &[u8], own: Span) -> Option<Table> {
    crate::boxes::boxes(data, own).find_map(|(kind, own)| {
        let head = own.of(data);
        // (Its later form has four bytes more.)
        let before = if head.first() == Some(&1) { 12 } else { 8 };
        let is_it = kind == *b"sbgp" && head.get(4..8) == Some(b"prol");
        if is_it { Table::new(data, own, before, 8) } else { None }
    })
}

/// How much later a sample is shown. (The first version of the table says that it is never less than 0; programs write
/// such numbers in it all the same.)
fn shift(own: u32) -> i64 {
    own.cast_signed().into()
}
