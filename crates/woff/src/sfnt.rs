//! A font file being written: tables one behind the other, and at the end the directory before them.

use crate::{Error, Meter, append};

/// The bytes before the directory, and of each entry in it.
const HEAD: usize = 12;
const ENTRY: usize = 16;
/// Tables begin at multiples of this.
const ALIGN: usize = 4;
/// Where the table `head` has the sum that is right for the whole file, and what that is taken from.
const ADJUSTMENT: usize = 8;
const WHOLE: u32 = 0xB1B0_AFBA;

#[derive(Clone, Copy)]
struct Table {
    tag: [u8; 4],
    at: usize,
    length: usize,
}

/// A font file being written.
pub(crate) struct Sfnt {
    out: Vec<u8>,
    tables: Vec<Table>,
    /// Whether the last of them is still being written.
    is_open: bool,
    max: usize,
}

impl Sfnt {
    /// A font with so many tables, and at most `max` bytes.
    pub(crate) fn new(flavour: u32, count: u16, max: usize) -> Result<Self, Error> {
        if count == 0 {
            return Err(Error::Wrong("it has no tables"));
        }
        let tables = usize::from(count);
        let mut font = Self { out: Vec::new(), tables: Vec::new(), is_open: false, max };
        font.tables.try_reserve_exact(tables).map_err(|_e| Error::OutOfMemory)?;
        font.write(&flavour.to_be_bytes())?;
        font.write(&count.to_be_bytes())?;
        // For a search by halves: the largest power of two within the count, times an entry; its power; and what is left.
        let power = u16::try_from(count.ilog2()).unwrap_or(0);
        let range = 1u16.wrapping_shl(power.into()).wrapping_mul(16);
        for number in [range, power, count.wrapping_mul(16).wrapping_sub(range)] {
            font.write(&number.to_be_bytes())?;
        }
        // The directory comes when all is known.
        for _ in 0..tables {
            font.write(&[0; ENTRY])?;
        }
        Ok(font)
    }

    /// How many bytes there may still be.
    pub(crate) fn room(&self) -> usize {
        self.max.saturating_sub(self.out.len())
    }

    /// Goes on with the table that was begun last.
    pub(crate) fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if bytes.len() > self.room() {
            return Err(Error::TooLarge);
        }
        append(&mut self.out, bytes)
    }

    fn pad(&mut self) -> Result<(), Error> {
        while !self.out.len().is_multiple_of(ALIGN) {
            self.write(&[0])?;
        }
        Ok(())
    }

    /// Begins a table: what is written is in it, up to the next.
    pub(crate) fn begin(&mut self, tag: [u8; 4]) -> Result<(), Error> {
        self.end_table()?;
        self.tables.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.tables.push(Table { tag, at: self.out.len(), length: 0 });
        self.is_open = true;
        Ok(())
    }

    /// Ends the table that was begun last: then all are whole.
    pub(crate) fn end_table(&mut self) -> Result<(), Error> {
        let end = self.out.len();
        // Once: what fills up to the next table is no part of it.
        if std::mem::take(&mut self.is_open)
            && let Some(table) = self.tables.last_mut()
        {
            table.length = end.saturating_sub(table.at);
        }
        self.pad()
    }

    /// How long the table is that was begun last.
    pub(crate) fn length(&self) -> usize {
        self.tables.last().map_or(0, |table| self.out.len().saturating_sub(table.at))
    }

    /// What is in a table that another was begun after.
    pub(crate) fn table(&self, tag: [u8; 4]) -> Option<&[u8]> {
        let table = self.tables.iter().find(|table| table.tag == tag)?;
        self.out.get(table.at..table.at.checked_add(table.length)?)
    }

    /// Changes bytes of a table.
    pub(crate) fn set(&mut self, tag: [u8; 4], at: usize, bytes: &[u8]) -> Result<(), Error> {
        let table = self.tables.iter().find(|table| table.tag == tag);
        let place = table.filter(|table| at.saturating_add(bytes.len()) <= table.length);
        let from = place
            .and_then(|table| table.at.checked_add(at))
            .ok_or(Error::Wrong("head is too short"))?;
        let slot = self.out.get_mut(from..from.saturating_add(bytes.len()));
        slot.ok_or(Error::Cut)?.iter_mut().zip(bytes).for_each(|(slot, v)| *slot = *v);
        Ok(())
    }

    /// The file, with its directory and its sums.
    pub(crate) fn finish(mut self, meter: &mut Meter<'_>) -> Result<Vec<u8>, Error> {
        /// The table that holds the sum of the whole file (OpenType, "head"), which has to be made anew.
        const HEAD_TABLE: [u8; 4] = *b"head";
        self.end_table()?;
        // Every byte is added up twice: in its table, and in the whole.
        meter.bytes(self.out.len())?;
        if self.table(HEAD_TABLE).is_some() {
            self.set(HEAD_TABLE, ADJUSTMENT, &[0; 4])?;
        }
        self.tables.sort_unstable_by_key(|table| table.tag);
        if self.tables.windows(2).any(|pair| matches!(pair, [a, b] if a.tag == b.tag)) {
            return Err(Error::Wrong("a table is there twice"));
        }
        for (i, table) in (0..self.tables.len()).zip(&self.tables) {
            let end = table.at.saturating_add(table.length.div_ceil(ALIGN).saturating_mul(ALIGN));
            let sum = sum(self.out.get(table.at..end).unwrap_or_default());
            let number = |v: usize| u32::try_from(v).map_err(|_e| Error::TooLarge);
            let entry =
                [u32::from_be_bytes(table.tag), sum, number(table.at)?, number(table.length)?];
            let at = HEAD.saturating_add(i.saturating_mul(ENTRY));
            let slot = self.out.get_mut(at..at.saturating_add(ENTRY)).ok_or(Error::Cut)?;
            for (four, number) in slot.as_chunks_mut::<4>().0.iter_mut().zip(entry) {
                *four = number.to_be_bytes();
            }
        }
        if self.table(HEAD_TABLE).is_some() {
            let adjustment = WHOLE.wrapping_sub(sum(&self.out));
            self.set(HEAD_TABLE, ADJUSTMENT, &adjustment.to_be_bytes())?;
        }
        Ok(self.out)
    }
}

/// The sum of a table's bytes, four at a time.
fn sum(bytes: &[u8]) -> u32 {
    let (fours, _) = bytes.as_chunks::<4>();
    fours.iter().fold(0, |sum, four| sum.wrapping_add(u32::from_be_bytes(*four)))
}
