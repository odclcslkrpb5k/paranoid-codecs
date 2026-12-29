//! Monkey's Audio: a head, a table of where each frame begins, and those.

use crate::plain::{low_four, low_two};
use crate::{Error, Sound};

/// What a file says before its table.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Head {
    pub(crate) sound: Sound,
    /// Up to here it is what a decoder needs.
    pub(crate) size: usize,
    /// Where the table is, from the head on.
    pub(crate) table: u64,
    /// How many samples each channel has in a frame, but for the last, and altogether.
    pub(crate) long: u32,
    pub(crate) all: i64,
    pub(crate) end: End,
}

/// Where the last frame ends.
#[derive(Debug, Clone, Copy)]
pub(crate) enum End {
    /// So many bytes after the first one begins.
    After(u64),
    /// So many before the file does, or its tag.
    Before(u32),
}

/// Whether a file begins so.
pub(crate) fn is_one(own: &[u8]) -> bool {
    own.starts_with(b"MAC ") || own.starts_with(b"MACF")
}

impl Head {
    pub(crate) fn read(own: &[u8]) -> Option<Self> {
        if !is_one(own) {
            return None;
        }
        let version = low_two(own, 4)?;
        if version < 3980 {
            return Self::old(own, version);
        }
        let begin = usize::try_from(low_four(own, 8)?).ok()?;
        let head = own.get(begin..)?;
        let (long, last, frames) = (low_four(head, 4)?, low_four(head, 8)?, low_four(head, 12)?);
        let sizes = u64::from(low_four(own, 8)?).saturating_add(low_four(own, 12)?.into());
        let data = u64::from(low_four(own, 24)?) | u64::from(low_four(own, 28)?).wrapping_shl(32);
        Some(Self {
            sound: Sound {
                channels: low_two(head, 18)?.into(),
                rate: low_four(head, 20)?,
                bits: low_two(head, 16)?.into(),
            },
            size: begin.saturating_add(24),
            table: sizes,
            long,
            all: all(long, last, frames)?,
            end: End::After(data),
        })
    }

    /// Before version 3.98.
    fn old(own: &[u8], version: u16) -> Option<Self> {
        let (level, flags) = (low_two(own, 6)?, low_two(own, 8)?);
        let has = |flag: u16| flags & flag > 0;
        let long = match version {
            3950.. => 73_728 * 4,
            3900.. => 73_728,
            3800.. if level == 4000 => 73_728,
            _ => 9216,
        };
        // (There may be how loud it is, and how long the table is; and then the head of the WAV file it was made of.)
        let more = [has(4), has(16)].map(|own| if own { 4 } else { 0u64 });
        let wav = if has(32) { 0 } else { low_four(own, 16)?.into() };
        Some(Self {
            sound: Sound {
                channels: low_two(own, 10)?.into(),
                rate: low_four(own, 12)?,
                bits: if has(1) {
                    8
                } else if has(8) {
                    24
                } else {
                    16
                },
            },
            size: 32,
            table: more
                .iter()
                .fold(32, |sum: u64, own| sum.saturating_add(*own))
                .saturating_add(wav),
            long,
            all: all(long, low_four(own, 28)?, low_four(own, 24)?)?,
            end: End::Before(low_four(own, 20)?),
        })
    }
}

/// How many samples there are, if that makes sense.
fn all(long: u32, last: u32, frames: u32) -> Option<i64> {
    let before = i64::from(frames.checked_sub(1)?).checked_mul(long.into())?;
    let is_sound = long > 0 && (1..=long).contains(&last);
    is_sound.then(|| before.saturating_add(last.into()))
}

/// Bytes of a frame that begins at `from`, of a file whose first one begins at `first`, as they lie there: whole groups of four, and one more, as it is
/// read ahead. Up to `end`.
pub(crate) fn lies(from: u64, size: u32, first: u64, end: u64) -> (u64, u32) {
    let skip = from.wrapping_sub(first) & 3;
    let at = from.saturating_sub(skip);
    let groups = u64::from(size).saturating_add(skip).div_ceil(4).saturating_add(1);
    let size = groups.saturating_mul(4).min(end.saturating_sub(at));
    (at, u32::try_from(size).unwrap_or(u32::MAX))
}

/// Puts such bytes in order: of each four the last is the first. `skip` of them are of the frame before.
pub(crate) fn unpack(own: &[u8], skip: usize, to: &mut Vec<u8>) -> Result<(), Error> {
    to.try_reserve(own.len().saturating_add(4)).map_err(|_unavailable| Error::OutOfMemory)?;
    let (groups, rest) = own.as_chunks::<4>();
    let mut last = [0; 4];
    for (to, own) in last.iter_mut().zip(rest) {
        *to = *own;
    }
    let mut skip = skip;
    for [a, b, c, d] in groups.iter().chain((!rest.is_empty()).then_some(&last)) {
        to.extend_from_slice([*d, *c, *b, *a].get(skip..).unwrap_or_default());
        skip = 0;
    }
    Ok(())
}
