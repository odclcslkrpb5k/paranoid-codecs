//! The profile that goes with the picture.
//!
//! In a file that stores light, samples have no curve, and what [`crate::decode`] gives has sRGB's, whatever curve the
//! file's profile says (GIMP itself uses only its colours then). So the caller gets the profile with that curve in it.

use crate::curve::to_light;
use crate::{Error, many};

/// Where a profile's length, its checksum and its list of parts are (ICC.1, 7.2 and 7.3), after
/// how many its lines are; and how long a line is.
const LEN: usize = 0;
const CHECKSUM: usize = 84;
const LIST: usize = 128;
const LIST_LINES: usize = LIST + 4;
const LINE: usize = 12;
/// The most parts there may be; profiles have about ten.
const MAX_PARTS: usize = 256;
/// How many numbers the curve is given with: a straight line between two is off by less than half of a 16-bit step.
const NUMBERS: u16 = 1024;
/// How long that is as a part: a mark, four bytes of nothing, how many, and two bytes for each.
const CURVE_LEN: usize = 12 + 2 * 1024;

fn long(all: &[u8], at: usize) -> Option<u32> {
    all.get(at..)?.first_chunk().copied().map(u32::from_be_bytes)
}

fn set<const N: usize>(all: &mut [u8], at: usize, to: [u8; N]) {
    if let Some(slot) = all.get_mut(at..).and_then(|rest| rest.first_chunk_mut()) {
        *slot = to;
    }
}

/// A profile as it is, but that its curves are sRGB's; as it is if it has none, or tables for all colours at once instead.
pub(crate) fn curved(own: &[u8]) -> Result<Vec<u8>, Error> {
    let whole = own.len().div_ceil(4).saturating_mul(4);
    let mut out = many(whole.saturating_add(CURVE_LEN), 0u8)?;
    for (slot, &v) in out.iter_mut().zip(own) {
        *slot = v;
    }
    let count = long(own, LIST).and_then(|v| usize::try_from(v).ok()).unwrap_or(0);
    let lines =
        || (0..count.min(MAX_PARTS)).map(|i| LIST_LINES.saturating_add(i.saturating_mul(LINE)));
    let mark = |at: usize| own.get(at..).and_then(|rest| rest.first_chunk::<4>());
    let is_curve = |&at: &usize| matches!(mark(at), Some(b"rTRC" | b"gTRC" | b"bTRC" | b"kTRC"));
    let tables = lines().any(|at| matches!(mark(at), Some([b'A', b'2', b'B', _])));
    let places = (u32::try_from(whole), u32::try_from(out.len()), u32::try_from(CURVE_LEN));
    let (Ok(start), Ok(end), Ok(len)) = places else { return Err(Error::OutOfMemory) };
    if tables || !lines().any(|at| is_curve(&at)) {
        out.truncate(own.len());
        return Ok(out);
    }
    for at in lines().filter(is_curve) {
        set(&mut out, at.saturating_add(4), start.to_be_bytes());
        set(&mut out, at.saturating_add(8), len.to_be_bytes());
    }
    set(&mut out, LEN, end.to_be_bytes());
    // (None is said to be none.)
    set(&mut out, CHECKSUM, [0; 16]);
    set(&mut out, whole, *b"curv\0\0\0\0");
    set(&mut out, whole.saturating_add(8), u32::from(NUMBERS).to_be_bytes());
    let numbers = out.get_mut(whole.saturating_add(12)..).unwrap_or_default();
    for (slot, i) in numbers.as_chunks_mut::<2>().0.iter_mut().zip(0..NUMBERS) {
        let v = to_light(f32::from(i) / f32::from(NUMBERS.saturating_sub(1)));
        *slot = sixteen(v).to_be_bytes();
    }
    Ok(out)
}

fn sixteen(v: f32) -> u16 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "`as` takes what is outside for the nearest there is"
    )]
    let v = (v * 65_535.0 + 0.5) as u16;
    v
}
