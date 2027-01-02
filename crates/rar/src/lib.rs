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
//! RAR archives, read only: what is in them, what is odd about it, and their content.

mod bits;
mod blake;
mod filters;
mod head3;
mod head5;
mod list;
mod lz3;
mod lz5;
mod unpack;

pub use list::When;
use list::{List, Sum};
use paranoid_inflate::crc32;
use std::fmt;

/// Why an archive, or a file of it, is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// There is no beginning of an archive.
    NotRar,
    /// It is right, as far as is known here, and cannot be read here.
    Unsupported(&'static str),
    /// The archive ends before its head does, or before the data, or a volume is missing.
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
            Self::NotRar => f.write_str("not a RAR archive"),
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

impl From<paranoid_window::Error> for Error {
    fn from(error: paranoid_window::Error) -> Self {
        match error {
            paranoid_window::Error::TooFar => Self::Damaged("a copy from before the beginning"),
            paranoid_window::Error::TooMuch => Self::Sum,
            paranoid_window::Error::Limit => Self::Limit,
            paranoid_window::Error::OutOfMemory => Self::OutOfMemory,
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

/// What the caller allows.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// The most bytes that a block may unpack to.
    pub max_output: usize,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

/// Units for a byte that is made.
const MADE_WORK: u64 = 1;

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

    /// Charges so many units.
    #[inline]
    pub(crate) fn spend_units(&mut self, units: u64) -> Result<(), Error> {
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.allowed { Err(Error::WorkLimit) } else { Ok(()) }
    }

    /// Charges for bytes that were made, many of them at once.
    pub(crate) fn spend_made(&mut self, bytes: usize) -> Result<(), Error> {
        self.spend(bytes, MADE_WORK)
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
    /// Its name is not UTF-8 or UTF-16, as it should be: where its characters are not known, U+FFFD stands for them.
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
    /// It is an older state of a file that is there too.
    OldVersion,
    /// Not all of its data is there: the archive ends before, or a volume is missing.
    CutShort,
}

/// Which [`Oddity`]s a file has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Oddities(u32);

/// All there are, in the order of their bits.
const ALL: [Oddity; 11] = [
    Oddity::NoSum,
    Oddity::TwoKinds,
    Oddity::NotText,
    Oddity::Control,
    Oddity::Backslash,
    Oddity::LeadsOutside,
    Oddity::OddPart,
    Oddity::SameName,
    Oddity::FileAndFolder,
    Oddity::OldVersion,
    Oddity::CutShort,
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
    /// A link. Where it leads is [`Item::target`], or its content if that is none. Whoever makes one must look at where
    /// that is.
    Link,
    /// The same as another file of this archive, whose name is [`Item::target`].
    Same,
    /// Something else that Unix has: a device, a pipe.
    Special,
}

/// A file as it is kept here.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stored {
    /// Where its name is among all.
    name: (usize, usize),
    target: Option<(usize, usize)>,
    kind: Kind,
    size: u64,
    sum: Sum,
    /// Its block, and where it begins in that.
    block: Option<(usize, u64)>,
    when: Option<When>,
    permissions: Option<u16>,
    odd: Oddities,
}

/// An entry of an archive.
#[derive(Debug, Clone, Copy)]
pub struct Item<'a> {
    name: &'a str,
    target: Option<&'a str>,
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

    /// Where a link leads, or which other file this one is the same as ([`Kind`]). **Not fit to be followed.**
    #[must_use]
    pub fn target(&self) -> Option<&'a str> {
        self.target
    }

    /// How many bytes it has; [`u64::MAX`] if the archive does not say it.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.own.size
    }

    /// Which block of the archive it is packed in ([`Rar::block`]); None if it has no data.
    #[must_use]
    pub fn block(&self) -> Option<usize> {
        self.own.block.map(|own| own.0)
    }

    /// Cuts it out of what its block unpacked to, and compares its checksum if it has one.
    ///
    /// # Errors
    /// [`Error::Sum`], [`Error::CutShort`]; [`Error::Limit`] if not so much of the block is there.
    pub fn cut<'b>(&self, block: &'b [u8]) -> Result<&'b [u8], Error> {
        let Some((_, from)) = self.own.block else { return Ok(&[]) };
        let from = usize::try_from(from).ok().and_then(|from| block.get(from..));
        let own = from
            .zip(usize::try_from(self.own.size).ok())
            .and_then(|(from, size)| from.get(..size))
            .ok_or(Error::Limit)?;
        let is_right = match self.own.sum {
            Sum::None => true,
            Sum::Crc(sum) => sum == crc32(&[own]),
            Sum::Blake(sum) => sum == blake::blake2sp(own),
        };
        match is_right {
            true => Ok(own),
            false if self.own.odd.has(Oddity::CutShort) => Err(Error::CutShort),
            false => Err(Error::Sum),
        }
    }

    /// When it was changed.
    #[must_use]
    pub fn when(&self) -> Option<When> {
        self.own.when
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

/// What an archive of RAR 1.5 to 4 begins with, and one of RAR 5 to 7.
const OLD_MAGIC: [u8; 7] = *b"Rar!\x1A\x07\0";
const NEW_MAGIC: [u8; 8] = *b"Rar!\x1A\x07\x01\0";
/// How far from the beginning that may be, behind a program that unpacks it: RAR itself looks no farther than 1 MB.
const MOST_BEFORE: usize = 1 << 20;

/// Units for each byte that is looked at for the beginning; for each byte of a head, with its checksum and what is made of it;
/// for each byte of a name; and for how often names are compared for each binary digit of the number of files, and besides,
/// as in `paranoid-tar`.
const FIND_WORK: u64 = 4;
pub(crate) const HEAD_WORK: u64 = 20;
const TEXT_WORK: u64 = 8;
const COMPARED: u64 = 8;
const COMPARED_FIRST: u64 = 28;

/// An archive whose heads were read.
#[derive(Debug)]
pub struct Rar<'a> {
    list: List<'a>,
    problem: Option<Error>,
    spent: u64,
}

impl<'a> Rar<'a> {
    /// Reads the heads of an archive, of which `volumes` are all files in their order: mostly there is one.
    ///
    /// # Errors
    /// [`Error::NotRar`], and all others.
    pub fn open(volumes: &[&'a [u8]], limits: Limits) -> Result<Self, Error> {
        let mut meter = Meter { allowed: limits.max_work, spent: 0 };
        let mut out = Self { list: List::default(), problem: None, spent: 0 };
        if volumes.is_empty() {
            return Err(Error::NotRar);
        }
        for volume in volumes {
            let (rest, is_new) = find(volume, &mut meter)?;
            let read = if is_new { head5::read } else { head3::read };
            if let Err(why) = read(rest, &mut out.list, &mut meter) {
                // What was read before is right, as each head has a checksum.
                if out.list.items.is_empty() || matches!(why, Error::WorkLimit | Error::OutOfMemory)
                {
                    return Err(why);
                }
                out.problem = Some(why);
                break;
            }
        }
        out.list.finish();
        out.look_at_names(&mut meter)?;
        out.spent = meter.spent;
        Ok(out)
    }

    /// Marks what is odd about names, and those that are another's too.
    fn look_at_names(&mut self, meter: &mut Meter) -> Result<(), Error> {
        let digits = u64::from(usize::BITS.saturating_sub(self.list.items.len().leading_zeros()));
        let letters = self.list.names.len().saturating_add(self.list.items.len());
        meter.spend(
            letters,
            digits
                .saturating_mul(COMPARED)
                .saturating_add(COMPARED_FIRST)
                .saturating_add(TEXT_WORK),
        )?;
        let names = self.list.names.as_bytes();
        let name = |(from, to): (usize, usize)| names.get(from..to).unwrap_or_default();
        let mut order = Vec::new();
        order.try_reserve_exact(self.list.items.len()).map_err(|_e| Error::OutOfMemory)?;
        for (item, at) in self.list.items.iter_mut().zip(0..usize::MAX) {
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
            if let Some(item) = self.list.items.get_mut(a.0) {
                item.odd.add_if(Oddity::SameName, is_same);
                item.odd.add_if(Oddity::FileAndFolder, is_in && item.kind != Kind::Folder);
            }
            if let Some(item) = self.list.items.get_mut(b.0) {
                item.odd.add_if(Oddity::SameName, is_same);
            }
        }
        Ok(())
    }

    /// All entries, in the order of the archive.
    pub fn items(&self) -> impl Iterator<Item = Item<'_>> {
        let text = |(from, to): (usize, usize)| self.list.names.get(from..to).unwrap_or_default();
        self.list.items.iter().map(move |own| Item {
            name: text(own.name),
            target: own.target.map(text),
            own: *own,
        })
    }

    /// How many blocks there are. Files of a block are packed one after the other, and have to be unpacked together.
    #[must_use]
    pub fn blocks(&self) -> usize {
        self.list.blocks.len()
    }

    /// How many bytes a block unpacks to, as is said.
    #[must_use]
    pub fn block_size(&self, at: usize) -> Option<u64> {
        self.list.blocks.get(at).map(|block| block.size)
    }

    /// Unpacks a block, of which [`Item::cut`] cuts files, and compares their checksums.
    #[must_use]
    pub fn block(&self, at: usize, limits: Limits) -> Unpacked {
        let mut meter = Meter { allowed: limits.max_work, spent: 0 };
        let (data, problem) = unpack::block(&self.list, at, limits.max_output, &mut meter);
        Unpacked { data, problem, spent: meter.spent }
    }

    /// Why not all heads were read, if some were: the files that there are may not be all.
    #[must_use]
    pub fn problem(&self) -> Option<Error> {
        self.problem
    }

    /// How many units of work the heads took.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.spent
    }
}

/// What is behind the signature, and whether that is the newer one.
fn find<'a>(data: &'a [u8], meter: &mut Meter) -> Result<(&'a [u8], bool), Error> {
    let strip = |own: &'a [u8]| {
        own.strip_prefix(&NEW_MAGIC)
            .map(|rest| (rest, true))
            .or_else(|| own.strip_prefix(&OLD_MAGIC).map(|rest| (rest, false)))
    };
    if let Some(found) = strip(data) {
        return Ok(found);
    }
    let front = data.get(..MOST_BEFORE).unwrap_or(data);
    meter.spend(front.len(), FIND_WORK)?;
    let mut places = front.windows(4).zip(0..usize::MAX).filter(|own| own.0 == b"Rar!");
    places.find_map(|(_, at)| data.get(at..).and_then(strip)).ok_or(Error::NotRar)
}
