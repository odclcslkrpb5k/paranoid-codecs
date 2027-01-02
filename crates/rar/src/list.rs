//! The list of files, as the heads of both formats and of all volumes make it.

use crate::{Error, Kind, Oddities, Oddity, Stored};
use std::fmt::Write as _;

/// Reads from the beginning of what is left.
#[derive(Debug)]
pub(crate) struct Reader<'a> {
    pub(crate) rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn take<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (own, rest) = self.rest.split_first_chunk().ok_or(Error::CutShort)?;
        self.rest = rest;
        Ok(*own)
    }

    pub(crate) fn slice(&mut self, count: usize) -> Result<&'a [u8], Error> {
        let (own, rest) = self.rest.split_at_checked(count).ok_or(Error::CutShort)?;
        self.rest = rest;
        Ok(own)
    }

    pub(crate) fn bytes(&mut self, count: u64) -> Result<&'a [u8], Error> {
        self.slice(usize::try_from(count).map_err(|_e| Error::CutShort)?)
    }

    /// So many bytes, or all there are; whether these are fewer.
    pub(crate) fn bytes_or_less(&mut self, count: u64) -> (&'a [u8], bool) {
        let count = usize::try_from(count).unwrap_or(usize::MAX);
        let is_cut = count > self.rest.len();
        (self.slice(count.min(self.rest.len())).unwrap_or_default(), is_cut)
    }

    /// A number in RAR 5: 7 bits in each byte, the lowest first, and a bit that says whether more follow.
    pub(crate) fn number(&mut self) -> Result<u64, Error> {
        let mut out = 0u64;
        for shift in [0, 7, 14, 21, 28, 35, 42, 49, 56, 63] {
            let [own] = self.take()?;
            let more = u64::from(own & 0x7F);
            let moved = more.wrapping_shl(shift);
            if moved.wrapping_shr(shift) != more {
                break;
            }
            out |= moved;
            if own < 0x80 {
                return Ok(out);
            }
        }
        Err(Error::Damaged("a number"))
    }
}

/// The checksum of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sum {
    None,
    Crc(u32),
    Blake([u8; 32]),
}

/// When a file was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// Seconds from the beginning of 1970 in Greenwich.
    Seconds(i64),
    /// As the clock of an unknown place had it, to two seconds, and with numbers that may be none of a calendar: this is how
    /// RAR 1 to 4 have it.
    Clock {
        /// 1980 to 2107.
        year: u16,
        /// 0 to 15.
        month: u8,
        /// 0 to 31.
        day: u8,
        /// 0 to 31.
        hour: u8,
        /// 0 to 63.
        minute: u8,
        /// 0 to 62.
        second: u8,
    },
}

/// How a file is packed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Packing {
    None,
    /// As RAR 5 does it, and RAR 3.
    New,
    Old,
    Unknown(&'static str),
}

/// Where a name is among all, and whether it was right.
pub(crate) type Name = ((usize, usize), bool);

/// What a head says of a file, or of the part of it that is in this volume.
#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "four things that have nothing to do with each other"
)]
pub(crate) struct File<'a> {
    pub(crate) name: (usize, usize),
    pub(crate) target: Option<(usize, usize)>,
    pub(crate) kind: Kind,
    /// None if it was not known.
    pub(crate) size: Option<u64>,
    pub(crate) sum: Sum,
    pub(crate) when: Option<When>,
    pub(crate) permissions: Option<u16>,
    pub(crate) odd: Oddities,
    pub(crate) packing: Packing,
    pub(crate) is_solid: bool,
    pub(crate) window: u64,
    pub(crate) data: &'a [u8],
    /// Not all of the data is there.
    pub(crate) is_cut: bool,
    pub(crate) continues: bool,
    pub(crate) goes_on: bool,
}

impl File<'_> {
    pub(crate) fn new((name, is_right): Name) -> Self {
        let mut odd = Oddities::default();
        odd.add_if(Oddity::NotText, !is_right);
        Self {
            name,
            target: None,
            kind: Kind::File,
            size: None,
            sum: Sum::None,
            when: None,
            permissions: None,
            odd,
            packing: Packing::None,
            is_solid: false,
            window: 0,
            data: &[],
            is_cut: false,
            continues: false,
            goes_on: false,
        }
    }

    /// What Unix knows of it: nine bits say who may do what with it, and three more; and four of what kind it is.
    pub(crate) fn mode(&mut self, mode: u32) {
        self.permissions = u16::try_from(mode & 0o7777).ok();
        self.kind = match mode.wrapping_shr(12) & 15 {
            0 | 8 => Kind::File,
            4 => Kind::Folder,
            10 => Kind::Link,
            _ => Kind::Special,
        };
    }
}

/// A file with data.
#[derive(Debug)]
pub(crate) struct Packed {
    pub(crate) packing: Packing,
    pub(crate) window: u64,
    /// Which [`List::parts`] it has.
    pub(crate) parts: (usize, usize),
    /// Its place in the list of all files.
    pub(crate) item: usize,
    pub(crate) size: u64,
    /// The next one of its block.
    pub(crate) next: Option<usize>,
}

/// Files that are packed one after the other, so that each needs all before it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Block {
    pub(crate) first: usize,
    last: usize,
    pub(crate) size: u64,
}

/// All files of all volumes.
#[derive(Debug, Default)]
pub(crate) struct List<'a> {
    pub(crate) items: Vec<Stored>,
    pub(crate) names: String,
    pub(crate) packed: Vec<Packed>,
    pub(crate) parts: Vec<&'a [u8]>,
    pub(crate) blocks: Vec<Block>,
    /// The block of the last file that was packed, which the next may belong to.
    open: Option<usize>,
    /// The last file goes on in the next volume.
    waits: bool,
    volume: Option<u64>,
}

/// Adds to a list.
fn push<T>(to: &mut Vec<T>, own: T) -> Result<(), Error> {
    to.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    to.push(own);
    Ok(())
}

impl<'a> List<'a> {
    /// A volume begins that says which it is, from 0 on.
    pub(crate) fn volume(&mut self, number: u64) -> Result<(), Error> {
        if self.volume.is_some_and(|before| before.checked_add(1) != Some(number)) {
            return Err(Error::Damaged("the order of the volumes"));
        }
        self.volume = Some(number);
        Ok(())
    }

    /// Keeps a name in UTF-8.
    pub(crate) fn name(&mut self, name: &[u8]) -> Result<Name, Error> {
        self.name_as(name, |c| c)
    }

    /// As [`List::name`], of which each letter becomes another, which takes no more bytes.
    fn name_as(&mut self, name: &[u8], own: impl Fn(char) -> char) -> Result<Name, Error> {
        let from = self.names.len();
        // (Three bytes for one that is wrong, at most.)
        self.names.try_reserve(name.len().saturating_mul(3)).map_err(|_e| Error::OutOfMemory)?;
        let mut is_right = true;
        for chunk in name.utf8_chunks() {
            for c in chunk.valid().chars() {
                self.names.push(own(c));
            }
            if !chunk.invalid().is_empty() {
                is_right = false;
                self.names.push(char::REPLACEMENT_CHARACTER);
            }
        }
        Ok(((from, self.names.len()), is_right))
    }

    /// Another name for an older state of a file, as RAR 1.5 to 4 have it: with `;` and a number behind it.
    pub(crate) fn versioned(
        &mut self,
        (from, to): (usize, usize),
        version: u64,
    ) -> Result<(usize, usize), Error> {
        /// The longest number, and the `;`.
        const MORE: usize = 21;
        let begin = self.names.len();
        let len = to.saturating_sub(from);
        self.names.try_reserve(len.saturating_add(MORE)).map_err(|_e| Error::OutOfMemory)?;
        let mut own = String::new();
        own.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
        own.push_str(self.names.get(from..to).unwrap_or_default());
        self.names.push_str(&own);
        // (Writing to memory that is there does not fail.)
        write!(self.names, ";{version}").map_err(|_e| Error::OutOfMemory)?;
        Ok((begin, self.names.len()))
    }

    /// Keeps a name of RAR 1.5 to 4: in UTF-8 or the character set of some system, and perhaps in UTF-16 behind that. Their
    /// folders are parted by `\\`, whatever system they are from.
    pub(crate) fn old_name(&mut self, name: &[u8], is_unicode: bool) -> Result<Name, Error> {
        let plain = name.split(|c| *c == 0).next().unwrap_or_default();
        let packed = name.get(plain.len().saturating_add(1)..).filter(|_| is_unicode);
        let slash = |c: char| if c == '\\' { '/' } else { c };
        let Some(packed) = packed else {
            return self.name_as(plain, slash);
        };
        // A unit of 16 bits takes three bytes at most. One byte of what is packed makes up to 129 units, but not more in all
        // than `plain` has, and else one.
        let most = plain.len().saturating_add(packed.len());
        let mut units = Vec::new();
        units.try_reserve_exact(most).map_err(|_e| Error::OutOfMemory)?;
        let is_whole = crate::head3::units(plain, packed, |unit| {
            if units.len() < most {
                units.push(unit);
            }
        });
        self.names.try_reserve(most.saturating_mul(3)).map_err(|_e| Error::OutOfMemory)?;
        let from = self.names.len();
        let mut is_right = is_whole.is_some();
        for c in char::decode_utf16(units) {
            is_right &= c.is_ok();
            self.names.push(slash(c.unwrap_or(char::REPLACEMENT_CHARACTER)));
        }
        Ok(((from, self.names.len()), is_right))
    }

    fn text(&self, (from, to): (usize, usize)) -> &str {
        self.names.get(from..to).unwrap_or_default()
    }

    /// Adds a file, or the next part of the last one.
    pub(crate) fn add(&mut self, file: &File<'a>) -> Result<(), Error> {
        let waits = std::mem::take(&mut self.waits);
        if file.continues && waits {
            let same = self.items.last().map(|item| item.name);
            if same.is_some_and(|name| self.text(name) == self.text(file.name)) {
                return self.go_on(file);
            }
        }
        let mut odd = file.odd;
        // (What is before it is not there, or what is behind the one before.)
        odd.add_if(Oddity::CutShort, file.continues || file.is_cut);
        if waits {
            self.mark_cut();
        }
        // (What is the same as another file, or leads to one, may have that one's size.)
        let has_data = file.kind != Kind::Folder
            && file.target.is_none()
            && (!file.data.is_empty() || file.size != Some(0));
        let mut block = None;
        if has_data {
            odd.add_if(Oddity::NoSum, file.sum == Sum::None);
            let at = self.packed.len();
            let from = self.parts.len();
            push(&mut self.parts, file.data)?;
            let is_packed = file.packing != Packing::None;
            // It needs what the ones before it were unpacked to, if they are packed in the same way.
            let open = self.open.filter(|_| is_packed && file.is_solid);
            let before = open.and_then(|open| self.blocks.get_mut(open)).filter(|open| {
                let last = self.packed.get_mut(open.last);
                last.is_some_and(|last| {
                    let is_same = last.packing == file.packing;
                    last.next = is_same.then_some(at);
                    is_same
                })
            });
            if let Some(before) = before {
                before.last = at;
                block = open;
            } else {
                block = Some(self.blocks.len());
                push(&mut self.blocks, Block { first: at, last: at, size: 0 })?;
                if is_packed {
                    self.open = block;
                }
            }
            push(
                &mut self.packed,
                Packed {
                    packing: file.packing,
                    window: file.window,
                    parts: (from, from.saturating_add(1)),
                    item: self.items.len(),
                    size: 0,
                    next: None,
                },
            )?;
            self.waits = file.goes_on;
        }
        push(
            &mut self.items,
            Stored {
                name: file.name,
                target: file.target,
                kind: file.kind,
                size: if has_data { file.size.unwrap_or(u64::MAX) } else { 0 },
                sum: file.sum,
                block: block.map(|block| (block, 0)),
                when: file.when,
                permissions: file.permissions,
                odd,
            },
        )
    }

    /// The last file is not whole.
    fn mark_cut(&mut self) {
        if let Some(last) = self.items.last_mut() {
            last.odd.add_if(Oddity::CutShort, true);
        }
    }

    /// The last file goes on in this volume. Its last part says what its sum is, and its size if that was not known.
    fn go_on(&mut self, file: &File<'a>) -> Result<(), Error> {
        push(&mut self.parts, file.data)?;
        if let Some(packed) = self.packed.last_mut() {
            packed.parts.1 = self.parts.len();
        }
        if let Some(last) = self.items.last_mut() {
            last.sum = file.sum;
            last.size = file.size.unwrap_or(u64::MAX);
            last.odd.add_if(Oddity::CutShort, file.is_cut);
        }
        self.waits = file.goes_on;
        Ok(())
    }

    /// All volumes were read: now all sizes are known.
    pub(crate) fn finish(&mut self) {
        if self.waits {
            self.mark_cut();
        }
        for packed in &mut self.packed {
            let Some(item) = self.items.get_mut(packed.item) else { continue };
            packed.size = item.size;
            if let Some((block, from)) = &mut item.block
                && let Some(block) = self.blocks.get_mut(*block)
            {
                *from = block.size;
                block.size = block.size.saturating_add(item.size);
            }
        }
    }
}
