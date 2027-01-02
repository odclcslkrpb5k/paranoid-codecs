//! The heads of RAR 1.5 to 4, as libarchive reads them (`archive_read_support_format_rar.c`, by Andres Mejia and Tim
//! Kientzle).

use crate::list::{File, List, Packing, Reader, Sum, When};
use crate::{Error, Kind, Meter, Oddity};
use paranoid_inflate::crc32;

/// Kinds of heads: of a volume, a file, something else that is packed like a file, and the end.
const MAIN: u8 = 0x73;
const FILE: u8 = 0x74;
const MORE: u8 = 0x7A;
const END: u8 = 0x7B;
/// Data follows the head; its size comes first in it.
const HAS_DATA: u16 = 0x8000;
/// The head of a volume has a remark behind it, and so many bytes without that.
const REMARKS: u16 = 2;
const MAIN_SIZE: usize = 13;
/// All heads of a volume are encrypted.
const ENCRYPTED: u16 = 0x80;
/// What a file may have: data from the volume before; and that goes on in the next; encryption; a remark in its head; what
/// was unpacked before; sizes of 64 bits; a name in UTF-16 besides; and a version in its name.
const CONTINUES: u16 = 1;
const GOES_ON: u16 = 2;
const PASSWORD: u16 = 4;
const REMARK: u16 = 8;
const SOLID: u16 = 0x10;
const LARGE: u16 = 0x100;
const UNICODE: u16 = 0x200;
const VERSION: u16 = 0x800;
/// These bits say how large the window is; all of them, that this is a folder.
const WINDOW: u16 = 0xE0;
/// The largest window there is. It is used for all: what is farther back in a smaller one is not harmful.
const LARGEST: u64 = 1 << 22;

/// Reads a volume, from behind its signature.
pub(crate) fn read<'a>(
    data: &'a [u8],
    list: &mut List<'a>,
    meter: &mut Meter,
) -> Result<(), Error> {
    let mut reader = Reader { rest: data };
    while !reader.rest.is_empty() {
        let all = reader.rest;
        let wanted: [u8; 2] = reader.take()?;
        let [kind] = reader.take()?;
        let (flags, size) =
            (u16::from_le_bytes(reader.take()?), u16::from_le_bytes(reader.take()?));
        let len = usize::from(size);
        let more = len.checked_sub(7).ok_or(Error::Damaged("a head"))?;
        let mut head = Reader { rest: reader.slice(more)? };
        meter.spend(len, crate::HEAD_WORK)?;
        // (A remark is behind the head, has a sum of its own, and only old archives have one there.)
        let own = match kind {
            MAIN if flags & REMARKS != 0 => MAIN_SIZE,
            FILE if flags & REMARK != 0 => file_size(all, flags),
            _ => len,
        };
        let [low, high, ..] = crc32(&[all.get(2..own.min(len)).unwrap_or_default()]).to_le_bytes();
        if wanted != [low, high] {
            return Err(Error::Damaged("the checksum of a head"));
        }
        let mut file = None;
        let packed = match kind {
            FILE | MORE => {
                let (own, packed) = self::file(&mut head, flags, list)?;
                file = (kind == FILE).then_some(own);
                packed
            }
            _ if flags & HAS_DATA != 0 => u32::from_le_bytes(head.take()?).into(),
            _ => 0,
        };
        let (data, is_cut) = reader.bytes_or_less(packed);
        if kind == MAIN && flags & ENCRYPTED != 0 {
            return Err(Error::Unsupported("encryption"));
        }
        if let Some(mut file) = file {
            file.data = data;
            file.is_cut = is_cut;
            list.add(&file)?;
        }
        if kind == END || is_cut {
            break;
        }
    }
    Ok(())
}

/// How long the head of a file is without what follows its name.
fn file_size(head: &[u8], flags: u16) -> usize {
    /// What comes before the name, and eight bytes more if the sizes are of 64 bits; and where the size of the name is.
    const FIXED: usize = 32;
    const NAME: usize = 26;
    let name = head
        .get(NAME..)
        .and_then(|own| own.first_chunk())
        .map_or(0, |own| u16::from_le_bytes(*own));
    let more = if flags & LARGE != 0 { 8 } else { 0 };
    usize::from(name).saturating_add(FIXED).saturating_add(more)
}

/// A file, and the size of its data.
fn file<'a>(
    head: &mut Reader<'a>,
    flags: u16,
    list: &mut List<'a>,
) -> Result<(File<'a>, u64), Error> {
    let mut number = || Ok::<u32, Error>(u32::from_le_bytes(head.take()?));
    let (packed, size) = (number()?, number()?);
    let [system] = head.take()?;
    let sum = u32::from_le_bytes(head.take()?);
    let when = [u16::from_le_bytes(head.take()?), u16::from_le_bytes(head.take()?)];
    let [version, method] = head.take()?;
    let len = u16::from_le_bytes(head.take()?);
    let attributes = u32::from_le_bytes(head.take()?);
    let (mut packed, mut size) = (u64::from(packed), u64::from(size));
    if flags & LARGE != 0 {
        for to in [&mut packed, &mut size] {
            *to |= u64::from(u32::from_le_bytes(head.take()?)).wrapping_shl(32);
        }
    }
    // MS-DOS, OS/2, Windows; and behind these Unix, and others that are like it.
    let is_unix = system > 2;
    let name = head.slice(len.into())?;
    let mut out = File::new(list.old_name(name, flags & UNICODE != 0)?);
    out.size = Some(size);
    out.sum = Sum::Crc(sum);
    out.when = Some(clock(when));
    out.continues = flags & CONTINUES != 0;
    out.goes_on = flags & GOES_ON != 0;
    out.is_solid = flags & SOLID != 0;
    out.window = LARGEST;
    out.packing = match (method, version) {
        _ if flags & PASSWORD != 0 => Packing::Unknown("encryption"),
        (0x30, _) => Packing::None,
        // (2.9 and 3.6 are the same but for the largest files.)
        (0x31..=0x35, 29 | 36) => Packing::Old,
        _ => Packing::Unknown("the packing of RAR 1 and 2"),
    };
    out.odd.add_if(Oddity::OldVersion, flags & VERSION != 0);
    if is_unix {
        out.mode(attributes & 0xFFFF);
    }
    let is_folder = flags & WINDOW == WINDOW;
    out.odd.add_if(Oddity::TwoKinds, is_unix && is_folder != (out.kind == Kind::Folder));
    if is_folder {
        out.kind = Kind::Folder;
    } else if out.kind == Kind::Folder {
        out.kind = Kind::File;
    }
    Ok((out, packed))
}

/// Date and time of MS-DOS.
fn clock([time, date]: [u16; 2]) -> When {
    let bits = |own: u16, from: u32, count: u32| {
        own.wrapping_shr(from).to_le_bytes()[0] & u8::MAX.wrapping_shr(8u32.wrapping_sub(count))
    };
    When::Clock {
        year: u16::from(bits(date, 9, 7)).saturating_add(1980),
        month: bits(date, 5, 4),
        day: bits(date, 0, 5),
        hour: bits(time, 11, 5),
        minute: bits(time, 5, 6),
        second: bits(time, 0, 5).saturating_mul(2),
    }
}

/// Makes the UTF-16 of a name from what stands behind the name in the character set of some system, `plain`, and a zero:
/// most units are one byte with the same upper half, or are as in `plain`. `put` takes them.
pub(crate) fn units(plain: &[u8], packed: &[u8], mut put: impl FnMut(u16)) -> Option<()> {
    let (&high, mut rest) = packed.split_first()?;
    let mut next = || {
        let (&own, after) = rest.split_first()?;
        rest = after;
        Some(own)
    };
    let mut at = 0usize;
    while let Some(kinds) = next() {
        for shift in [6, 4, 2, 0] {
            // (The last four may be fewer.)
            let unit = match kinds.wrapping_shr(shift) & 3 {
                0 => next().map(u16::from),
                1 => next().map(|low| u16::from_le_bytes([low, high])),
                2 => next().and_then(|low| Some(u16::from_le_bytes([low, next()?]))),
                _ => {
                    let Some(len) = next() else { return Some(()) };
                    let (more, high) = if len & 0x80 != 0 { (next()?, high) } else { (0, 0) };
                    for _ in 0..(len & 0x7F).saturating_add(2) {
                        let low = plain.get(at)?.wrapping_add(more);
                        put(u16::from_le_bytes([low, high]));
                        at = at.saturating_add(1);
                    }
                    continue;
                }
            };
            let Some(unit) = unit else { return Some(()) };
            put(unit);
            at = at.saturating_add(1);
        }
    }
    Some(())
}
