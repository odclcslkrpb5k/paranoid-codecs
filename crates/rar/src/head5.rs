//! The heads of RAR 5 to 7, by RARLAB's own description (<https://www.rarlab.com/technote.htm>).

use crate::list::{File, List, Packing, Reader, Sum, When};
use crate::{Error, Kind, Meter, Oddity};
use paranoid_inflate::crc32;

/// Kinds of heads.
const MAIN: u64 = 1;
const FILE: u64 = 2;
const ENCRYPTION: u64 = 4;
const END: u64 = 5;
/// What each head may have: more behind it, and data; and the data of a file may come from the volume before, and go on in
/// the next one.
const HAS_EXTRA: u64 = 1;
const HAS_DATA: u64 = 2;
const CONTINUES: u64 = 8;
const GOES_ON: u64 = 16;
/// Seconds from 1601, where Windows begins to count, to 1970: 369 years, of which 89 are leap years.
const BEFORE: i64 = 11_644_473_600;

/// Reads a volume, from behind its signature. Whether another is to follow, as far as it says.
pub(crate) fn read<'a>(
    data: &'a [u8],
    list: &mut List<'a>,
    meter: &mut Meter,
) -> Result<(), Error> {
    let mut reader = Reader { rest: data };
    while !reader.rest.is_empty() {
        let sum = u32::from_le_bytes(reader.take()?);
        let all = reader.rest;
        let size = reader.number()?;
        let mut head = Reader { rest: reader.bytes(size)? };
        let len = all.len().saturating_sub(reader.rest.len());
        meter.spend(len, crate::HEAD_WORK)?;
        if crc32(&[all.get(..len).unwrap_or_default()]) != sum {
            return Err(Error::Damaged("the checksum of a head"));
        }
        let (kind, flags) = (head.number()?, head.number()?);
        let extra = if flags & HAS_EXTRA != 0 { head.number()? } else { 0 };
        let packed = if flags & HAS_DATA != 0 { head.number()? } else { 0 };
        let (data, is_cut) = reader.bytes_or_less(packed);
        // (What is extra is at the end.)
        let own = u64::try_from(head.rest.len()).unwrap_or(u64::MAX);
        let own = own.checked_sub(extra).ok_or(Error::Damaged("a head"))?;
        let mut fields = Reader { rest: head.bytes(own)? };
        match kind {
            MAIN => {
                let flags = fields.number()?;
                let volume = if flags & 2 != 0 { fields.number()? } else { 0 };
                list.volume(volume)?;
            }
            FILE => {
                let mut file = file(&mut fields, list)?;
                extras(&mut head, &mut file, list)?;
                file.data = data;
                file.is_cut = is_cut;
                file.continues = flags & CONTINUES != 0;
                file.goes_on = flags & GOES_ON != 0;
                list.add(&file)?;
            }
            ENCRYPTION => return Err(Error::Unsupported("encryption")),
            END => break,
            // Remarks, what Windows keeps besides a file, a copy of the heads, and what repairs; and what is not known.
            _ => {}
        }
        if is_cut {
            break;
        }
    }
    Ok(())
}

fn file<'a>(fields: &mut Reader<'a>, list: &mut List<'a>) -> Result<File<'a>, Error> {
    let flags = fields.number()?;
    let size = fields.number()?;
    let attributes = fields.number()?;
    let changed = if flags & 2 != 0 { Some(u32::from_le_bytes(fields.take()?)) } else { None };
    let sum = if flags & 4 != 0 { Sum::Crc(u32::from_le_bytes(fields.take()?)) } else { Sum::None };
    let packing = fields.number()?;
    let system = fields.number()?;
    let len = fields.number()?;
    let mut out = File::new(list.name(fields.bytes(len)?)?);
    out.size = (flags & 8 == 0).then_some(size);
    out.sum = sum;
    out.when = changed.map(|own| When::Seconds(own.into()));
    // The version of the packing, where the second one may say that it is the first after all.
    let version = packing & 63;
    let is_new = match version {
        0 => false,
        1 => packing & 0x10_0000 == 0,
        _ => return Err(Error::Unsupported("a version that is not known")),
    };
    out.packing = match packing.wrapping_shr(7) & 7 {
        0 => Packing::None,
        1..=5 if is_new => Packing::Unknown("the longer distances of RAR 7"),
        1..=5 => Packing::New,
        _ => Packing::Unknown("a packing that is not known"),
    };
    out.is_solid = packing & 64 != 0;
    let (steps, parts) = if version == 0 {
        (packing.wrapping_shr(10) & 15, 0)
    } else {
        (packing.wrapping_shr(10) & 31, packing.wrapping_shr(15) & 31)
    };
    // (2^48 and a little, at most.)
    let window = (1u64 << 17).wrapping_shl(u32::try_from(steps).unwrap_or(0));
    out.window = window.saturating_add((window / 32).saturating_mul(parts));
    if system == 1 {
        out.mode(u32::try_from(attributes & 0xFFFF).unwrap_or(0));
    }
    if flags & 1 != 0 {
        out.odd.add_if(Oddity::TwoKinds, !matches!(out.kind, Kind::File | Kind::Folder));
        out.kind = Kind::Folder;
    } else if out.kind == Kind::Folder {
        out.odd.add_if(Oddity::TwoKinds, true);
        out.kind = Kind::File;
    }
    Ok(out)
}

/// What is said of a file behind its head.
fn extras<'a>(
    rest: &mut Reader<'a>,
    file: &mut File<'a>,
    list: &mut List<'a>,
) -> Result<(), Error> {
    while !rest.rest.is_empty() {
        let size = rest.number()?;
        let mut own = Reader { rest: rest.bytes(size)? };
        match own.number()? {
            1 => file.packing = Packing::Unknown("encryption"),
            // (Another kind of checksum than the one that there is, would be one that is not known.)
            2 if own.number()? == 0 => file.sum = Sum::Blake(own.take()?),
            3 => {
                let flags = own.number()?;
                if flags & 2 != 0 {
                    file.when = Some(When::Seconds(if flags & 1 != 0 {
                        u32::from_le_bytes(own.take()?).into()
                    } else {
                        // (In steps of 100 nanoseconds.)
                        let own = u64::from_le_bytes(own.take()?) / 10_000_000;
                        i64::try_from(own).unwrap_or(0).saturating_sub(BEFORE)
                    }));
                }
            }
            4 => {
                own.number()?;
                let version = own.number()?;
                if version != 0 && !file.odd.has(Oddity::OldVersion) {
                    file.odd.add_if(Oddity::OldVersion, true);
                    file.name = list.versioned(file.name, version)?;
                }
            }
            5 => {
                let kind = own.number()?;
                own.number()?;
                let len = own.number()?;
                file.target = Some(list.name(own.bytes(len)?)?.0);
                file.kind = match kind {
                    1..=3 => Kind::Link,
                    4 | 5 => Kind::Same,
                    _ => Kind::Special,
                };
            }
            _ => {}
        }
    }
    Ok(())
}
