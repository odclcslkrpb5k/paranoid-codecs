//! What a file says of its picture that is not needed to show it: Exif and XMP, in boxes of their own (18181-2, 9.3 to 9.5).

use crate::header::{self, Boxed};
use crate::num::long;
use crate::{Error, Limits, Work};
use paranoid_brotli::{Error as Packed, decode_metered};
use std::borrow::Cow;

/// Such notes, as they are stored, but for how they may be packed. They are not looked at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata<'a> {
    /// From where its TIFF header begins.
    pub exif: Option<Cow<'a, [u8]>>,
    /// The packet, in XML.
    pub xmp: Option<Cow<'a, [u8]>>,
}

/// So many bytes are unpacked at the most, 16 MiB: far more than any real notes have.
const MOST: usize = 1 << 24;

pub(crate) fn metadata(file: &[u8], limits: Limits) -> Result<Metadata<'_>, Error> {
    let mut found = Metadata::default();
    // (Whatever is no such file is refused as by all others here.)
    let mut work = Work(limits.max_work);
    work.spend(long(file.len()))?;
    let _stream = header::stream(file)?;
    if !header::is_boxed(file) {
        return Ok(found);
    }
    let mut at = header::FIRST_BOX;
    while let Some(Boxed { kind, place, is_whole }) = header::next_box(file, &mut at)? {
        let data = file.get(place).unwrap_or_default();
        // (Packed ones say first what they are.)
        let (kind, data, is_packed) = match data.split_first_chunk::<4>() {
            Some((own, data)) if kind == *b"brob" => (*own, data, true),
            _ => (kind, data, false),
        };
        let slot = match &kind {
            b"Exif" => &mut found.exif,
            b"xml " => &mut found.xmp,
            _ => continue,
        };
        if slot.is_some() || !is_whole {
            continue;
        }
        let data = if is_packed {
            let Some(own) = unpack(data, &mut work)? else { continue };
            Cow::Owned(own)
        } else {
            Cow::Borrowed(data)
        };
        *slot = if kind == *b"Exif" { after_offset(data) } else { Some(data) };
    }
    Ok(found)
}

/// None, if it is damaged, or larger than anything of its kind.
fn unpack(data: &[u8], work: &mut Work) -> Result<Option<Vec<u8>>, Error> {
    let mut spent = 0;
    let own = decode_metered(data, MOST, work.0, &mut spent);
    work.spend(spent.min(work.0))?;
    work.spend(long(own.data.len()))?;
    match own.problem {
        None => Ok(Some(own.data)),
        Some(Packed::WorkLimit) => Err(Error::WorkLimit),
        Some(Packed::AllocationFailed) => Err(Error::OutOfMemory),
        Some(_) => Ok(None),
    }
}

/// Exif begins with how many bytes there are before its TIFF header.
fn after_offset(data: Cow<'_, [u8]>) -> Option<Cow<'_, [u8]>> {
    let before = u32::from_be_bytes(*data.first_chunk::<4>()?);
    let before = usize::try_from(before).ok()?.checked_add(4)?;
    if before >= data.len() {
        return None;
    }
    Some(match data {
        Cow::Borrowed(all) => Cow::Borrowed(all.get(before..)?),
        Cow::Owned(mut all) => {
            all.drain(..before);
            Cow::Owned(all)
        }
    })
}
