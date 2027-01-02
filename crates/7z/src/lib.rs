#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! 7z archives: what is in them, what is odd about it, and their content.

mod files;
mod head;
mod steps;

use head::{Part, Reader, Streams, id};
use paranoid_inflate::crc32;
use std::fmt;

/// Why an archive, or a file of it, is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It does not begin as 7z does.
    NotSevenZip,
    /// It is right, as far as is known here, and cannot be read here.
    Unsupported(&'static str),
    /// The archive ends before its head does, or before the data.
    CutShort,
    /// It is damaged: what is wrong with it.
    Damaged(&'static str),
    /// What was unpacked has another checksum or another size than is said.
    Sum,
    /// It unpacks to more than the limit.
    Limit,
    /// More work than the caller allows.
    WorkLimit,
    /// Memory could not be reserved.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotSevenZip => f.write_str("not a 7z archive"),
            Self::Unsupported(what) => write!(f, "cannot be read here: {what}"),
            Self::CutShort => f.write_str("the archive ends too early"),
            Self::Damaged(what) => write!(f, "damaged: {what}"),
            Self::Sum => f.write_str("the checksum or the size is another"),
            Self::Limit => f.write_str("more than the limit"),
            Self::WorkLimit => f.write_str("it takes too much work"),
            Self::OutOfMemory => f.write_str("out of memory"),
        }
    }
}

impl std::error::Error for Error {}

impl From<paranoid_lzma::Error> for Error {
    fn from(error: paranoid_lzma::Error) -> Self {
        match error {
            paranoid_lzma::Error::NotLzma => Self::Damaged("packed data"),
            paranoid_lzma::Error::Unsupported(what) => Self::Unsupported(what),
            paranoid_lzma::Error::Damaged(what) => Self::Damaged(what),
            // (What is packed has its own end, so this is no sign that the archive has been cut.)
            paranoid_lzma::Error::CutShort => Self::Damaged("packed data ends too early"),
            // (The limit is the size that is said.)
            paranoid_lzma::Error::Sum | paranoid_lzma::Error::Limit => Self::Sum,
            paranoid_lzma::Error::WorkLimit => Self::WorkLimit,
            paranoid_lzma::Error::OutOfMemory => Self::OutOfMemory,
        }
    }
}

impl From<paranoid_bzip2::Error> for Error {
    fn from(error: paranoid_bzip2::Error) -> Self {
        match error {
            paranoid_bzip2::Error::NotBzip2 => Self::Damaged("packed data"),
            paranoid_bzip2::Error::Unsupported(what) => Self::Unsupported(what),
            paranoid_bzip2::Error::Damaged(what) => Self::Damaged(what),
            // (What is packed has its own end, so this is no sign that the archive has been cut.)
            paranoid_bzip2::Error::CutShort => Self::Damaged("packed data ends too early"),
            // (The limit is the size that is said.)
            paranoid_bzip2::Error::Sum | paranoid_bzip2::Error::Limit => Self::Sum,
            paranoid_bzip2::Error::WorkLimit => Self::WorkLimit,
            paranoid_bzip2::Error::OutOfMemory => Self::OutOfMemory,
        }
    }
}

impl From<paranoid_ppmd::Error> for Error {
    fn from(error: paranoid_ppmd::Error) -> Self {
        match error {
            paranoid_ppmd::Error::Damaged(what) => Self::Damaged(what),
            // (What is packed has its own end, so this is no sign that the archive has been cut.)
            paranoid_ppmd::Error::CutShort => Self::Damaged("packed data ends too early"),
            paranoid_ppmd::Error::Limit => Self::Limit,
            paranoid_ppmd::Error::WorkLimit => Self::WorkLimit,
            paranoid_ppmd::Error::OutOfMemory => Self::OutOfMemory,
        }
    }
}

impl From<paranoid_zstd::Error> for Error {
    fn from(error: paranoid_zstd::Error) -> Self {
        match error {
            paranoid_zstd::Error::NotZstd => Self::Damaged("packed data"),
            paranoid_zstd::Error::Unsupported(what) => Self::Unsupported(what),
            paranoid_zstd::Error::Damaged(what) => Self::Damaged(what),
            // (What is packed has its own end, so this is no sign that the archive has been cut.)
            paranoid_zstd::Error::CutShort => Self::Damaged("packed data ends too early"),
            // (The limit is the size that is said.)
            paranoid_zstd::Error::Sum | paranoid_zstd::Error::Limit => Self::Sum,
            paranoid_zstd::Error::WorkLimit => Self::WorkLimit,
            paranoid_zstd::Error::OutOfMemory => Self::OutOfMemory,
        }
    }
}

impl From<paranoid_inflate::Error> for Error {
    fn from(error: paranoid_inflate::Error) -> Self {
        match error {
            paranoid_inflate::Error::OutputLimit { .. } => Self::Sum,
            paranoid_inflate::Error::WorkLimit => Self::WorkLimit,
            paranoid_inflate::Error::AllocationFailed => Self::OutOfMemory,
            paranoid_inflate::Error::Truncated
            | paranoid_inflate::Error::BadBlockType
            | paranoid_inflate::Error::StoredLengthMismatch
            | paranoid_inflate::Error::BadCodeLengths
            | paranoid_inflate::Error::BadSymbol
            | paranoid_inflate::Error::DistanceTooFar { .. }
            | paranoid_inflate::Error::BadZlibHeader
            | paranoid_inflate::Error::PresetDictionary
            | paranoid_inflate::Error::ChecksumMismatch { .. } => Self::Damaged("packed data"),
        }
    }
}

/// What the caller allows.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most bytes that a step of unpacking may make. There are at most eight steps, and two to five in most archives.
    pub max_output: usize,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

/// What may still be done.
#[derive(Debug)]
pub(crate) struct Meter {
    allowed: u64,
    spent: u64,
}

impl Meter {
    /// Charges `each` for so many.
    #[inline]
    pub(crate) fn spend(&mut self, count: usize, each: u64) -> Result<(), Error> {
        let units = u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(each);
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.allowed { Err(Error::WorkLimit) } else { Ok(()) }
    }

    /// How much is left.
    pub(crate) fn left(&self) -> u64 {
        self.allowed.saturating_sub(self.spent)
    }
}

/// Something that not every file has, and that one who unpacks an archive should know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oddity {
    /// It has no checksum: nobody can say whether its data is right.
    NoSum,
    /// It is a folder by one thing that is said of it, and not by another.
    TwoKinds,
    /// Its name is not UTF-16: where its characters are not known, U+FFFD stands for them.
    NotText,
    /// Its name has a character that nobody sees (a control character).
    Control,
    /// Its name has `\\`, which parts folders for Windows, and not elsewhere.
    Backslash,
    /// Its name leads out of the folder that it is unpacked in: it begins at a root or a drive, or has a part `..`.
    LeadsOutside,
    /// Its name has a part that is empty or `.`, or that ends with a dot or a space.
    OddPart,
    /// Another has the same name, but for capitals of ASCII and parts that are empty or `.`.
    SameName,
    /// It is no folder, and its name is that of a folder with something in it.
    FileAndFolder,
}

/// Which [`Oddity`]s a file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Oddities(u32);

/// All there are, in the order of their bits.
const ALL: [Oddity; 9] = [
    Oddity::NoSum,
    Oddity::TwoKinds,
    Oddity::NotText,
    Oddity::Control,
    Oddity::Backslash,
    Oddity::LeadsOutside,
    Oddity::OddPart,
    Oddity::SameName,
    Oddity::FileAndFolder,
];

impl Oddities {
    fn bit(one: Oddity) -> u32 {
        let found = ALL.iter().zip(0u32..32).find(|(own, _)| **own == one);
        found.map_or(0, |(_, at)| 1u32.rotate_left(at))
    }

    /// Whether `one` is among them.
    #[must_use]
    pub fn has(self, one: Oddity) -> bool {
        self.0 & Self::bit(one) != 0
    }

    /// Whether there are none.
    #[must_use]
    pub fn is_none(self) -> bool {
        self.0 == 0
    }

    /// All of them.
    pub fn iter(self) -> impl Iterator<Item = Oddity> {
        ALL.into_iter().filter(move |&one| self.has(one))
    }

    fn add_if(&mut self, one: Oddity, is_so: bool) {
        if is_so {
            self.0 |= Self::bit(one);
        }
    }
}

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A file.
    File,
    /// A folder.
    Folder,
    /// A link: its content is the path that it leads to. Whoever makes one must look at where that is.
    Link,
    /// Something else that Unix has: a device, a pipe.
    Special,
    /// No file, but a word that one of this name is to be deleted, in an archive of changes.
    Deleted,
}

/// A file as it is kept here.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stored {
    /// Where its name is among all.
    name: (usize, usize),
    kind: Kind,
    part: Option<Part>,
    seconds: Option<i64>,
    permissions: Option<u16>,
    odd: Oddities,
}

/// An entry of an archive.
#[derive(Debug, Clone, Copy)]
pub struct Item<'a> {
    name: &'a str,
    own: Stored,
}

impl<'a> Item<'a> {
    /// Its name as text ([`Oddity::NotText`]). **Not fit to make a file by**: that is [`Item::path`].
    #[must_use]
    pub fn name(&self) -> &'a str {
        self.name
    }

    /// Where it belongs in the folder that the archive is unpacked in: parts between `/`, none of them empty, `.` or
    /// `..`, and without a root or a drive. None if the name is not fit for that ([`Oddity::LeadsOutside`],
    /// [`Oddity::Control`]), or nothing is left of it.
    ///
    /// Names that Windows keeps for devices are not looked for, nor whether a part of the path is a link that was unpacked
    /// before.
    #[must_use]
    pub fn path(&self) -> Option<String> {
        paranoid_paths::clean(self.name, true)
    }

    /// What it is.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.own.kind
    }

    /// How many bytes it has.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.own.part.map_or(0, |part| part.size)
    }

    /// Which block of the archive it is packed in ([`SevenZip::block`]); None if it has no data.
    #[must_use]
    pub fn block(&self) -> Option<usize> {
        self.own.part.map(|part| part.folder)
    }

    /// Cuts it out of what its block unpacked to, and compares its checksum if it has one.
    ///
    /// # Errors
    /// [`Error::Sum`]; [`Error::Limit`] if not so much of the block is there.
    pub fn cut<'b>(&self, block: &'b [u8]) -> Result<&'b [u8], Error> {
        let Some(part) = self.own.part else { return Ok(&[]) };
        let from = usize::try_from(part.from).ok().and_then(|from| block.get(from..));
        let own = from
            .zip(usize::try_from(part.size).ok())
            .and_then(|(from, size)| from.get(..size))
            .ok_or(Error::Limit)?;
        if part.sum.is_some_and(|sum| sum != crc32(&[own])) { Err(Error::Sum) } else { Ok(own) }
    }

    /// When it was changed, in seconds from the beginning of 1970 in Greenwich.
    #[must_use]
    pub fn seconds(&self) -> Option<i64> {
        self.own.seconds
    }

    /// Who may do what with it, if it was packed on Unix: nine bits, and three that run a program as another.
    #[must_use]
    pub fn permissions(&self) -> Option<u16> {
        self.own.permissions
    }

    /// What is odd about it.
    #[must_use]
    pub fn oddities(&self) -> Oddities {
        self.own.odd
    }
}

/// What came of unpacking a block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpacked {
    /// What was unpacked, up to the problem if there is one and that is known.
    pub data: Vec<u8>,
    /// Why it ended before the end.
    pub problem: Option<Error>,
    /// The work it took.
    pub spent: u64,
}

/// What an archive begins with.
const MAGIC: [u8; 6] = [b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C];
/// How often a head may be packed in another: 7-Zip does it once.
const MOST_HEADS: usize = 4;

/// Units for each byte of a head, for its checksum; for each byte of a name; and for how often names are compared for each
/// binary digit of the number of files, and besides, as in `paranoid-tar`.
const SUM_WORK: u64 = 2;
const TEXT_WORK: u64 = 8;
const COMPARED: u64 = 8;
const COMPARED_FIRST: u64 = 28;

/// An archive whose head was read.
#[derive(Debug)]
pub struct SevenZip<'a> {
    streams: Streams<'a>,
    items: Vec<Stored>,
    names: String,
    spent: u64,
}

impl<'a> SevenZip<'a> {
    /// Reads the head of an archive, which is unpacked for that if need be, within `limits`.
    ///
    /// # Errors
    /// [`Error::NotSevenZip`], and all others.
    pub fn open(data: &'a [u8], limits: Limits) -> Result<Self, Error> {
        let mut meter = Meter { allowed: limits.max_work, spent: 0 };
        let rest = data.strip_prefix(&MAGIC).ok_or(Error::NotSevenZip)?;
        // The version: 0, and a smaller number that says nothing of use. Then a sum of the 20 bytes that follow it.
        let ([major, _, sum @ ..], rest) = rest.split_first_chunk::<6>().ok_or(Error::CutShort)?;
        let (begin, rest) = rest.split_first_chunk::<20>().ok_or(Error::CutShort)?;
        if *major != 0 {
            return Err(Error::Unsupported("a version that is not known"));
        }
        if crc32(&[begin]) != u32::from_le_bytes(*sum) {
            return Err(Error::Damaged("the checksum of the beginning"));
        }
        let mut reader = Reader { rest: begin };
        let (from, size) = (u64::from_le_bytes(reader.take()?), u64::from_le_bytes(reader.take()?));
        let sum = u32::from_le_bytes(reader.take()?);
        let mut out =
            Self { streams: Streams::default(), items: Vec::new(), names: String::new(), spent: 0 };
        if size == 0 {
            // Nothing is in it.
            return Ok(out);
        }
        let from = usize::try_from(from).ok().and_then(|from| rest.get(from..));
        let head = from
            .zip(usize::try_from(size).ok())
            .and_then(|(from, size)| from.get(..size))
            .ok_or(Error::CutShort)?;
        meter.spend(head.len(), SUM_WORK)?;
        if crc32(&[head]) != sum {
            return Err(Error::Damaged("the checksum of the head"));
        }
        // A head that is packed has another in it.
        let mut unpacked: Vec<u8> = Vec::new();
        for turn in 0..=MOST_HEADS {
            let mut reader = Reader { rest: if turn == 0 { head } else { &unpacked } };
            match reader.byte()? {
                id::HEADER => {
                    out.read(&mut reader, rest, &mut meter)?;
                    out.spent = meter.spent;
                    return Ok(out);
                }
                id::PACKED_HEADER => {
                    let streams = Streams::read(&mut reader, rest, &mut meter)?;
                    if streams.folders.len() != 1 {
                        return Err(Error::Damaged("a packed head"));
                    }
                    let made = block(&streams, 0, limits.max_output, &mut meter)?;
                    if let Some(problem) = made.1 {
                        return Err(problem);
                    }
                    unpacked = made.0;
                }
                _ => return Err(Error::Damaged("the head")),
            }
        }
        Err(Error::Damaged("heads within heads"))
    }

    fn read(
        &mut self,
        reader: &mut Reader<'_>,
        data: &'a [u8],
        meter: &mut Meter,
    ) -> Result<(), Error> {
        let mut next = reader.byte()?;
        if next == id::ARCHIVE {
            while reader.byte()? != id::END {
                let size = reader.number()?;
                reader.bytes(size)?;
            }
            next = reader.byte()?;
        }
        if next == id::MORE_STREAMS {
            return Err(Error::Unsupported("a part of the head that is elsewhere"));
        }
        if next == id::STREAMS {
            self.streams = Streams::read(reader, data, meter)?;
            next = reader.byte()?;
        }
        if next == id::FILES {
            (self.items, self.names) = files::read(reader, &self.streams.parts, meter)?;
            next = reader.byte()?;
        }
        if next != id::END {
            return Err(Error::Damaged("the head"));
        }
        self.look_at_names(meter)
    }

    /// Marks what is odd about names, and those that are another's too.
    fn look_at_names(&mut self, meter: &mut Meter) -> Result<(), Error> {
        let digits = u64::from(usize::BITS.saturating_sub(self.items.len().leading_zeros()));
        let letters = self.names.len().saturating_add(self.items.len());
        meter.spend(
            letters,
            digits
                .saturating_mul(COMPARED)
                .saturating_add(COMPARED_FIRST)
                .saturating_add(TEXT_WORK),
        )?;
        let names = self.names.as_bytes();
        let name = |(from, to): (usize, usize)| names.get(from..to).unwrap_or_default();
        let mut order = Vec::new();
        order.try_reserve_exact(self.items.len()).map_err(|_e| Error::OutOfMemory)?;
        for (item, at) in self.items.iter_mut().zip(0usize..) {
            let seen = paranoid_paths::look(name(item.name));
            item.odd.add_if(Oddity::Control, seen.has_control);
            item.odd.add_if(Oddity::Backslash, seen.has_backslash);
            item.odd.add_if(Oddity::LeadsOutside, seen.leads_outside);
            item.odd.add_if(Oddity::OddPart, seen.has_odd_part);
            order.push((at, item.name));
        }
        paranoid_unicode::sort(&mut order, |a, b| {
            paranoid_paths::order(name(a.1), name(b.1)).is_le()
        });
        for (a, b) in order.iter().zip(order.iter().skip(1)) {
            let (is_same, is_in) = paranoid_paths::compare(name(a.1), name(b.1));
            if let Some(item) = self.items.get_mut(a.0) {
                item.odd.add_if(Oddity::SameName, is_same);
                item.odd.add_if(Oddity::FileAndFolder, is_in && item.kind != Kind::Folder);
            }
            if let Some(item) = self.items.get_mut(b.0) {
                item.odd.add_if(Oddity::SameName, is_same);
            }
        }
        Ok(())
    }

    /// All entries, in the order of the archive. Those of one block are behind each other.
    pub fn items(&self) -> impl Iterator<Item = Item<'_>> {
        self.items.iter().map(|own| Item {
            name: self.names.get(own.name.0..own.name.1).unwrap_or_default(),
            own: *own,
        })
    }

    /// How many blocks there are. Files of a block are packed together, and have to be unpacked together.
    #[must_use]
    pub fn blocks(&self) -> usize {
        self.streams.folders.len()
    }

    /// How many bytes a block unpacks to, as is said.
    #[must_use]
    pub fn block_size(&self, at: usize) -> Option<u64> {
        self.streams.folders.get(at).map(head::Folder::size)
    }

    /// Unpacks a block, of which [`Item::cut`] cuts files. Its checksum is compared, if it has one.
    #[must_use]
    pub fn block(&self, at: usize, limits: Limits) -> Unpacked {
        let mut meter = Meter { allowed: limits.max_work, spent: 0 };
        let (data, problem) = block(&self.streams, at, limits.max_output, &mut meter)
            .unwrap_or_else(|error| (Vec::new(), Some(error)));
        Unpacked { data, problem, spent: meter.spent }
    }

    /// How many units of work the head took.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.spent
    }
}

fn block(
    streams: &Streams<'_>,
    at: usize,
    most: usize,
    meter: &mut Meter,
) -> Result<(Vec<u8>, Option<Error>), Error> {
    let folder = streams.folders.get(at).ok_or(Error::Damaged("there is no such block"))?;
    let (data, mut problem) = steps::unpack(streams, folder, most, meter)?;
    if let (None, Some(sum)) = (problem, folder.sum) {
        meter.spend(data.len(), SUM_WORK)?;
        if sum != crc32(&[&data]) {
            problem = Some(Error::Sum);
        }
    }
    Ok((data, problem))
}
