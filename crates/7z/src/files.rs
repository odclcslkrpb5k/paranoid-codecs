//! The list of files.

use crate::head::{Bits, Part, Reader, id};
use crate::{Error, Kind, Meter, Oddities, Oddity, Stored};

/// Units for a file, and for each byte of what is said of them.
const FILE_WORK: u64 = 60;
const BYTE_WORK: u64 = 12;

/// Bits of what Windows knows of a file: it is a folder; it is a link; and the upper half is what Unix knows of it.
const IS_FOLDER: u32 = 0x10;
const IS_LINK: u32 = 0x400;
const HAS_UNIX: u32 = 0x8000;

/// What is said of all files, each thing in a piece of its own.
#[derive(Debug)]
struct About<'a> {
    no_data: Bits<'a>,
    empty_file: Bits<'a>,
    anti: Bits<'a>,
    names: &'a [u8],
    changed: (Bits<'a>, &'a [u8]),
    attributes: (Bits<'a>, &'a [u8]),
}

impl<'a> About<'a> {
    fn read(reader: &mut Reader<'a>, count: usize, meter: &mut Meter) -> Result<Self, Error> {
        let mut out = Self {
            no_data: Bits::NONE,
            empty_file: Bits::NONE,
            anti: Bits::NONE,
            names: &[],
            changed: (Bits::NONE, &[]),
            attributes: (Bits::NONE, &[]),
        };
        let mut seen = 0u32;
        loop {
            let kind = reader.byte()?;
            if kind == id::END {
                return Ok(out);
            }
            let size = reader.number()?;
            let mut own = Reader { rest: reader.bytes(size)? };
            meter.spend(own.rest.len().saturating_add(1), BYTE_WORK)?;
            // (Two of one kind would mean one to some programs, and the other to others.)
            let bit = 1u32.wrapping_shl(u32::from(kind % 32));
            if kind < 32 && kind != DUMMY && seen & bit != 0 {
                return Err(Error::Damaged("something is said twice of the files"));
            }
            seen |= bit;
            match kind {
                // (The bits of the two after this are for files without data only; there are no more of these than files.)
                id::NO_DATA => out.no_data = own.bits(count)?,
                id::EMPTY_FILE => out.empty_file = Bits::of(own.rest),
                id::ANTI => out.anti = Bits::of(own.rest),
                id::NAMES => {
                    own.expect_here()?;
                    out.names = own.rest;
                }
                id::CHANGED | id::ATTRIBUTES => {
                    let has = own.bits_or_all(count)?;
                    own.expect_here()?;
                    if kind == id::CHANGED {
                        out.changed = (has, own.rest);
                    } else {
                        out.attributes = (has, own.rest);
                    }
                }
                // Other times, remarks, and what only fills up.
                _ => {}
            }
        }
    }
}

/// What only fills up, and may come often.
const DUMMY: u8 = 25;

/// Reads the next value, if there is one for the file at `at`.
fn next<const N: usize>(
    (has, rest): &mut (Bits<'_>, &[u8]),
    at: usize,
) -> Result<Option<[u8; N]>, Error> {
    if !has.has(at) {
        return Ok(None);
    }
    let (own, after) =
        rest.split_first_chunk().ok_or(Error::Damaged("what is said of the files"))?;
    *rest = after;
    Ok(Some(*own))
}

/// Moves a name from UTF-16 to `names`; whether it was right.
fn name(from: &mut &[u8], names: &mut String) -> Result<bool, Error> {
    let bad = Error::Damaged("the names of the files");
    let units = from.as_chunks::<2>().0;
    let own = units.split(|unit| *unit == [0, 0]).next().ok_or(bad)?;
    let len = own.len();
    if len == units.len() {
        return Err(bad);
    }
    // (Two bytes become three at most.)
    names.try_reserve(len.saturating_mul(3)).map_err(|_e| Error::OutOfMemory)?;
    let mut is_right = true;
    for c in char::decode_utf16(own.iter().map(|unit| u16::from_le_bytes(*unit))) {
        is_right &= c.is_ok();
        names.push(c.unwrap_or(char::REPLACEMENT_CHARACTER));
    }
    *from = from.get(len.saturating_mul(2).saturating_add(2)..).unwrap_or_default();
    Ok(is_right)
}

/// From the time of Windows (since 1601, in steps of 100 nanoseconds) to that of Unix.
fn seconds(own: [u8; 8]) -> Option<i64> {
    /// Steps in a second.
    const STEPS: u64 = 10_000_000;
    /// Seconds from 1601 to 1970: 369 years, of which 89 are leap years.
    const BEFORE: i64 = 11_644_473_600;
    i64::try_from(u64::from_le_bytes(own) / STEPS).ok().map(|own| own.saturating_sub(BEFORE))
}

/// All files, and their names one behind the other.
pub(crate) fn read(
    reader: &mut Reader<'_>,
    parts: &[Part],
    meter: &mut Meter,
) -> Result<(Vec<Stored>, String), Error> {
    let count = reader.number()?;
    // (Each has a name, which takes two bytes at least; an archive of one file may leave it out.)
    let most = reader.rest.len().saturating_add(1);
    let count = usize::try_from(count)
        .ok()
        .filter(|count| *count <= most)
        .ok_or(Error::Damaged("the number of files"))?;
    meter.spend(count, FILE_WORK)?;
    let mut about = About::read(reader, count, meter)?;
    let (mut out, mut names) = (Vec::new(), String::new());
    out.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    let has_names = !about.names.is_empty();
    let (mut parts, mut without) = (parts.iter(), 0usize);
    for at in 0..count {
        let begin = names.len();
        let is_right = !has_names || name(&mut about.names, &mut names)?;
        let attributes = next::<4>(&mut about.attributes, at)?.map_or(0, u32::from_le_bytes);
        let changed = next::<8>(&mut about.changed, at)?;
        let [_, _, low, high] = attributes.to_le_bytes();
        let mode = (attributes & HAS_UNIX != 0).then(|| u16::from_le_bytes([low, high]));
        let mut odd = Oddities::default();
        let part = if about.no_data.has(at) {
            None
        } else {
            Some(*parts.next().ok_or(Error::Damaged("the number of files"))?)
        };
        let mut kind = Kind::File;
        if part.is_none() {
            if about.anti.has(without) {
                kind = Kind::Deleted;
            } else if !about.empty_file.has(without) {
                kind = Kind::Folder;
            }
            without = without.saturating_add(1);
        }
        if kind != Kind::Deleted {
            // The kinds of Unix, in the upper four bits: a link, a folder, a file; the others are devices.
            let of_unix = mode.map_or(0, |mode| mode.wrapping_shr(12));
            let told = match of_unix {
                0 if attributes & IS_LINK != 0 => Kind::Link,
                0 if attributes & IS_FOLDER != 0 => Kind::Folder,
                0 | 8 => Kind::File,
                4 => Kind::Folder,
                10 => Kind::Link,
                _ => Kind::Special,
            };
            odd.add_if(
                Oddity::TwoKinds,
                (told == Kind::Folder && kind != told)
                    || (kind == Kind::Folder && of_unix != 0 && kind != told),
            );
            if kind == Kind::File && told != Kind::Folder {
                kind = told;
            }
        }
        odd.add_if(Oddity::NotText, !is_right);
        odd.add_if(Oddity::NoSum, part.is_some_and(|part| part.sum.is_none()));
        out.push(Stored {
            name: (begin, names.len()),
            kind,
            part,
            seconds: changed.and_then(seconds),
            permissions: mode.map(|mode| mode & 0o7777),
            odd,
        });
    }
    if parts.next().is_some() {
        return Err(Error::Damaged("the number of files"));
    }
    Ok((out, names))
}
