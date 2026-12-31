//! What a sample of a film holds: one JPEG or several after each other, and what their markers say that is of films only.

use crate::Error;
use std::borrow::Cow;

/// Markers of ITU-T T.81, table B.1: an image begins, ends, a scan begins, and a comment.
const BEGIN: u8 = 0xD8;
const END: u8 = 0xD9;
const SCAN: u8 = 0xDA;
const COMMENT: u8 = 0xFE;
/// The first of those that programs may use as they like: in AVI, it says of what field an image is (`OpenDML`, "JPEG DIB").
const FIELD: u8 = 0xE0;

/// One JPEG of a sample.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Stored<'a> {
    /// All of it, from its first marker to its last, which is put there if the file leaves it out.
    pub(crate) data: Cow<'a, [u8]>,
    /// 1 for the field with the first line of a picture, 2 for the other, if it says so.
    pub(crate) field: Option<u8>,
    /// Avid's programs wrote it: 1 for television of 525 lines, 2 for that of 625, 0 for what is not known.
    pub(crate) avid: Option<u8>,
    /// Black is 16 and white 235.
    pub(crate) is_narrow: bool,
}

/// `head`, and after it `tail`.
fn joined(head: &[u8], tail: &[u8]) -> Result<Vec<u8>, Error> {
    let mut all = Vec::new();
    let long = head.len().saturating_add(tail.len());
    all.try_reserve_exact(long).map_err(|_e| Error::OutOfMemory)?;
    all.extend_from_slice(head);
    all.extend_from_slice(tail);
    Ok(all)
}

/// Where the data of a scan ends: at a marker that is none of those that may be within it.
fn past_scan(data: &[u8], from: usize) -> usize {
    let mut at = from;
    while let Some(rest) = data.get(at..) {
        let Some(next) = rest.iter().position(|own| *own == 0xFF) else { break };
        at = at.saturating_add(next);
        match data.get(at.saturating_add(1)) {
            // A byte of 255 that is no marker, or a place to go on from after damage.
            Some(0 | 0xD0..=0xD7) => at = at.saturating_add(2),
            Some(0xFF) => at = at.saturating_add(1),
            _ => return at,
        }
    }
    data.len()
}

/// The next JPEG at or after `from`, and where it ends.
pub(crate) fn next(data: &[u8], from: usize) -> Result<Option<(Stored<'_>, usize)>, Error> {
    let rest = data.get(from..).unwrap_or_default();
    let Some(skipped) = rest.windows(3).position(|own| own == [0xFF, BEGIN, 0xFF]) else {
        return Ok(None);
    };
    let start = from.saturating_add(skipped);
    let mut at = start.saturating_add(2);
    let (mut field, mut avid, mut is_narrow) = (None, None, false);
    let mut ended = false;
    while let Some(&[0xFF, marker, ..]) = data.get(at..) {
        // (One after the other without an end, as Avid's programs write them.)
        if marker == BEGIN {
            break;
        }
        if marker == 0xFF {
            at = at.saturating_add(1);
            continue;
        }
        at = at.saturating_add(2);
        if marker == END {
            ended = true;
            break;
        }
        let Some([high, low]) = data.get(at..).and_then(<[u8]>::first_chunk) else { break };
        let long = usize::from(u16::from_be_bytes([*high, *low])).max(2);
        let own = data.get(at..).and_then(|own| own.get(2..long)).unwrap_or_default();
        match (marker, own) {
            (FIELD, [b'A', b'V', b'I', b'1', which @ (1 | 2), ..]) => field = Some(*which),
            // (What is at 12 was found by looking at such files.)
            (COMMENT, [b'A', b'V', b'I', b'D', ..]) => {
                avid = Some(own.get(12).copied().unwrap_or(0));
                is_narrow = true;
            }
            (COMMENT, own) if own.starts_with(b"CS=ITU601") => is_narrow = true,
            _ => {}
        }
        at = at.saturating_add(long);
        if marker == SCAN {
            at = past_scan(data, at);
        }
    }
    let at = at.min(data.len());
    let own = data.get(start..at).unwrap_or_default();
    // (That the end is left out is no damage: scans tell whether all of their data was there.)
    let data = if ended { Cow::Borrowed(own) } else { Cow::Owned(joined(own, &[0xFF, END])?) };
    Ok(Some((Stored { data, field, avid, is_narrow }, at)))
}

/// The name in the head of `QuickTime`'s format B, after four bytes that mean nothing.
const APPLE: &[u8] = b"mjpg";
/// How long that head is.
const APPLE_HEAD: usize = 40;

/// Whether a sample is of `QuickTime`'s Motion JPEG format B, which is JPEG without markers (`QuickTime` File Format, "Motion JPEG Format B").
pub(crate) fn is_apple(data: &[u8]) -> bool {
    data.get(4..8) == Some(APPLE)
}

/// The JPEG that the field at `from` is without its markers; and where the next one begins, if there is one.
pub(crate) fn apple(data: &[u8], from: usize) -> Result<(Stored<'static>, Option<usize>), Error> {
    let data = data.get(from..).unwrap_or_default();
    if !is_apple(data) {
        return Err(Error::Corrupt("a field without its head"));
    }
    let head = data.get(8..APPLE_HEAD).ok_or(Error::Truncated)?;
    let mut numbers = [0usize; 8];
    for (to, own) in numbers.iter_mut().zip(head.as_chunks::<4>().0) {
        *to = usize::try_from(u32::from_be_bytes(*own)).unwrap_or(usize::MAX);
    }
    let [size, _padded, next, quantisers, codes, frame, scan, start] = numbers;
    // Each of the parts has its length first, as in a JPEG.
    let part = |at: usize| -> Result<&[u8], Error> {
        let own = data.get(at..).ok_or(Error::Truncated)?;
        let long = own.first_chunk().map(|own| usize::from(u16::from_be_bytes(*own)));
        own.get(..long.ok_or(Error::Truncated)?).ok_or(Error::Truncated)
    };
    let bits = data.get(start..).ok_or(Error::Truncated)?;
    // (The size is of all of the field, its head too. One that cannot be is not gone by.)
    let long = size.checked_sub(start);
    let bits = long.and_then(|long| bits.get(..long)).unwrap_or(bits);
    let mut all = Vec::new();
    let mut put = |own: &[u8]| -> Result<(), Error> {
        all.try_reserve(own.len()).map_err(|_e| Error::OutOfMemory)?;
        all.extend_from_slice(own);
        Ok(())
    };
    put(&[0xFF, BEGIN])?;
    // (Tables that are not there are the usual ones. T.81, table B.1: quantisers, codes, and a frame.)
    for (marker, at) in [(0xDB, quantisers), (0xC4, codes), (0xC0, frame), (SCAN, scan)] {
        if at > 0 {
            put(&[0xFF, marker])?;
            put(part(at)?)?;
        }
    }
    // A byte of 255 stands for itself there, and has a nought after it in a JPEG.
    let mut rest = bits;
    while let Some(place) = rest.iter().position(|own| *own == 0xFF) {
        let Some((own, after)) = rest.split_at_checked(place.saturating_add(1)) else { break };
        put(own)?;
        put(&[0])?;
        rest = after;
    }
    put(rest)?;

    put(&[0xFF, END])?;
    let next = (next > 0).then(|| from.checked_add(next)).flatten();
    Ok((Stored { data: Cow::Owned(all), field: None, avid: None, is_narrow: false }, next))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_are_told_apart_by_their_markers() {
        // (The second has one within the thumbnail of its head, and no end.)
        let one =
            [&[0xFF, 0xD8, 0xFF, 0xE0, 0, 8], &b"AVI1\x02\0"[..], &[0xFF, 0xDA, 0, 2]].concat();
        let one = [&one[..], &[1, 0xFF, 0, 2, 0xFF, 0xD3, 3, 0xFF, 0xD9]].concat();
        let two = [0xFF, 0xD8, 0xFF, 0xE1, 0, 6, 0xFF, 0xD8, 0xFF, 0xD9, 0xFF, 0xFF, 0xDA, 0, 2, 7];
        let all = [&[9, 0xFF][..], &one, &[0, 0], &two].concat();
        let (first, end) = next(&all, 0).unwrap_or_default().unwrap_or_default();
        assert_eq!((&*first.data, first.field, end), (&one[..], Some(2), 2 + one.len()));
        let (second, end) = next(&all, end).unwrap_or_default().unwrap_or_default();
        assert_eq!((&*second.data, second.field), (&[&two[..], &[0xFF, 0xD9]].concat()[..], None));
        assert_eq!(end, all.len());
        assert_eq!(next(&all, end), Ok(None));
    }
}
