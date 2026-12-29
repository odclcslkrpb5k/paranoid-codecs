//! What a frame says of itself, in packs of five bytes (SMPTE 314M, §4).

use crate::segment::BLOCK;
use crate::{Error, Info, Sampling};

/// Blocks of a sequence, of which a frame has 10 or 12, or twice as many.
pub(crate) const SEQUENCE: usize = 150;
/// Bytes of a pack: the first says what it is.
const PACK: usize = 5;
/// Where packs begin in a block.
const HEAD: usize = 3;

/// The kinds of packs, by their first byte (table 8 of the standard; the dates are of IEC 61834).
const VIDEO_SOURCE: u8 = 0x60;
const VIDEO_CONTROL: u8 = 0x61;
const VIDEO_DATE: u8 = 0x62;
const VIDEO_TIME: u8 = 0x63;
const TIME_CODE: u8 = 0x13;
pub(crate) const SOUND_SOURCE: u8 = 0x50;
pub(crate) const SOUND_CONTROL: u8 = 0x51;

/// The number of a picture on its tape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeCode {
    pub hours: u8,
    pub minutes: u8,
    pub seconds: u8,
    pub frames: u8,
    /// Some numbers are left out, so that it keeps to the clock with a rate that is not whole.
    pub is_drop: bool,
}

/// By a camera's clock, whatever its time zone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    /// Hours, minutes and seconds.
    pub time: Option<(u8, u8, u8)>,
}

/// The first pack of a kind in the blocks of any sequence with these numbers.
fn pack(
    data: &[u8],
    kind: u8,
    blocks: std::ops::Range<usize>,
    places: &[usize],
) -> Option<[u8; PACK]> {
    let blocks = data
        .chunks(SEQUENCE * BLOCK)
        .flat_map(|own| own.as_chunks::<BLOCK>().0.iter().skip(blocks.start).take(blocks.len()));
    for block in blocks {
        for place in places {
            let own = block.get(*place..).and_then(|own| own.first_chunk::<PACK>());
            if let Some(own) = own.filter(|own| own.first() == Some(&kind)) {
                return Some(*own);
            }
        }
    }
    None
}

/// Packs that go with the picture: 15 in each of three blocks.
fn of_video(data: &[u8], kind: u8) -> Option<[u8; PACK]> {
    /// Where each begins in its block: one right after the other, from the head on.
    const PLACES: [usize; 15] = [3, 8, 13, 18, 23, 28, 33, 38, 43, 48, 53, 58, 63, 68, 73];
    pack(data, kind, 3..6, &PLACES)
}

/// Those that go with the time code: six in each of two blocks, each after three bytes of its own.
fn of_codes(data: &[u8], kind: u8) -> Option<[u8; PACK]> {
    /// Where each begins in its block: eight bytes apart, of which the first three are the time code's own.
    const PLACES: [usize; 6] = [6, 14, 22, 30, 38, 46];
    pack(data, kind, 1..3, &PLACES)
}

/// Those that go with the sound of a sequence: one in each ninth block from the seventh on.
pub(crate) fn of_sound(sequence: &[u8], kind: u8) -> Option<[u8; PACK]> {
    let mut blocks = sequence.as_chunks::<BLOCK>().0.iter().skip(6).step_by(16);
    blocks.find_map(|own| own.get(HEAD..)?.first_chunk().copied().filter(|own| own[0] == kind))
}

/// Two decimal digits, of which the first has the bits of `tens`.
fn digits(own: u8, tens: u8, most: u8) -> Option<u8> {
    let (high, low) = (own.wrapping_shr(4) & tens, own & 15);
    let all = high.saturating_mul(10).saturating_add(low);
    (low < 10 && all <= most).then_some(all)
}

fn time_code(data: &[u8]) -> Option<TimeCode> {
    let [_, frames, seconds, minutes, hours] = of_codes(data, TIME_CODE)?;
    Some(TimeCode {
        hours: digits(hours, 3, 23)?,
        minutes: digits(minutes, 7, 59)?,
        seconds: digits(seconds, 7, 59)?,
        frames: digits(frames, 3, 29)?,
        is_drop: frames & 0x40 != 0,
    })
}

fn recorded(data: &[u8]) -> Option<Moment> {
    /// Years of two digits: from this on they are of the century before, as the first of these cameras are of 1995.
    const OLD: u8 = 95;
    /// And from this on up to there they are none: a clock that nobody set, or `FFmpeg`, which writes 1970 where it knows no date.
    const NONE: u8 = 70;
    let [_, _, day, month, year] = of_video(data, VIDEO_DATE)?;
    let year = digits(year, 15, 99).filter(|own| !(NONE..OLD).contains(own))?;
    let time = of_video(data, VIDEO_TIME).and_then(|[_, _, seconds, minutes, hours]| {
        Some((digits(hours, 3, 23)?, digits(minutes, 7, 59)?, digits(seconds, 7, 59)?))
    });
    Some(Moment {
        year: u16::from(year).saturating_add(if year >= OLD { 1900 } else { 2000 }),
        month: digits(month, 1, 12).filter(|own| *own > 0)?,
        day: digits(day, 3, 31).filter(|own| *own > 0)?,
        time,
    })
}

/// By the fifth byte of a frame: it is as camcorders for the home record (IEC 61834), and not as SMPTE 314M says.
pub(crate) fn is_of_home(tracks: u8) -> bool {
    tracks.trailing_zeros() >= 3
}

pub(crate) fn info(data: &[u8]) -> Result<Info, Error> {
    /// What the first block of a frame begins with: section 0, sequence 0, block 0 (§4.3.1). The other bits are not the same everywhere.
    const FIRST: (u8, u8, u8) = (0, 0, 0);
    let &[section, sequence, block, flags, tracks, ..] = data else { return Err(Error::Truncated) };
    if (section.wrapping_shr(5), sequence.wrapping_shr(4), block) != FIRST {
        return Err(Error::Corrupt("not the first block of a frame"));
    }
    let is_50 = flags & 0x80 != 0;
    let first = data.get(..6 * BLOCK).ok_or(Error::Truncated)?;
    // (If it is not said, it is what tapes for the home have.)
    let kind = of_video(first, VIDEO_SOURCE).map_or(0, |own| own[3] & 31);
    let is_home = is_of_home(tracks);
    let sampling = match (kind, is_50 && is_home) {
        (0, true) => Sampling::Four20,
        (0, false) => Sampling::Four11,
        (4, _) => Sampling::Four22,
        (20 | 21 | 24, _) => return Err(Error::Unsupported("DV of 100 Mb/s")),
        _ => return Err(Error::Unsupported("an unknown kind of DV")),
    };
    let sequences = if is_50 { 12 } else { 10 };
    let channels = if sampling == Sampling::Four22 { 2 } else { 1 };
    let size = SEQUENCE.wrapping_mul(BLOCK).wrapping_mul(sequences).wrapping_mul(channels);
    let data = data.get(..size).unwrap_or(data);
    // As it is if not said: of two fields, the lower first, as all is recorded, and 4:3.
    let [_, _, display, flags, _] = of_video(data, VIDEO_CONTROL).unwrap_or([0, 0, 0, 0xFF, 0]);
    let shape = display & 7;
    Ok(Info {
        width: 720,
        height: if is_50 { 576 } else { 480 },
        sampling,
        size,
        rate: if is_50 { (25, 1) } else { (30000, 1001) },
        is_wide: shape == 2 || shape == 7 && is_home,
        is_progressive: flags & 0x10 == 0,
        top_first: flags & 0x40 == 0,
        is_repeated: flags & 0x20 == 0,
        time_code: time_code(data),
        recorded: recorded(data),
    })
}
