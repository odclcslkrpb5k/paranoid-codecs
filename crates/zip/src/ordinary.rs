//! Ordinary archives, as people send each other: what is odd in one is told, and not a reason to refuse it.
//!
//! Where an archive says a thing in two ways, the directory counts, as it does for most programs, and the entry is marked
//! ([`Oddity`]). Nothing here makes [`crate::Archive`] any milder: the two share no choice.

use crate::directory::{IN_64_32, SIZES_FOLLOW, u64_le};
use crate::reader::Reader;
use crate::{Entry, Error, Meter, Method, path};

/// Something that not every archive has, and that some programs take otherwise than others, or that one who unpacks an
/// archive should know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Oddity {
    /// Of an archive: something stands before its first entry, as a program that unpacks it.
    Before,
    /// Of an archive: something stands behind its end.
    Behind,
    /// Of an archive: there are bytes that no entry has ([`Ordinary::unclaimed`]).
    Unclaimed,
    /// Of an archive: it has more than one record that may be its end, and the last was taken.
    TwoEnds,
    /// Of an archive: its end record and that in 64 bits disagree, and the first was taken.
    EndsDisagree,
    /// Of an archive: its directory holds more or fewer entries than it says, or something that is none.
    Directory,
    /// The header beside the data says something else than the directory.
    HeadersDisagree,
    /// There is no header or no data where the directory says: it cannot be read.
    NoData,
    /// It shares bytes with another entry: it cannot be read, as by this a small archive can hold any amount.
    Overlaps,
    /// It is encrypted: it cannot be read.
    Encrypted,
    /// It is packed in a way that is not known here: it cannot be read.
    Packing,
    /// Its extra fields are cut short, or its second name belongs to another name.
    Extra,
    /// Its name has a character that nobody sees (a control character).
    Control,
    /// Its name has `\`, which parts folders for some programs and not for others.
    Backslash,
    /// Its name leads out of the folder that it is unpacked in: it begins at a root or a drive, or has a part `..`.
    LeadsOutside,
    /// Its name has a part that is empty or `.`, or ends with a dot or a space, which some systems leave out.
    OddPart,
    /// Another entry has the same name, but for capitals of ASCII and parts that are empty or `.`.
    SameName,
    /// It is a file, and its name is that of a folder with something in it.
    FileAndFolder,
}

/// Which [`Oddity`]s an archive or an entry has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Oddities(u32);

/// All there are, in the order of their bits.
const ALL: [Oddity; 18] = [
    Oddity::Before,
    Oddity::Behind,
    Oddity::Unclaimed,
    Oddity::TwoEnds,
    Oddity::EndsDisagree,
    Oddity::Directory,
    Oddity::HeadersDisagree,
    Oddity::NoData,
    Oddity::Overlaps,
    Oddity::Encrypted,
    Oddity::Packing,
    Oddity::Extra,
    Oddity::Control,
    Oddity::Backslash,
    Oddity::LeadsOutside,
    Oddity::OddPart,
    Oddity::SameName,
    Oddity::FileAndFolder,
];

impl Oddities {
    fn bit(one: Oddity) -> u32 {
        ALL.iter()
            .zip(0u32..32)
            .find(|(own, _)| **own == one)
            .map_or(0, |(_, at)| 1u32.rotate_left(at))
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

    pub(crate) fn add(&mut self, one: Oddity) {
        self.0 |= Self::bit(one);
    }

    fn add_if(&mut self, one: Oddity, is_so: bool) {
        if is_so {
            self.add(one);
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
    /// A link: what it holds is the path that it leads to. Whoever makes one must look at where that is.
    Link,
    /// Something else that Unix has: a device, a pipe.
    Special,
}

/// When an entry was changed, as MS-DOS has it: in the time of an unknown place, to two seconds, and with numbers that
/// may be none of a calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Time {
    /// 1980 to 2107.
    pub year: u16,
    /// 0 to 15.
    pub month: u8,
    /// 0 to 31.
    pub day: u8,
    /// 0 to 31.
    pub hour: u8,
    /// 0 to 63.
    pub minute: u8,
    /// 0 to 62.
    pub second: u8,
}

/// An entry of an ordinary archive, as the directory has it.
#[derive(Debug, Clone, Copy)]
pub struct Item<'a> {
    name: &'a [u8],
    /// The name in UTF-8 beside it, which belongs to it.
    second_name: Option<&'a [u8]>,
    comment: &'a [u8],
    packed: &'a [u8],
    packed_size: u64,
    size: u64,
    /// Where its own header is, from the first byte of the data.
    at: u64,
    /// Where its data ends, or where its header begins if it has none.
    end: u64,
    /// Seconds from the beginning of 1970.
    seconds: Option<i32>,
    crc: u32,
    attributes: u32,
    /// Date and time of MS-DOS.
    when: [u16; 2],
    flags: u16,
    method: u16,
    /// The system it was made on (APPNOTE 4.4.2).
    system: u8,
    odd: Oddities,
}

/// The flag that a name is UTF-8.
const IS_UTF8: u16 = 1 << 11;
/// The flags of encryption: of the data, the strong one, and that of the directory.
const ENCRYPTED: u16 = 1 | 1 << 6 | 1 << 13;
/// The systems whose attributes have the kind of a file of Unix: Unix, and OS X.
const UNIX: [u8; 2] = [3, 19];

/// The `count` bits of `value` from bit `from`.
fn bits(value: u16, from: u32, count: u32) -> u8 {
    let rest = value.checked_shr(from).unwrap_or(0);
    let mask = u8::MAX.checked_shr(8u32.saturating_sub(count)).unwrap_or(0);
    let [low, _] = rest.to_le_bytes();
    low & mask
}

impl<'a> Item<'a> {
    /// Its name as written, in any encoding.
    #[must_use]
    pub fn raw_name(&self) -> &'a [u8] {
        self.name
    }

    /// Its name: UTF-8 if it is that, whether it is said or not, and else the characters of the first IBM PC, which the
    /// format means. **Not fit to make a file by**: that is [`Item::path`].
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn name(&self) -> Result<String, Error> {
        path::text(self.best_name())
    }

    /// Where it belongs in the folder that the archive is unpacked in: parts between `/`, none of them empty, `.` or
    /// `..`, and without a root or a drive. None if the name is not fit for that ([`Oddity::LeadsOutside`],
    /// [`Oddity::Control`]), or nothing is left of it.
    ///
    /// The names that Windows keeps for devices (`CON`, `NUL`) are not looked for, nor whether a part of the path is a link
    /// that was unpacked before.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn path(&self) -> Result<Option<String>, Error> {
        Ok(paranoid_paths::clean(&self.name()?, true))
    }

    fn best_name(&self) -> &'a [u8] {
        self.second_name.unwrap_or(self.name)
    }

    /// What is written about it, in any encoding.
    #[must_use]
    pub fn comment(&self) -> &'a [u8] {
        self.comment
    }

    /// How many bytes it says that it unpacks to.
    #[must_use]
    pub fn size(&self) -> u64 {
        self.size
    }

    /// How many bytes it says that it takes.
    #[must_use]
    pub fn packed_size(&self) -> u64 {
        self.packed_size
    }

    /// The number of the way it is packed (APPNOTE 4.4.5): 0, 8, 9, 12, 14, 20, 93 and 95 can be read.
    #[must_use]
    pub fn method(&self) -> u16 {
        self.method
    }

    /// What it is, by its attributes and its name.
    #[must_use]
    pub fn kind(&self) -> Kind {
        // The kind of file of Unix is the highest four of 32 bits.
        let of_unix = if UNIX.contains(&self.system) { self.attributes >> 28 } else { 0 };
        match of_unix {
            0xA => Kind::Link,
            0x4 => Kind::Folder,
            0 | 0x8 => {
                // MS-DOS marks a folder with this bit.
                let is_marked = of_unix == 0 && self.attributes & 0x10 != 0;
                if is_marked || self.name.ends_with(b"/") { Kind::Folder } else { Kind::File }
            }
            _ => Kind::Special,
        }
    }

    /// Who may do what with it, as Unix has it (nine bits, and three that run a program as another), if it was made there.
    #[must_use]
    pub fn permissions(&self) -> Option<u16> {
        let [_, _, low, high] = self.attributes.to_le_bytes();
        let is_told = UNIX.contains(&self.system) && (low, high) != (0, 0);
        is_told.then(|| u16::from_le_bytes([low, high]) & 0o7777)
    }

    /// When it was changed.
    #[must_use]
    pub fn time(&self) -> Time {
        let [time, date] = self.when;
        Time {
            year: u16::from(bits(date, 9, 7)).saturating_add(1980),
            month: bits(date, 5, 4),
            day: bits(date, 0, 5),
            hour: bits(time, 11, 5),
            minute: bits(time, 5, 6),
            second: bits(time, 0, 5).saturating_mul(2),
        }
    }

    /// When it was changed, in seconds from the beginning of 1970 in Greenwich, if it says so.
    #[must_use]
    pub fn seconds(&self) -> Option<i32> {
        self.seconds
    }

    /// What is odd about it.
    #[must_use]
    pub fn oddities(&self) -> Oddities {
        self.odd
    }
}

/// An archive of any kind, whose directory was read.
#[derive(Debug)]
pub struct Ordinary<'a> {
    items: Vec<Item<'a>>,
    comment: &'a [u8],
    unclaimed: u64,
    odd: Oddities,
}

/// Bytes of the end record, without a comment.
const END_LEN: usize = 22;
/// How far from the end the end record may begin: a comment has 65,535 bytes at most.
const FARTHEST_END: usize = END_LEN + 65_535;
/// Bytes of the record that says where the 64-bit end record is.
const LOCATOR_LEN: usize = 20;
/// Bytes of the 64-bit end record, without what may be added to it.
const END64_LEN: usize = 56;
/// Bytes of a directory's entry, without its name, extra fields and comment.
const LISTED_LEN: usize = 46;
/// What an entry of the directory begins with.
const LISTED: &[u8] = b"PK\x01\x02";

/// Units for each byte in which the end record is looked for.
const SEARCH_WORK: u64 = 2;
/// Units for an entry, besides its name and fields: reading both headers, and its share of two sortings.
const ITEM_WORK: u64 = 800;
/// Units for each byte of names, extra fields and comments, which are read a few times.
const TEXT_WORK: u64 = 8;
/// How often a name is compared for each binary digit of the number of entries: twice in a heap, in which there are two
/// names each time. And twice that, as it takes three times as long when other programs use the memory too.
const COMPARED: u64 = 8;
/// How often a name is compared besides: when it is found out whether all are nearly in order.
const COMPARED_FIRST: u64 = 28;

fn to_u64(value: usize) -> u64 {
    u64::try_from(value).unwrap_or(u64::MAX)
}

/// Where the directory is, and what was odd on the way there.
struct Place<'a> {
    /// The directory, and perhaps something behind it.
    directory: Reader<'a>,
    /// The directory's first byte.
    start: u64,
    /// How much farther all stands than it says.
    shift: u64,
    count: u64,
    comment: &'a [u8],
    odd: Oddities,
}

/// What an end record says: entries, the directory's size and place.
#[derive(Clone, Copy)]
struct End {
    disks: [u16; 2],
    count: u64,
    size: u64,
    start: u64,
}

/// The end record at the beginning of `data`: what it says, its comment, and whether that is the last thing there.
fn short_end(data: &[u8]) -> Option<(End, &[u8], bool)> {
    let mut r = Reader::new(data);
    r.skip(4).ok()?;
    let disks = [r.u16_le().ok()?, r.u16_le().ok()?];
    r.skip(2).ok()?;
    let count = u64::from(r.u16_le().ok()?);
    let (size, start) = (u64::from(r.u32_le().ok()?), u64::from(r.u32_le().ok()?));
    let len = usize::from(r.u16_le().ok()?);
    let comment = r.take(len).ok()?;
    Some((End { disks, count, size, start }, comment, r.is_at_end()))
}

/// The 64-bit end record that the 20 bytes before `end` point to: where it begins, and what it says.
fn long_end(data: &[u8], end: usize) -> Option<(usize, End)> {
    let locator = end.checked_sub(LOCATOR_LEN)?;
    let mut r = Reader::new(data.get(locator..end)?.strip_prefix(b"PK\x06\x07")?);
    r.skip(4).ok()?;
    let said = usize::try_from(u64_le(&mut r).ok()?).unwrap_or(usize::MAX);
    // Right before, or where it is said to be: with something before the archive, that is another place.
    let near = locator.checked_sub(END64_LEN);
    let read = |at: usize| {
        let mut r = Reader::new(data.get(at..locator)?.strip_prefix(b"PK\x06\x06")?);
        r.skip(20).ok()?;
        u64_le(&mut r).ok()?;
        let (count, size, start) =
            (u64_le(&mut r).ok()?, u64_le(&mut r).ok()?, u64_le(&mut r).ok()?);
        Some((at, End { disks: [0, 0], count, size, start }))
    };
    near.and_then(read).or_else(|| read(said))
}

impl<'a> Place<'a> {
    fn find(data: &'a [u8], meter: &mut Meter) -> Result<Self, Error> {
        let mut odd = Oddities::default();
        let first = data.len().saturating_sub(FARTHEST_END);
        let tail = data.get(first..).unwrap_or_default();
        meter.spend_for(tail.len(), SEARCH_WORK)?;
        // The last whose comment ends with the file, and else the last that has all of its comment.
        let (mut exact, mut other) = (None, None);
        for (window, at) in tail.windows(4).zip(first..data.len()) {
            if window == b"PK\x05\x06"
                && let Some((end, comment, is_last)) = data.get(at..).and_then(short_end)
            {
                let place = if is_last { &mut exact } else { &mut other };
                odd.add_if(Oddity::TwoEnds, place.is_some());
                *place = Some((at, end, comment));
            }
        }
        odd.add_if(Oddity::TwoEnds, exact.is_some() && other.is_some());
        odd.add_if(Oddity::Behind, exact.is_none());
        let Some((mut at, mut end, comment)) = exact.or(other) else { return Err(Error::NotAZip) };
        if let Some((long_at, long)) = long_end(data, at) {
            let mut take = |short: &mut u64, long: u64, see_long: u64| {
                odd.add_if(Oddity::EndsDisagree, *short != see_long && *short != long);
                if *short == see_long {
                    *short = long;
                }
            };
            take(&mut end.count, long.count, 0xFFFF);
            take(&mut end.size, long.size, IN_64_32);
            take(&mut end.start, long.start, IN_64_32);
            at = long_at;
        }
        if end.disks.iter().any(|disk| !matches!(disk, 0 | 0xFFFF)) {
            return Err(Error::Unsupported("an archive on more than one disk"));
        }
        // The directory ends where its end record begins; if it is not there, it may be where it is said to be.
        let is_there = |from: u64| {
            let from = usize::try_from(from).ok()?;
            let found = data.get(from..at)?;
            (found.starts_with(LISTED) || (end.count == 0 && found.is_empty())).then_some(found)
        };
        let by_size = to_u64(at).checked_sub(end.size);
        let by_size = by_size.filter(|&start| start >= end.start);
        let found = by_size.and_then(|start| Some((is_there(start)?, start)));
        let Some((found, start)) = found.or_else(|| Some((is_there(end.start)?, end.start))) else {
            return Err(Error::Refused("the directory is not where it is said to be"));
        };
        let shift = start.saturating_sub(end.start);
        Ok(Self { directory: Reader::new(found), start, shift, count: end.count, comment, odd })
    }
}

/// What is taken from the extra fields of a directory's entry.
struct Extras<'a> {
    long: Option<Reader<'a>>,
    second_name: Option<&'a [u8]>,
    seconds: Option<i32>,
    is_odd: bool,
}

impl<'a> Extras<'a> {
    /// The first of each kind counts.
    fn read(extra: &'a [u8], name: &[u8]) -> Self {
        let mut out = Self { long: None, second_name: None, seconds: None, is_odd: false };
        let mut r = Reader::new(extra);
        while !r.is_at_end() {
            let (Ok(kind), Ok(len)) = (r.u16_le(), r.u16_le()) else {
                out.is_odd = true;
                break;
            };
            let Ok(body) = r.take(usize::from(len)) else {
                out.is_odd = true;
                break;
            };
            match kind {
                0x0001 if out.long.is_none() => out.long = Some(Reader::new(body)),
                // A name in UTF-8: a version, the checksum of the name that it belongs to, the name. Looked at once, as the
                // checksum reads the name.
                0x7075 if out.second_name.is_none() && !out.is_odd => {
                    let own =
                        body.strip_prefix(b"\x01").and_then(|rest| rest.split_first_chunk::<4>());
                    let crc = paranoid_inflate::crc32(&[name]);
                    out.second_name = own
                        .filter(|(sum, text)| {
                            u32::from_le_bytes(**sum) == crc && str::from_utf8(text).is_ok()
                        })
                        .map(|(_, text)| text);
                    out.is_odd = out.second_name.is_none();
                }
                // Times of Unix: which there are, then that of the last change if it is one of them.
                0x5455 if out.seconds.is_none() => {
                    let time = body.split_first_chunk::<5>().map(|(head, _)| *head);
                    if let Some([which, a, b, c, d]) = time
                        && which & 1 != 0
                    {
                        out.seconds = Some(i32::from_le_bytes([a, b, c, d]));
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// The numbers that are in 64 bits if they do not fit in 32, in their order.
    fn in_64(&mut self, fields: [&mut u64; 3]) {
        for field in fields {
            if *field == IN_64_32
                && let Some(long) = &mut self.long
            {
                match u64_le(long) {
                    Ok(value) => *field = value,
                    Err(_) => self.is_odd = true,
                }
            }
        }
    }
}

/// One entry of the directory.
fn listed<'a>(r: &mut Reader<'a>) -> Result<Item<'a>, crate::reader::Ended> {
    if r.take(LISTED.len())? != LISTED {
        return Err(crate::reader::Ended);
    }
    let [_, system] = r.array::<2>()?;
    r.skip(2)?;
    let (flags, method) = (r.u16_le()?, r.u16_le()?);
    let when = [r.u16_le()?, r.u16_le()?];
    let crc = r.u32_le()?;
    let (mut packed_size, mut size) = (u64::from(r.u32_le()?), u64::from(r.u32_le()?));
    let (name_len, extra_len, comment_len) = (r.u16_le()?, r.u16_le()?, r.u16_le()?);
    r.skip(4)?;
    let attributes = r.u32_le()?;
    let mut at = u64::from(r.u32_le()?);
    let name = r.take(usize::from(name_len))?;
    let extra = r.take(usize::from(extra_len))?;
    let comment = r.take(usize::from(comment_len))?;
    let mut extras = Extras::read(extra, name);
    extras.in_64([&mut size, &mut packed_size, &mut at]);
    let mut odd = Oddities::default();
    odd.add_if(Oddity::Extra, extras.is_odd);
    odd.add_if(Oddity::Encrypted, flags & ENCRYPTED != 0);
    odd.add_if(Oddity::Packing, !crate::packing::is_known(method));
    Ok(Item {
        name,
        second_name: extras.second_name,
        comment,
        packed: &[],
        packed_size,
        size,
        at,
        end: at,
        seconds: extras.seconds,
        crc,
        attributes,
        when,
        flags,
        method,
        system,
        odd,
    })
}

/// Finds the data of an entry, before the directory, by the header beside it; and whether that says the same.
fn find_data<'a>(item: &mut Item<'a>, before: &'a [u8]) -> Option<()> {
    let mut r = Reader::new(before.get(usize::try_from(item.at).ok()?..)?);
    if r.take(crate::local::MAGIC.len()).ok()? != crate::local::MAGIC {
        return None;
    }
    r.skip(2).ok()?;
    let (flags, method) = (r.u16_le().ok()?, r.u16_le().ok()?);
    r.skip(4).ok()?;
    let crc = r.u32_le().ok()?;
    let (mut packed, mut size) = (u64::from(r.u32_le().ok()?), u64::from(r.u32_le().ok()?));
    let (name_len, extra_len) = (r.u16_le().ok()?, r.u16_le().ok()?);
    let name = r.take(usize::from(name_len)).ok()?;
    let extra = r.take(usize::from(extra_len)).ok()?;
    let mut extras = Extras::read(extra, name);
    extras.in_64([&mut size, &mut packed, &mut 0]);
    // If the sizes follow the data, this header may not know them yet.
    let may_lack = flags & SIZES_FOLLOW != 0;
    let fits = |own: u64, listed: u64| own == listed || (may_lack && own == 0);
    let agrees = name == item.name
        && method == item.method
        && flags == item.flags
        && fits(crc.into(), item.crc.into())
        && fits(packed, item.packed_size)
        && fits(size, item.size);
    item.odd.add_if(Oddity::HeadersDisagree, !agrees);
    item.packed = r.take(usize::try_from(item.packed_size).ok()?).ok()?;
    item.end = item.at.saturating_add(to_u64(r.position()));
    Some(())
}

impl<'a> Ordinary<'a> {
    /// Reads the directory of the archive that `data` is, finds the data of each entry, and tells what is odd. Nothing is
    /// unpacked.
    ///
    /// # Errors
    /// [`Error::NotAZip`] if there is no end record; [`Error::Refused`] if there is no directory; [`Error::Unsupported`] if
    /// it is one part of several; [`Error::WorkLimit`]; [`Error::OutOfMemory`].
    pub fn open(data: &'a [u8], meter: &mut Meter) -> Result<Self, Error> {
        let Place { mut directory, start, shift, count, comment, mut odd } =
            Place::find(data, meter)?;
        let most = directory.remaining() / LISTED_LEN;
        let mut items: Vec<Item<'a>> = Vec::new();
        items
            .try_reserve(usize::try_from(count).unwrap_or(usize::MAX).min(most))
            .map_err(|_e| Error::OutOfMemory)?;
        let before =
            usize::try_from(start).ok().and_then(|end| data.get(..end)).unwrap_or_default();
        // As many as there are, whatever is said: programs of old told the number modulo 65,536.
        for _ in 0..most {
            meter.spend(ITEM_WORK)?;
            let from = directory;
            let Ok(mut item) = listed(&mut directory) else {
                directory = from;
                break;
            };
            meter.spend_for(from.remaining().saturating_sub(directory.remaining()), TEXT_WORK)?;
            item.at = item.at.saturating_add(shift);
            item.end = item.at;
            if find_data(&mut item, before).is_none() {
                item.odd.add(Oddity::NoData);
                item.packed = &[];
            }
            // The names and fields beside the data were read too.
            let beside = item.end.saturating_sub(item.at).saturating_sub(to_u64(item.packed.len()));
            meter.spend(beside.saturating_mul(TEXT_WORK))?;
            let seen = paranoid_paths::look(item.best_name());
            item.odd.add_if(Oddity::Control, seen.has_control);
            item.odd.add_if(Oddity::Backslash, seen.has_backslash);
            item.odd.add_if(Oddity::LeadsOutside, seen.leads_outside);
            item.odd.add_if(Oddity::OddPart, seen.has_odd_part);
            items.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            items.push(item);
        }
        let is_whole = directory.is_at_end() && to_u64(items.len()) == count;
        odd.add_if(Oddity::Directory, !is_whole);
        let mut out = Self { items, comment, unclaimed: 0, odd };
        out.look_at_places(start)?;
        out.look_at_names(meter)?;
        Ok(out)
    }

    /// The numbers of all entries, to be put in some order.
    fn numbers(&self) -> Result<Vec<usize>, Error> {
        let mut out = Vec::new();
        out.try_reserve_exact(self.items.len()).map_err(|_e| Error::OutOfMemory)?;
        out.extend(0..self.items.len());
        Ok(out)
    }

    /// Marks all that share bytes, and adds up what belongs to none, before the directory at `start`.
    fn look_at_places(&mut self, start: u64) -> Result<(), Error> {
        let mut order = self.numbers()?;
        let items = &mut self.items;
        let place = |i: &usize| items.get(*i).map(|item| (item.at, item.end));
        paranoid_unicode::sort(&mut order, |a, b| place(a) <= place(b));
        // The one that reaches farthest of those before, and how far; what follows its data may be the record of its sizes.
        let (mut farthest, mut end, mut has_record) = (None, 0u64, false);
        let mut unclaimed = 0u64;
        let mut first = true;
        let mut gap = |from: u64, to: u64, has_record: bool| {
            let len = to.saturating_sub(from);
            if !(has_record && matches!(len, 12 | 16 | 20 | 24)) {
                unclaimed = unclaimed.saturating_add(len);
            }
        };
        for &i in &order {
            let Some(item) = items.get_mut(i).filter(|item| !item.odd.has(Oddity::NoData)) else {
                continue;
            };
            let (at, its_end, follows) = (item.at, item.end, item.flags & SIZES_FOLLOW != 0);
            if first {
                self.odd.add_if(Oddity::Before, at > 0);
                first = false;
            } else if at < end {
                item.odd.add(Oddity::Overlaps);
                if let Some(other) = farthest.and_then(|i: usize| items.get_mut(i)) {
                    other.odd.add(Oddity::Overlaps);
                }
            } else {
                gap(end, at, has_record);
            }
            if its_end >= end {
                (farthest, end, has_record) = (Some(i), its_end, follows);
            }
        }
        gap(end, start, has_record);
        self.unclaimed = unclaimed;
        self.odd.add_if(Oddity::Unclaimed, unclaimed > 0);
        Ok(())
    }

    /// Marks the names that are another's too, and those of files that have something in them.
    fn look_at_names(&mut self, meter: &mut Meter) -> Result<(), Error> {
        let digits = u64::from(usize::BITS.saturating_sub(self.items.len().leading_zeros()));
        let letters =
            self.items.iter().fold(0usize, |sum, item| sum.saturating_add(item.best_name().len()));
        meter.spend_for(letters, digits.saturating_mul(COMPARED).saturating_add(COMPARED_FIRST))?;
        let mut order = self.numbers()?;
        let items = &mut self.items;
        let name = |i: &usize| items.get(*i).map(Item::best_name).unwrap_or_default();
        paranoid_unicode::sort(&mut order, |a, b| paranoid_paths::order(name(a), name(b)).is_le());
        for (&a, &b) in order.iter().zip(order.iter().skip(1)) {
            let Some((one, two)) = items.get(a).copied().zip(items.get(b).copied()) else {
                continue;
            };
            let (is_same, is_in) = paranoid_paths::compare(one.best_name(), two.best_name());
            let odd = match (is_same, is_in && one.kind() != Kind::Folder) {
                (true, _) => Oddity::SameName,
                (false, true) => Oddity::FileAndFolder,
                (false, false) => continue,
            };
            for i in [a, b] {
                if let Some(item) = items.get_mut(i) {
                    item.odd.add_if(odd, is_same || i == a);
                }
            }
        }
        Ok(())
    }

    /// All entries, in the order of the directory.
    #[must_use]
    pub fn items(&self) -> &[Item<'a>] {
        &self.items
    }

    /// What is written about the archive, in any encoding.
    #[must_use]
    pub fn comment(&self) -> &'a [u8] {
        self.comment
    }

    /// How many bytes between the entries, and between the last and the directory, belong to none.
    #[must_use]
    pub fn unclaimed(&self) -> u64 {
        self.unclaimed
    }

    /// What is odd about the archive; its entries have their own ([`Item::oddities`]).
    #[must_use]
    pub fn oddities(&self) -> Oddities {
        self.odd
    }

    /// Unpacks an entry of at most `limit` bytes, and checks its size and its checksum.
    ///
    /// # Errors
    /// [`Error::Unsupported`] if it is encrypted or packed in another way; [`Error::Refused`] if it shares bytes with
    /// another; [`Error::Damaged`], [`Error::Limit`], [`Error::WorkLimit`], [`Error::OutOfMemory`].
    pub fn read(item: &Item<'_>, limit: usize, meter: &mut Meter) -> Result<Vec<u8>, Error> {
        if item.odd.has(Oddity::Encrypted) {
            return Err(Error::Unsupported("encryption"));
        }
        if item.odd.has(Oddity::NoData) {
            return Err(Error::Damaged("it has no data where it is said to be"));
        }
        if item.odd.has(Oddity::Overlaps) {
            return Err(Error::Refused("an entry that shares bytes with another"));
        }
        let Ok(size) = usize::try_from(item.size) else {
            return Err(Error::Limit("the size of an entry"));
        };
        let method = match item.method {
            0 => Method::Stored,
            8 => Method::Deflated,
            other => {
                if size > limit {
                    return Err(Error::Limit("the size of an entry"));
                }
                meter.spend(crate::READ_WORK)?;
                meter.spend_for(size, crate::BYTE_WORK)?;
                let data = crate::packing::unpack(other, item.packed, size, meter)?;
                return crate::checked(data, item.crc);
            }
        };
        if method == Method::Stored && size != item.packed.len() {
            return Err(Error::Damaged("it is not packed and has two sizes"));
        }
        let entry = Entry { name: item.name, packed: item.packed, size, crc: item.crc, method };
        crate::Archive::read(&entry, limit, meter)
    }

    /// Whether the name is said to be UTF-8.
    #[must_use]
    pub fn says_utf8(item: &Item<'_>) -> bool {
        item.flags & IS_UTF8 != 0 || item.second_name.is_some()
    }
}
