//! What the description of 7z (`DOC/7zFormat.txt` of the LZMA SDK) calls streams info: where packed data is, how it is unpacked,
//! and into what it is cut then.

use crate::{Error, Meter};

/// Numbers of the parts of a head.
pub(crate) mod id {
    /// The end of a part.
    pub(crate) const END: u8 = 0;
    /// The head itself.
    pub(crate) const HEADER: u8 = 1;
    /// Things about the archive, of which none is known.
    pub(crate) const ARCHIVE: u8 = 2;
    /// Streams for the head's own use.
    pub(crate) const MORE_STREAMS: u8 = 3;
    /// Those of the files.
    pub(crate) const STREAMS: u8 = 4;
    /// The files.
    pub(crate) const FILES: u8 = 5;
    /// Where packed data is.
    pub(crate) const PACKED: u8 = 6;
    /// How it is unpacked.
    pub(crate) const FOLDERS: u8 = 7;
    /// Into what it is cut.
    pub(crate) const PARTS: u8 = 8;
    /// Sizes.
    pub(crate) const SIZES: u8 = 9;
    /// Checksums.
    pub(crate) const SUMS: u8 = 10;
    /// The list of ways to unpack.
    pub(crate) const FOLDER: u8 = 11;
    /// The sizes of what they unpack to.
    pub(crate) const UNPACKED_SIZES: u8 = 12;
    /// How many files are in each.
    pub(crate) const PART_COUNTS: u8 = 13;
    /// Which files have no data.
    pub(crate) const NO_DATA: u8 = 14;
    /// Which of those are files, and not folders.
    pub(crate) const EMPTY_FILE: u8 = 15;
    /// Which of those say that a file is to be deleted.
    pub(crate) const ANTI: u8 = 16;
    /// Names.
    pub(crate) const NAMES: u8 = 17;
    /// When they were changed.
    pub(crate) const CHANGED: u8 = 20;
    /// What Windows, and Unix, know of them.
    pub(crate) const ATTRIBUTES: u8 = 21;
    /// A head that is packed.
    pub(crate) const PACKED_HEADER: u8 = 23;
}

/// The most steps that one folder is unpacked in: 7-Zip writes four, and five if it is encrypted.
pub(crate) const MOST_STEPS: usize = 8;
/// The most parts that a step is made of: BCJ2 has four.
pub(crate) const MOST_INPUTS: usize = 4;
/// The most of both together in a folder.
const MOST_ALL: usize = 16;
/// The longest properties that a known method has.
const MOST_PROPERTIES: usize = 8;

/// Units for a folder, and for anything else that a few bytes say.
const FOLDER_WORK: u64 = 400;
const SMALL_WORK: u64 = 20;

/// Reads a head.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Reader<'a> {
    pub(crate) rest: &'a [u8],
}

/// What is wrong when a head has no more bytes.
const SHORT: Error = Error::Damaged("the head ends too early");

impl<'a> Reader<'a> {
    pub(crate) fn take<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (first, rest) = self.rest.split_first_chunk().ok_or(SHORT)?;
        self.rest = rest;
        Ok(*first)
    }

    pub(crate) fn byte(&mut self) -> Result<u8, Error> {
        self.take().map(|[byte]| byte)
    }

    pub(crate) fn bytes(&mut self, count: u64) -> Result<&'a [u8], Error> {
        let (own, rest) = usize::try_from(count)
            .ok()
            .and_then(|count| self.rest.split_at_checked(count))
            .ok_or(SHORT)?;
        self.rest = rest;
        Ok(own)
    }

    /// A number: as many ones as its first byte begins with, so many bytes follow, the lowest first; what is left of the first
    /// byte is the highest part.
    pub(crate) fn number(&mut self) -> Result<u64, Error> {
        let first = self.byte()?;
        let count = first.leading_ones();
        let mut out = 0u64;
        for at in 0..count {
            out |= u64::from(self.byte()?).wrapping_shl(at.wrapping_mul(8));
        }
        if count < 7 {
            let high = first & 0x7Fu8.wrapping_shr(count);
            out |= u64::from(high).wrapping_shl(count.wrapping_mul(8));
        }
        Ok(out)
    }

    /// Asks for this number of a part.
    pub(crate) fn expect(&mut self, wanted: u8, what: &'static str) -> Result<(), Error> {
        if self.byte()? == wanted { Ok(()) } else { Err(Error::Damaged(what)) }
    }

    /// One bit for each of so many, the highest of a byte first.
    pub(crate) fn bits(&mut self, count: usize) -> Result<Bits<'a>, Error> {
        let bytes = count.div_ceil(8);
        Ok(Bits { own: Some(self.bytes(u64::try_from(bytes).unwrap_or(u64::MAX))?) })
    }

    /// The same, or a byte that says that all are 1.
    pub(crate) fn bits_or_all(&mut self, count: usize) -> Result<Bits<'a>, Error> {
        if self.byte()? == 0 { self.bits(count) } else { Ok(Bits { own: None }) }
    }

    /// What follows is here, and not somewhere else.
    pub(crate) fn expect_here(&mut self) -> Result<(), Error> {
        if self.byte()? == 0 {
            Ok(())
        } else {
            Err(Error::Unsupported("a part of the head that is elsewhere"))
        }
    }
}

/// Which of many have something.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bits<'a> {
    /// None: all.
    own: Option<&'a [u8]>,
}

impl Bits<'_> {
    pub(crate) const NONE: Self = Self { own: Some(&[]) };

    pub(crate) fn of(own: &[u8]) -> Bits<'_> {
        Bits { own: Some(own) }
    }

    pub(crate) fn has(self, at: usize) -> bool {
        let Some(own) = self.own else { return true };
        own.get(at / 8)
            .is_some_and(|byte| byte.wrapping_shl(u32::try_from(at % 8).unwrap_or(0)) >= 128)
    }
}

/// A step of unpacking.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Step {
    /// The number of the method.
    pub(crate) method: u64,
    properties: [u8; MOST_PROPERTIES],
    properties_len: usize,
    /// Its parts, within those of the folder.
    pub(crate) first_input: usize,
    pub(crate) inputs: usize,
    /// How many bytes it unpacks to.
    pub(crate) size: u64,
}

impl Step {
    const NONE: Self = Self {
        method: 0,
        properties: [0; MOST_PROPERTIES],
        properties_len: 0,
        first_input: 0,
        inputs: 0,
        size: 0,
    };

    /// None if they are longer than any that is known.
    pub(crate) fn properties(&self) -> Option<&[u8]> {
        self.properties.get(..self.properties_len)
    }
}

/// Where a part comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Source {
    /// From this step.
    Step(usize),
    /// From the archive: this one of its pieces of packed data.
    Packed(usize),
}

/// Data that is packed together, and the steps to unpack it. Each step's output is the input of one other, but for one.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Folder {
    pub(crate) steps: [Step; MOST_STEPS],
    pub(crate) sources: [Source; MOST_ALL],
    /// The step that the others lead to.
    pub(crate) last: usize,
    count: usize,
    pub(crate) sum: Option<u32>,
}

impl Folder {
    /// How many bytes it unpacks to.
    pub(crate) fn size(&self) -> u64 {
        self.steps.get(self.last).map_or(0, |step| step.size)
    }

    fn read(reader: &mut Reader<'_>, packed: &mut usize) -> Result<Self, Error> {
        let bad = Error::Damaged("the steps of a folder");
        let many = Error::Unsupported("a folder of very many steps");
        let count = usize::try_from(reader.number()?).map_err(|_e| many)?;
        if count == 0 {
            return Err(bad);
        }
        if count > MOST_STEPS {
            return Err(many);
        }
        let mut out = Self {
            steps: [Step::NONE; MOST_STEPS],
            sources: [Source::Packed(0); MOST_ALL],
            last: 0,
            count,
            sum: None,
        };
        let mut inputs = 0usize;
        for step in out.steps.iter_mut().take(count) {
            let how = reader.byte()?;
            if how & 0xC0 != 0 {
                return Err(Error::Unsupported("a step with a flag that is not known"));
            }
            // (Numbers of more than 8 bytes are not given.)
            let number = reader.bytes(u64::from(how % 16))?;
            if number.len() > 8 {
                return Err(bad);
            }
            step.method =
                number.iter().fold(0u64, |all, &byte| all.wrapping_shl(8) | u64::from(byte));
            let (ins, outs) =
                if how & 0x10 != 0 { (reader.number()?, reader.number()?) } else { (1, 1) };
            if outs != 1 {
                return Err(Error::Unsupported("a step that makes more than one thing"));
            }
            step.first_input = inputs;
            step.inputs = usize::try_from(ins)
                .ok()
                .filter(|ins| (1..=MOST_INPUTS).contains(ins))
                .ok_or(many)?;
            inputs = inputs.saturating_add(step.inputs);
            if how & 0x20 != 0 {
                let len = reader.number()?;
                let own = reader.bytes(len)?;
                for (to, from) in step.properties.iter_mut().zip(own) {
                    *to = *from;
                }
                step.properties_len = own.len();
            }
        }
        if inputs > MOST_ALL {
            return Err(many);
        }
        out.join(reader, inputs, packed)?;
        Ok(out)
    }

    /// Reads what leads to what. All but one of the steps lead to an input, and no two to the same: so they are a tree, and
    /// those that are not in it (in a ring of their own) are never reached.
    fn join(
        &mut self,
        reader: &mut Reader<'_>,
        inputs: usize,
        packed: &mut usize,
    ) -> Result<(), Error> {
        let bad = Error::Damaged("the steps of a folder");
        let (mut is_joined, mut is_used) = ([false; MOST_ALL], [false; MOST_STEPS]);
        for _ in 1..self.count {
            let to = usize::try_from(reader.number()?).map_err(|_e| bad)?;
            let from = usize::try_from(reader.number()?).map_err(|_e| bad)?;
            if to >= inputs || from >= self.count {
                return Err(bad);
            }
            let (Some(source), Some(is_joined), Some(is_used)) =
                (self.sources.get_mut(to), is_joined.get_mut(to), is_used.get_mut(from))
            else {
                return Err(bad);
            };
            if std::mem::replace(is_joined, true) || std::mem::replace(is_used, true) {
                return Err(bad);
            }
            *source = Source::Step(from);
        }
        let last = is_used.iter().zip(0..self.count).find(|(is_used, _)| !**is_used);
        self.last = last.ok_or(bad)?.1;
        // The other inputs are packed data. If there are more than one, their order is told.
        let others = inputs
            .saturating_add(1)
            .checked_sub(self.count)
            .filter(|others| *others > 0)
            .ok_or(bad)?;
        for at in 0..others {
            let to = if others == 1 {
                is_joined.iter().zip(0..inputs).find(|(is_joined, _)| !**is_joined).ok_or(bad)?.1
            } else {
                usize::try_from(reader.number()?).ok().filter(|to| *to < inputs).ok_or(bad)?
            };
            let (Some(source), Some(is_joined)) = (self.sources.get_mut(to), is_joined.get_mut(to))
            else {
                return Err(bad);
            };
            if std::mem::replace(is_joined, true) {
                return Err(bad);
            }
            *source = Source::Packed(packed.saturating_add(at));
        }
        *packed = packed.saturating_add(others);
        Ok(())
    }
}

/// A file's data in what a folder unpacks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Part {
    pub(crate) folder: usize,
    pub(crate) from: u64,
    pub(crate) size: u64,
    pub(crate) sum: Option<u32>,
}

/// What is packed, how, and into what it is cut.
#[derive(Debug, Default)]
pub(crate) struct Streams<'a> {
    pub(crate) packed: Vec<&'a [u8]>,
    pub(crate) folders: Vec<Folder>,
    pub(crate) parts: Vec<Part>,
}

fn push<T>(to: &mut Vec<T>, own: T, meter: &mut Meter) -> Result<(), Error> {
    meter.spend(1, SMALL_WORK)?;
    to.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    to.push(own);
    Ok(())
}

impl<'a> Streams<'a> {
    /// `data` is what comes behind the head of 32 bytes.
    pub(crate) fn read(
        reader: &mut Reader<'_>,
        data: &'a [u8],
        meter: &mut Meter,
    ) -> Result<Self, Error> {
        let mut out = Self::default();
        let mut next = reader.byte()?;
        if next == id::PACKED {
            out.read_packed(reader, data, meter)?;
            next = reader.byte()?;
        }
        if next == id::FOLDERS {
            out.read_folders(reader, meter)?;
            next = reader.byte()?;
        }
        if next == id::PARTS {
            out.read_parts(reader, meter)?;
            next = reader.byte()?;
        } else {
            for (folder, at) in out.folders.iter().zip(0..out.folders.len()) {
                push(
                    &mut out.parts,
                    Part { folder: at, from: 0, size: folder.size(), sum: folder.sum },
                    meter,
                )?;
            }
        }
        if next == id::END { Ok(out) } else { Err(Error::Damaged("the list of streams")) }
    }

    fn read_packed(
        &mut self,
        reader: &mut Reader<'_>,
        data: &'a [u8],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let bad = Error::Damaged("the list of packed data");
        let from = usize::try_from(reader.number()?).map_err(|_e| Error::CutShort)?;
        let count = reader.number()?;
        let mut rest = data.get(from..).ok_or(Error::CutShort)?;
        let mut next = reader.byte()?;
        if next == id::SIZES {
            for _ in 0..count {
                let size = usize::try_from(reader.number()?).map_err(|_e| Error::CutShort)?;
                let (own, after) = rest.split_at_checked(size).ok_or(Error::CutShort)?;
                push(&mut self.packed, own, meter)?;
                rest = after;
            }
            next = reader.byte()?;
        }
        if next == id::SUMS {
            // (Of packed data. That of what it unpacks to says more.)
            sums(reader, self.packed.len(), meter, |_, _| ())?;
            next = reader.byte()?;
        }
        if next == id::END { Ok(()) } else { Err(bad) }
    }

    fn read_folders(&mut self, reader: &mut Reader<'_>, meter: &mut Meter) -> Result<(), Error> {
        let bad = "the list of folders";
        reader.expect(id::FOLDER, bad)?;
        let count = reader.number()?;
        reader.expect_here()?;
        let mut packed = 0usize;
        for _ in 0..count {
            meter.spend(1, FOLDER_WORK)?;
            push(&mut self.folders, Folder::read(reader, &mut packed)?, meter)?;
        }
        reader.expect(id::UNPACKED_SIZES, bad)?;
        for folder in &mut self.folders {
            for step in folder.steps.iter_mut().take(folder.count) {
                step.size = reader.number()?;
            }
        }
        let mut next = reader.byte()?;
        if next == id::SUMS {
            let folders = &mut self.folders;
            sums(reader, folders.len(), meter, |at, sum| {
                if let Some(folder) = folders.get_mut(at) {
                    folder.sum = Some(sum);
                }
            })?;
            next = reader.byte()?;
        }
        if next == id::END { Ok(()) } else { Err(Error::Damaged(bad)) }
    }

    fn read_parts(&mut self, reader: &mut Reader<'_>, meter: &mut Meter) -> Result<(), Error> {
        let bad = Error::Damaged("how folders are cut into files");
        let mut counts = Vec::new();
        let mut next = reader.byte()?;
        let has_counts = next == id::PART_COUNTS;
        for _ in &self.folders {
            push(&mut counts, if has_counts { reader.number()? } else { 1 }, meter)?;
        }
        if has_counts {
            next = reader.byte()?;
        }
        let has_sizes = next == id::SIZES;
        // (Those whose sum is known from the folder's are not told again.)
        let mut unknown = 0usize;
        for ((folder, count), at) in self.folders.iter().zip(&counts).zip(0..self.folders.len()) {
            let (mut from, all) = (0u64, folder.size());
            for i in 0..*count {
                // The last has what is left.
                let size = if i.wrapping_add(1) == *count {
                    all.saturating_sub(from)
                } else if has_sizes {
                    reader.number()?
                } else {
                    return Err(bad);
                };
                let end = from.checked_add(size).filter(|end| *end <= all).ok_or(bad)?;
                let sum = if *count == 1 { folder.sum } else { None };
                unknown = unknown.saturating_add(usize::from(sum.is_none()));
                push(&mut self.parts, Part { folder: at, from, size, sum }, meter)?;
                from = end;
            }
        }
        if has_sizes {
            next = reader.byte()?;
        }
        if next == id::SUMS {
            let mut told = self.parts.iter_mut().filter(|part| part.sum.is_none());
            let mut last = 0usize;
            sums(reader, unknown, meter, |at, sum| {
                // (Those without one are passed over.)
                let own = told.by_ref().nth(at.saturating_sub(last));
                last = at.saturating_add(1);
                if let Some(part) = own {
                    part.sum = Some(sum);
                }
            })?;
            next = reader.byte()?;
        }
        if next == id::END { Ok(()) } else { Err(bad) }
    }
}

/// Reads checksums for some of `count`, and gives each with the place of what it is for.
fn sums(
    reader: &mut Reader<'_>,
    count: usize,
    meter: &mut Meter,
    mut take: impl FnMut(usize, u32),
) -> Result<(), Error> {
    meter.spend(count, SMALL_WORK)?;
    let has = reader.bits_or_all(count)?;
    for at in (0..count).filter(|at| has.has(*at)) {
        take(at, u32::from_le_bytes(reader.take()?));
    }
    Ok(())
}
