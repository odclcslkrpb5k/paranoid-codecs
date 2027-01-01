//! What a file says of its picture that is not needed to show it: Exif and XMP (ISO/IEC 23008-12, A.2 and A.3).

use crate::boxes::Bytes;
use crate::{Codec, Error, File, Meter};
use std::borrow::Cow;

/// Such notes, as they are stored. They are not looked at.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata<'a> {
    /// From where its TIFF header begins.
    pub exif: Option<Cow<'a, [u8]>>,
    /// The packet, in XML.
    pub xmp: Option<Cow<'a, [u8]>>,
}

/// What an item says it holds, if that is XMP (XMP specification, part 3).
const XMP: &[u8] = b"application/rdf+xml";

/// The notes of a file's picture. (A film has none of its own here.)
///
/// # Errors
/// As [`File::read`].
pub fn metadata<'a, C: Codec>(
    whole: &'a [u8],
    meter: &mut Meter<'_>,
) -> Result<Metadata<'a>, Error> {
    let Some(file) = File::read::<C>(whole, meter)? else { return Ok(Metadata::default()) };
    let exif = find(&file, |kind, _| kind == *b"Exif", meter)?;
    let xmp = find(&file, |kind, what| kind == *b"mime" && what == XMP, meter)?;
    Ok(Metadata { exif: exif.and_then(after_offset), xmp })
}

/// The data of the first item of a kind that says it is of the picture; or, if none says that, of the first that does not say of what it is. One that is
/// not all there is none.
fn find<'a>(
    file: &File<'a>,
    is_it: impl Fn([u8; 4], &[u8]) -> bool,
    meter: &mut Meter<'_>,
) -> Result<Option<Cow<'a, [u8]>>, Error> {
    let mut found = None;
    for (id, kind, what) in file.all_named(meter)? {
        if !is_it(kind, what) {
            continue;
        }
        let mut of = file.linked(id, *b"cdsc", meter)?.peekable();
        let is_free = of.peek().is_none();
        if of.any(|own| own == file.main) {
            found = Some(id);
            break;
        }
        found = found.or(is_free.then_some(id));
    }
    let Some(id) = found else { return Ok(None) };
    let (data, is_all) = file.data(id, meter)?;
    Ok(is_all.then_some(data))
}

/// An item of Exif begins with how many bytes there are before the TIFF header.
fn after_offset(data: Cow<'_, [u8]>) -> Option<Cow<'_, [u8]>> {
    let mut from = Bytes(&data);
    let before = usize::try_from(from.small(4)?).ok()?.checked_add(4)?;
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
