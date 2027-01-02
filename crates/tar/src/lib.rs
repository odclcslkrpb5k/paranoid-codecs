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
//! Tar archives, as they are found: those of the seventies, of POSIX (ustar, pax) and of GNU. What is odd in one is told, and
//! what cannot be told for sure is not read.
//!
//! [`Tar::open`] goes over the heads of all that is in an archive; the data stays where it is.

mod head;
mod pax;

use head::{BLOCK, Form, Head};
use pax::Pax;
use std::fmt;

/// Why an archive, or an entry of it, is not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// It does not begin with a head whose sum is right.
    NotATar,
    /// It is right, as far as is known here, and cannot be read here.
    Unsupported(&'static str),
    /// The archive ends before the data does.
    CutShort,
    /// More work than the caller allows.
    WorkLimit,
    /// Memory could not be reserved.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotATar => f.write_str("not a tar archive"),
            Self::Unsupported(what) => write!(f, "cannot be read here: {what}"),
            Self::CutShort => f.write_str("the archive ends before the data does"),
            Self::WorkLimit => f.write_str("the archive takes too much work"),
            Self::OutOfMemory => f.write_str("out of memory"),
        }
    }
}

impl std::error::Error for Error {}

/// Something that not every archive has, and that some programs take otherwise than others, or that one who unpacks an
/// archive should know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oddity {
    /// Of an archive: it does not end with a block of zeros, and may have been cut short.
    NoEnd,
    /// Of an archive: something stands behind its end.
    Behind,
    /// Of an archive: a head's sum is wrong, or its size is no number. What follows is not known.
    Broken,
    /// Of an archive: a name or a size is said for all entries at once, which is not followed.
    ForAll,
    /// Its data is not all there: it cannot be read.
    CutShort,
    /// It was stored without its holes, or is a part of a file: it cannot be read.
    Sparse,
    /// It is said twice, in two ways: its size in its head and before it. The one before it counts, here and for what follows.
    TwoSizes,
    /// It is a link, a folder or a device and has a size. No data is taken for it, here as by most programs.
    SizeWithoutData,
    /// A number of its head is none (its rights, owners or time), or what stands before it is not written as it should be.
    Number,
    /// Its name is not UTF-8: where its characters are not known, U+FFFD stands for them.
    NotText,
    /// Its name has a character that nobody sees (a control character).
    Control,
    /// Its name has `\\`, which parts folders for Windows, and not elsewhere.
    Backslash,
    /// Its name leads out of the folder that it is unpacked in: it begins at a root or a drive, or has a part `..`.
    LeadsOutside,
    /// Its name has a part that is empty, or `.` other than at the beginning, or that ends with a dot or a space.
    OddPart,
    /// Another entry has the same name, but for capitals of ASCII and parts that are empty or `.`. (The last counts where an
    /// archive was added to.)
    SameName,
    /// It is no folder, and its name is that of a folder with something in it.
    FileAndFolder,
}

/// Which [`Oddity`]s an archive or an entry has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Oddities(u32);

/// All there are, in the order of their bits.
const ALL: [Oddity; 16] = [
    Oddity::NoEnd,
    Oddity::Behind,
    Oddity::Broken,
    Oddity::ForAll,
    Oddity::CutShort,
    Oddity::Sparse,
    Oddity::TwoSizes,
    Oddity::SizeWithoutData,
    Oddity::Number,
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
    /// A link to a path ([`Item::target`]). Whoever makes one must look at where that is.
    Link,
    /// Another name of a file that came before ([`Item::target`]), by its name in the archive.
    HardLink,
    /// Something else that Unix has: a device, a pipe.
    Special,
    /// Something of a program's own, that is none of these: a label, a list of names.
    Other,
}

/// A name, which may stand in two pieces with a slash between them.
#[derive(Debug, Clone, Copy, Default)]
struct Name<'a> {
    before: &'a [u8],
    last: &'a [u8],
}

impl<'a> Name<'a> {
    fn whole(last: &'a [u8]) -> Self {
        Self { before: &[], last }
    }

    fn len(&self) -> usize {
        self.before.len().saturating_add(self.last.len()).saturating_add(1)
    }

    fn join(&self) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        out.try_reserve_exact(self.len()).map_err(|_e| Error::OutOfMemory)?;
        if !self.before.is_empty() {
            out.extend_from_slice(self.before);
            out.push(b'/');
        }
        out.extend_from_slice(self.last);
        Ok(out)
    }
}

/// An entry of an archive.
#[derive(Debug, Clone, Copy)]
pub struct Item<'a> {
    name: Name<'a>,
    target: &'a [u8],
    data: &'a [u8],
    size: u64,
    seconds: i64,
    owners: [u64; 2],
    mode: u16,
    kind: Kind,
    odd: Oddities,
}

impl<'a> Item<'a> {
    /// Its name as written.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn raw_name(&self) -> Result<Vec<u8>, Error> {
        self.name.join()
    }

    /// Its name as text ([`Oddity::NotText`]). **Not fit to make a file by**: that is [`Item::path`].
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn name(&self) -> Result<String, Error> {
        text(&self.name.join()?)
    }

    /// Where it belongs in the folder that the archive is unpacked in: parts between `/`, none of them empty, `.` or
    /// `..`, and without a root or a drive. None if the name is not fit for that ([`Oddity::LeadsOutside`],
    /// [`Oddity::Control`]), or nothing is left of it, as of `./`.
    ///
    /// A `\\` stays what it is, a character: on Windows it parts folders, and leads nowhere outside there. Names that Windows
    /// keeps for devices are not looked for, nor whether a part of the path is a link that was unpacked before.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn path(&self) -> Result<Option<String>, Error> {
        Ok(paranoid_paths::clean(&self.name()?, false))
    }

    /// What a link leads to, as written; nothing if it is none.
    #[must_use]
    pub fn target(&self) -> &'a [u8] {
        self.target
    }

    /// What it is.
    #[must_use]
    pub fn kind(&self) -> Kind {
        self.kind
    }

    /// How many bytes it has.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// What is in it.
    ///
    /// # Errors
    /// [`Error::Unsupported`] if it was stored without its holes, [`Error::CutShort`].
    pub fn data(&self) -> Result<&'a [u8], Error> {
        if self.odd.has(Oddity::Sparse) {
            return Err(Error::Unsupported("a file without its holes, or a part of one"));
        }
        if self.odd.has(Oddity::CutShort) { Err(Error::CutShort) } else { Ok(self.data) }
    }

    /// Who may do what with it, as Unix has it: nine bits, and three that run a program as another.
    #[must_use]
    pub fn permissions(&self) -> u16 {
        self.mode
    }

    /// The numbers of the user and the group that it belongs to.
    #[must_use]
    pub fn owners(&self) -> [u64; 2] {
        self.owners
    }

    /// When it was changed, in seconds from the beginning of 1970 in Greenwich.
    #[must_use]
    pub fn seconds(&self) -> i64 {
        self.seconds
    }

    /// What is odd about it.
    #[must_use]
    pub fn oddities(&self) -> Oddities {
        self.odd
    }
}

/// Bytes as text: what is no UTF-8 is replaced.
fn text(bytes: &[u8]) -> Result<String, Error> {
    let mut out = String::new();
    // A byte that is none takes three bytes at most.
    out.try_reserve_exact(bytes.len().saturating_mul(3)).map_err(|_e| Error::OutOfMemory)?;
    for chunk in bytes.utf8_chunks() {
        out.push_str(chunk.valid());
        if !chunk.invalid().is_empty() {
            out.push(char::REPLACEMENT_CHARACTER);
        }
    }
    Ok(out)
}

/// An archive whose heads were read.
#[derive(Debug)]
pub struct Tar<'a> {
    items: Vec<Item<'a>>,
    odd: Oddities,
    spent: u64,
}

/// The largest size that the digits of a head can say: with 0, what stands there if the size is said before it.
const LARGEST: u64 = 0o777_7777_7777;
/// Where a block that says where holes are has whether another follows.
const MORE_HOLES: usize = 504;
/// Units for a block that is read as a head.
const HEAD_WORK: u64 = 1500;
/// Units for each byte of names and of what stands before an entry, which are read a few times.
const TEXT_WORK: u64 = 8;
/// How often a name is compared for each binary digit of the number of entries: twice in a heap, in which there are two
/// names each time. And four times that, as parts are compared one by one, and as it takes three times as long when other programs use the memory too.
const COMPARED: u64 = 16;
/// How often a name is compared besides: when it is found out whether all are nearly in order.
const COMPARED_FIRST: u64 = 56;

/// What the caller allows, and what was used of it.
struct Meter {
    allowed: u64,
    spent: u64,
}

impl Meter {
    fn spend(&mut self, count: usize, each: u64) -> Result<(), Error> {
        let units = u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(each);
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.allowed { Err(Error::WorkLimit) } else { Ok(()) }
    }
}

/// What was said before an entry for it alone.
#[derive(Default)]
struct Before<'a> {
    name: Option<&'a [u8]>,
    target: Option<&'a [u8]>,
    own: Pax<'a>,
}

impl<'a> Tar<'a> {
    /// Reads the heads of all entries in `data`, and tells what is odd. `allowed` is in units of about a nanosecond, of which
    /// some 3,000 are for an entry, and more for long names.
    ///
    /// # Errors
    /// [`Error::NotATar`], [`Error::WorkLimit`], [`Error::OutOfMemory`].
    pub fn open(data: &'a [u8], allowed: u64) -> Result<Self, Error> {
        let mut meter = Meter { allowed, spent: 0 };
        let mut out = Self { items: Vec::new(), odd: Oddities::default(), spent: 0 };
        let (mut rest, mut all, mut before) = (data, Pax::default(), Before::default());
        let mut is_first = true;
        loop {
            meter.spend(1, HEAD_WORK)?;
            let Some((block, after)) = rest.split_first_chunk::<BLOCK>() else {
                out.odd.add_if(Oddity::NoEnd, true);
                break;
            };
            rest = after;
            if block.iter().all(|&b| b == 0) {
                meter.spend(rest.len() / 8, 1)?;
                out.odd.add_if(Oddity::Behind, !is_zero(rest));
                break;
            }
            let Some(head) = Head::read(block) else {
                if is_first {
                    return Err(Error::NotATar);
                }
                out.odd.add_if(Oddity::Broken, true);
                break;
            };
            is_first = false;
            let mut has_more_holes = head.has_more_holes;
            while has_more_holes {
                meter.spend(1, HEAD_WORK)?;
                // (If there are none left, the next step says so.)
                let Some((block, after)) = rest.split_first_chunk::<BLOCK>() else { break };
                has_more_holes = block.get(MORE_HOLES) != Some(&0);
                rest = after;
            }
            // The size that is said before an entry is for the entry, and not for another head before it.
            let size =
                if head.form.is_before() { head.size } else { before.own.size.or(head.size) };
            let size = size.filter(|_| head.form.is_before() || !before.own.has_bad_size);
            let Some(size) = size else {
                out.odd.add_if(Oddity::Broken, true);
                break;
            };
            let has_data = head.form.has_data();
            let (body, after, is_whole) = body(rest, if has_data { size } else { 0 });
            rest = after;
            match head.form {
                Form::All | Form::Next | Form::LongName | Form::LongTarget if !is_whole => {
                    out.odd.add_if(Oddity::NoEnd, true);
                    break;
                }
                Form::All => {
                    meter.spend(body.len(), TEXT_WORK)?;
                    all.read(body);
                    out.odd.add_if(Oddity::ForAll, all.take_own());
                }
                Form::Next => {
                    meter.spend(body.len(), TEXT_WORK)?;
                    before.own.read(body);
                }
                Form::LongName => before.name = Some(head::until_zero(body)),
                Form::LongTarget => before.target = Some(head::until_zero(body)),
                Form::Entry(kind) => {
                    let mut item = entry(&head, &before, &all, kind);
                    item.size = size;
                    item.data = body;
                    item.odd.add_if(Oddity::CutShort, !is_whole);
                    item.odd.add_if(Oddity::SizeWithoutData, !has_data && size != 0);
                    item.odd.add_if(
                        Oddity::TwoSizes,
                        head.size.is_some_and(|own| own != size && !matches!(own, 0 | LARGEST)),
                    );
                    meter.spend(item.name.len(), TEXT_WORK)?;
                    look_at(&mut item)?;
                    out.items.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
                    out.items.push(item);
                    before = Before::default();
                    if !is_whole {
                        out.odd.add_if(Oddity::NoEnd, true);
                        break;
                    }
                }
            }
        }
        out.look_at_names(&mut meter)?;
        out.spent = meter.spent;
        Ok(out)
    }

    /// Marks the names that are another's too, and those of files that have something in them.
    fn look_at_names(&mut self, meter: &mut Meter) -> Result<(), Error> {
        let digits = u64::from(usize::BITS.saturating_sub(self.items.len().leading_zeros()));
        let letters =
            self.items.iter().fold(0usize, |sum, item| sum.saturating_add(item.name.len()));
        meter.spend(letters, digits.saturating_mul(COMPARED).saturating_add(COMPARED_FIRST))?;
        // All names one behind the other, as most stand in two pieces; and where each ends.
        let (mut names, mut order) = (Vec::new(), Vec::new());
        names.try_reserve_exact(letters).map_err(|_e| Error::OutOfMemory)?;
        order.try_reserve_exact(self.items.len()).map_err(|_e| Error::OutOfMemory)?;
        for (item, i) in self.items.iter().zip(0..self.items.len()) {
            let from = names.len();
            if !item.name.before.is_empty() {
                names.extend_from_slice(item.name.before);
                names.push(b'/');
            }
            names.extend_from_slice(item.name.last);
            order.push((i, from, names.len()));
        }
        let name = |&(_, from, to): &(usize, usize, usize)| names.get(from..to).unwrap_or_default();
        paranoid_unicode::sort(&mut order, |a, b| paranoid_paths::order(name(a), name(b)).is_le());
        for (a, b) in order.iter().zip(order.iter().skip(1)) {
            let (is_same, is_in) = paranoid_paths::compare(name(a), name(b));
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

    /// All entries, in the order of the archive.
    #[must_use]
    pub fn items(&self) -> &[Item<'a>] {
        &self.items
    }

    /// What is odd about the archive; its entries have their own ([`Item::oddities`]).
    #[must_use]
    pub fn oddities(&self) -> Oddities {
        self.odd
    }

    /// How many units of work it took.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.spent
    }
}

/// Whether there is nothing but zeros.
fn is_zero(data: &[u8]) -> bool {
    let (words, rest) = data.as_chunks::<8>();
    words.iter().all(|word| *word == [0; 8]) && rest.iter().all(|&b| b == 0)
}

/// The first `size` bytes, what comes behind the block that they end in, and whether all of them are there.
fn body(rest: &[u8], size: u64) -> (&[u8], &[u8], bool) {
    let size = usize::try_from(size).unwrap_or(usize::MAX);
    let Some(body) = rest.get(..size) else { return (rest, &[], false) };
    // (The last block may lack what fills it up.)
    let filled = size.checked_next_multiple_of(BLOCK).unwrap_or(usize::MAX);
    (body, rest.get(filled..).unwrap_or_default(), true)
}

/// An entry of its head and of what was said before it, but for its data.
fn entry<'a>(head: &Head<'a>, before: &Before<'a>, all: &Pax<'a>, kind: Kind) -> Item<'a> {
    let own = &before.own;
    let name =
        own.path.or(before.name).map_or(Name { before: head.prefix, last: head.name }, Name::whole);
    let is_link = matches!(kind, Kind::Link | Kind::HardLink);
    let target = own.target.or(before.target).unwrap_or(head.target);
    let mut odd = Oddities::default();
    let number = |own: Option<u64>, all: Option<u64>, head: Option<u64>| own.or(all).or(head);
    let user = number(own.user, all.user, head.user);
    let group = number(own.group, all.group, head.group);
    let seconds = own.seconds.or(all.seconds).or(head.seconds);
    let is_odd = own.is_odd || [user, group, head.mode].contains(&None) || seconds.is_none();
    odd.add_if(Oddity::Number, is_odd);
    odd.add_if(Oddity::Sparse, head.is_sparse || own.is_sparse);
    // In the archives of the seventies a slash at the end made a folder.
    let is_folder = kind == Kind::File && name.last.ends_with(b"/");
    let [low, high, ..] = head.mode.unwrap_or(0).to_le_bytes();
    Item {
        name,
        target: if is_link { target } else { &[] },
        data: &[],
        size: 0,
        seconds: seconds.unwrap_or(0),
        owners: [user.unwrap_or(0), group.unwrap_or(0)],
        mode: u16::from_le_bytes([low, high]) & 0o7777,
        kind: if is_folder { Kind::Folder } else { kind },
        odd,
    }
}

/// Marks what is odd about an entry's name.
fn look_at(item: &mut Item<'_>) -> Result<(), Error> {
    let name = item.name.join()?;
    // Many archives begin each name with `./`, or have that as a folder.
    let inner = name.strip_prefix(b"./").unwrap_or(&name);
    let seen = paranoid_paths::look(&name);
    let has_odd_part =
        if inner.is_empty() { name.is_empty() } else { paranoid_paths::look(inner).has_odd_part };
    item.odd.add_if(Oddity::NotText, str::from_utf8(&name).is_err());
    item.odd.add_if(Oddity::Control, seen.has_control);
    item.odd.add_if(Oddity::Backslash, seen.has_backslash);
    item.odd.add_if(Oddity::LeadsOutside, seen.leads_outside);
    item.odd.add_if(Oddity::OddPart, has_odd_part);
    Ok(())
}
