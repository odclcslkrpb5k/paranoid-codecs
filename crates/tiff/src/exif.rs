//! What a page says of itself, as the small TIFF file that Exif is elsewhere (CIPA DC-008, 4.6).

use crate::ifd::{self, Entry, Header};
use crate::{Error, Meter};

/// A directory that is copied.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The page's own, of which only some is.
    Page,
    Exif,
    /// Where it was made, or what other files go with it.
    Other,
}

/// The fields of a page that are of the picture and not of how it is stored: description, maker, model, which way up, how
/// dense across and down, and in what unit, software, time, artist, and copyright.
const OF_PICTURE: [u16; 11] = [270, 271, 272, 274, 282, 283, 296, 305, 306, 315, 33432];
/// The field of a page that says where its directory of Exif is.
const EXIF: u16 = 34665;
/// The field of a page that says where its directory of GPS is.
const GPS: u16 = 34853;
/// The field of a directory of Exif that says where that of other files is.
const OTHER_FILES: u16 = 40965;
/// So many bytes are made at the most, 16 MiB: far more than any camera writes. What is past that is left out.
const MOST: usize = 1 << 24;
/// Units of work a field: looked at, and written.
const FIELD_WORK: u64 = 16;

impl Kind {
    /// The directory that a field of this one leads to.
    fn leads(self, tag: u16) -> Option<Self> {
        match (self, tag) {
            (Self::Page, EXIF) => Some(Self::Exif),
            (Self::Page, GPS) | (Self::Exif, OTHER_FILES) => Some(Self::Other),
            (Self::Page | Self::Exif | Self::Other, _) => None,
        }
    }
}

/// Bytes a value of a field's type has; `None` for what is not known in such files.
fn value_size(kind: u16) -> Option<usize> {
    match kind {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 => Some(8),
        _ => None,
    }
}

pub(crate) fn made(data: &[u8], meter: &mut Meter) -> Result<Option<Vec<u8>>, Error> {
    let (_, header, at) = ifd::shown(data, meter)?;
    let order = header.order;
    let mut out = Vec::new();
    // (Where the first directory is comes last, when it is known.)
    let mark = if order.is_little() { *b"II" } else { *b"MM" };
    push(&mut out, &mark)?;
    push(&mut out, &order.bytes(42))?;
    push(&mut out, &[0; 4])?;
    let mut copy = Copy { data, header, out, leads: false };
    let Some(first) = copy.directory(at, Kind::Page, meter)? else { return Ok(None) };
    if !copy.leads {
        return Ok(None);
    }
    if let Some(slot) = copy.out.get_mut(4..).and_then(<[u8]>::first_chunk_mut::<4>) {
        *slot = order.long(first);
    }
    Ok(Some(copy.out))
}

struct Copy<'a> {
    data: &'a [u8],
    header: Header,
    out: Vec<u8>,
    /// Whether the page had a directory that is copied.
    leads: bool,
}

impl Copy<'_> {
    /// Copies a directory: first those it leads to, then values that have no room in it, then itself. Where that is, if it has any field.
    fn directory(&mut self, at: u64, own: Kind, meter: &mut Meter) -> Result<Option<u32>, Error> {
        let order = self.header.order;
        let found = ifd::entries(self.data, self.header, at, meter)?;
        let (mut fields, mut count, mut last) = (Vec::new(), 0u16, 0u16);
        for entry in found.read(self.header) {
            meter.spend(FIELD_WORK)?;
            // (They are in order, and each is there once; what is not so is left out, so no directory is copied twice.)
            if entry.tag <= last && count > 0 {
                continue;
            }
            let (kind, values, held) = if let Some(other) = own.leads(entry.tag) {
                let Some(to) = entry.place(self.data, self.header) else { continue };
                // (One that is not there costs itself.)
                let to = match self.directory(to, other, meter) {
                    Ok(Some(to)) => to,
                    Ok(None) | Err(Error::Truncated) => continue,
                    Err(why) => return Err(why),
                };
                self.leads = true;
                (4, 1, order.long(to))
            } else if own == Kind::Page && !OF_PICTURE.contains(&entry.tag) {
                continue;
            } else {
                let Some((values, held)) = self.values(&entry, meter)? else { continue };
                (entry.kind, values, held)
            };
            push(&mut fields, &order.bytes(entry.tag))?;
            push(&mut fields, &order.bytes(kind))?;
            push(&mut fields, &order.long(values))?;
            push(&mut fields, &held)?;
            (last, count) = (entry.tag, count.saturating_add(1));
        }
        if count == 0 {
            return Ok(None);
        }
        let Ok(place) = u32::try_from(self.out.len()) else { return Ok(None) };
        push(&mut self.out, &order.bytes(count))?;
        push(&mut self.out, &fields)?;
        // (There is none after it.)
        push(&mut self.out, &[0; 4])?;
        Ok(Some(place))
    }

    /// How many values a field has, and these, if they have room there, or else where they are copied to. `None`
    /// if they are not all there, or there are too many.
    fn values(
        &mut self,
        entry: &Entry<'_>,
        meter: &mut Meter,
    ) -> Result<Option<(u32, [u8; 4])>, Error> {
        let Some(size) = value_size(entry.kind) else { return Ok(None) };
        let held = entry.held(self.data, self.header, size);
        let is_all = entry.values.checked_mul(size) == Some(held.len());
        let room = MOST.saturating_sub(self.out.len());
        let Ok(values) = u32::try_from(entry.values) else { return Ok(None) };
        if !is_all || held.len() > room {
            return Ok(None);
        }
        if held.len() <= 4 {
            let mut short = [0; 4];
            for (to, from) in short.iter_mut().zip(held) {
                *to = *from;
            }
            return Ok(Some((values, short)));
        }
        meter.spend(u64::try_from(held.len()).unwrap_or(u64::MAX))?;
        let Ok(place) = u32::try_from(self.out.len()) else { return Ok(None) };
        push(&mut self.out, held)?;
        // (All begin at an even place.)
        if held.len() % 2 == 1 {
            push(&mut self.out, &[0])?;
        }
        Ok(Some((values, self.header.order.long(place))))
    }
}

fn push(to: &mut Vec<u8>, own: &[u8]) -> Result<(), Error> {
    to.try_reserve(own.len()).map_err(|_e| Error::OutOfMemory)?;
    to.extend_from_slice(own);
    Ok(())
}
