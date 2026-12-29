//! Musepack. Version 7 has frames with no more than how many bits each has before it, that begin anywhere in a byte; and its bytes lie in groups of
//! four, the last first. Version 8 has blocks with a name of two letters and a size, and packets of frames in those called `AP`.

use crate::note::{About, Head as Name, Notes, Value, push};
use crate::plain::{low_four, low_two};
use crate::{Error, Sound};

/// Samples of each channel in a frame.
const FRAME: i64 = 1152;
/// So much later than it is told does the sound come out of a decoder.
const DELAY: i64 = 481;
/// Samples a second, by the number that a file has for it.
const RATES: [u32; 4] = [44_100, 48_000, 37_800, 32_000];
/// The head of version 7: up to the group in which the first frame begins, and that.
const OLD: usize = 28;
/// The longest that the name and the size of a block are.
pub(crate) const NAME: usize = 2 + 10;
/// The levels that files tell are how much louder or quieter to play them than this, in decibels: that of version 8.
const REFERENCE: f64 = 64.82;

/// Where its sound is.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Pack {
    /// Frames, from this place on; and which is the last one that the file counts: after that it tells once more how long that is.
    Frames {
        base: u64,
        last: i64,
    },
    Blocks,
}

/// What a file says before its sound.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Head {
    pub(crate) sound: Sound,
    /// Where in these bytes that is what a decoder needs.
    pub(crate) setup: (usize, usize),
    /// Where blocks begin, or where in the frames the first one does, in bits.
    pub(crate) begin: u64,
    /// How many samples each channel has in a packet; when the first is heard, and where the sound ends.
    pub(crate) long: u32,
    pub(crate) first: i64,
    pub(crate) ends: i64,
    pub(crate) pack: Pack,
}

/// Whether a file begins so.
pub(crate) fn is_one(own: &[u8]) -> bool {
    match own {
        [b'M', b'P', b'C', b'K', ..] => true,
        [b'M', b'P', b'+', version, ..] => version & 15 == 7,
        _ => false,
    }
}

/// A number of seven bits a byte, whose last has the highest bit 0; and what comes after it.
fn number(own: &[u8]) -> Option<(u64, &[u8])> {
    let mut sum = 0u64;
    let mut rest = own;
    for _ in 0..10 {
        let (own, after) = rest.split_first()?;
        sum = sum.checked_mul(128)?.saturating_add(u64::from(own & 127));
        rest = after;
        if own & 128 == 0 {
            return Some((sum, rest));
        }
    }
    None
}

/// A block: its name; how long that is with its size, and how much comes after them.
pub(crate) fn block(own: &[u8]) -> Option<([u8; 2], usize, u64)> {
    let (name, rest) = own.split_first_chunk::<2>()?;
    let (size, after) = number(rest).filter(|_| name.iter().all(u8::is_ascii_uppercase))?;
    let long = own.len().saturating_sub(after.len());
    Some((*name, long, size.checked_sub(crate::wide(long))?))
}

/// Adds how loud a track is, and how loud its loudest sample.
fn loud(to: &mut Notes, names: (&str, &str), level: Option<f64>, peak: f64) -> Result<(), Error> {
    if let Some(level) = level {
        to.add(&Name::new(About::Film, names.0), Value::Real(level))?;
    }
    if peak > 0.0 {
        to.add(&Name::new(About::Film, names.1), Value::Real(peak))?;
    }
    Ok(())
}

/// What the notes are called by other programs.
const TRACK: (&str, &str) = ("replaygain_track_gain", "replaygain_track_peak");
const ALBUM: (&str, &str) = ("replaygain_album_gain", "replaygain_album_peak");

/// Adds what encoded it, of numbers below 256, and how good that was meant to be, from 0 to 10.
fn encoder(to: &mut Notes, version: &[u8], quality: f64) -> Result<(), Error> {
    let mut own = String::new();
    push(&mut own, "mpcenc")?;
    for (number, before) in version.iter().zip([" ", ".", "."]) {
        push(&mut own, before)?;
        for by in [100, 10, 1u8] {
            let digit = number.checked_div(by).unwrap_or(0).wrapping_rem(10);
            if by == 1 || *number >= by {
                push(&mut own, char::from(b'0'.wrapping_add(digit)).encode_utf8(&mut [0; 4]))?;
            }
        }
    }
    to.add(&Name::new(About::Film, "encoder"), Value::Text(own))?;
    if (0.0..=10.0).contains(&quality) {
        to.add(&Name::new(About::Film, "quality"), Value::Real(quality))?;
    }
    Ok(())
}

impl Head {
    /// What these bytes say, that a file begins with at `at`.
    pub(crate) fn read(own: &[u8], at: u64, to: &mut Notes) -> Result<Option<Self>, Error> {
        if !is_one(own) {
            return Ok(None);
        }
        if own.starts_with(b"MPCK") { Self::new(own, at, to) } else { Self::old(own, at, to) }
    }

    fn old(own: &[u8], at: u64, to: &mut Notes) -> Result<Option<Self>, Error> {
        let Some(own) = own.first_chunk::<OLD>() else { return Ok(None) };
        let four = |at: usize| low_four(own, at).unwrap_or(0);
        let two = |at: usize| low_two(own, at).unwrap_or(0);
        let frames = i64::from(four(4));
        // (Its last frame has fewer samples if the file says so; and else what the delay takes is missing at the end.)
        let ending = i64::from(four(20).wrapping_shr(20) & 0x7FF);
        let all = frames.saturating_mul(FRAME);
        let ends = match (own[23] & 128 != 0, ending) {
            (false, _) => all.saturating_sub(DELAY),
            (true, 0) => all,
            (true, 1..=FRAME) => all.saturating_sub(FRAME).saturating_add(ending),
            _ => return Ok(None),
        };
        let level = |at: usize| {
            let own = two(at).cast_signed();
            (own != 0).then(|| f64::from(own) / 100.0)
        };
        let peak = |at: usize| f64::from(two(at)) / 32_768.0;
        loud(to, TRACK, level(14), peak(12))?;
        loud(to, ALBUM, level(18), peak(16))?;
        let version = own[27];
        if version > 0 {
            let quality = f64::from(own[10] >> 4) - 5.0;
            encoder(to, &[version.wrapping_div(100), version.wrapping_rem(100)], quality)?;
        }
        Ok(Some(Self {
            sound: Sound {
                channels: 2,
                rate: RATES.get(usize::from(own[10] & 3)).copied().unwrap_or(0),
                bits: 0,
            },
            setup: (0, OLD),
            // (After five groups and a byte.)
            begin: 168,
            long: 1152,
            first: 0i64.saturating_sub(DELAY),
            ends,
            pack: Pack::Frames { base: at.saturating_add(4), last: frames.saturating_sub(1) },
        }))
    }

    fn new(own: &[u8], at: u64, to: &mut Notes) -> Result<Option<Self>, Error> {
        let mut here = 4usize;
        let mut head = None;
        // Up to the first packet: what says how its sound is comes before that.
        while let Some((name, long, size)) = own.get(here..).and_then(block) {
            let from = here.saturating_add(long);
            let Ok(size) = usize::try_from(size) else { break };
            let end = from.saturating_add(size);
            let Some(inside) = own.get(from..end) else { break };
            match &name {
                b"AP" => break,
                b"SH" if head.is_none() => {
                    // (A sum of it comes first.)
                    head = inside.get(4..).and_then(Self::sound);
                    if let Some(own) = &mut head {
                        own.setup = (from.saturating_add(4), end);
                    }
                }
                b"RG" => {
                    if let [1, a, b, c, d, e, f, g, h, ..] = *inside {
                        let two = |high, low| f64::from(u16::from_be_bytes([high, low])) / 256.0;
                        let level = |own: f64| (own > 0.0).then_some(REFERENCE - own);
                        let peak = |own: f64| {
                            if own > 0.0 { 10f64.powf(own / 20.0) / 32_768.0 } else { 0.0 }
                        };
                        loud(to, TRACK, level(two(a, b)), peak(two(c, d)))?;
                        loud(to, ALBUM, level(two(e, f)), peak(two(g, h)))?;
                    }
                }
                b"EI" => {
                    if let [quality, version @ ..] = inside {
                        encoder(to, version, f64::from(quality >> 1) / 8.0 - 5.0)?;
                    }
                }
                _ => {}
            }
            here = end;
        }
        // (Blocks are gone through once more, from the first on.)
        Ok(head.map(|own| Self { begin: at.saturating_add(4), ..own }))
    }

    fn sound(own: &[u8]) -> Option<Self> {
        let (all, rest) = number(own.strip_prefix(&[8])?)?;
        let (skip, rest) = number(rest)?;
        let [first, second] = *rest.first_chunk()?;
        let (all, skip) = (i64::try_from(all).ok()?, i64::try_from(skip).ok()?);
        Some(Self {
            sound: Sound {
                channels: u32::from(second >> 4).saturating_add(1),
                rate: *RATES.get(usize::from(first >> 5))?,
                bits: 0,
            },
            setup: (0, 0),
            begin: 0,
            long: 1152u32.wrapping_shl(u32::from(second & 7).wrapping_mul(2)),
            first: 0i64.checked_sub(DELAY)?.checked_sub(skip)?,
            ends: all.checked_sub(skip)?,
            pack: Pack::Blocks,
        })
    }
}

/// How many bits a frame has that begins with this bit, with the number that says so.
pub(crate) fn frame(own: &[u8], bit: usize) -> Option<u32> {
    let group = |at: usize| own.as_chunks::<4>().0.get(at).map(|own| u32::from_le_bytes(*own));
    let at = bit.wrapping_shr(5);
    // (The number may go on in the next group. There may be none, where it does not.)
    let high = group(at)?;
    let low = group(at.saturating_add(1)).unwrap_or(0);
    let skip = u32::try_from(bit & 31).ok()?;
    let both = u64::from(high).wrapping_shl(32) | u64::from(low);
    let size = both.wrapping_shl(skip).wrapping_shr(44);
    u32::try_from(size).ok()?.checked_add(20)
}

/// Where in the file the groups are that have so many bits from this one on.
pub(crate) fn lies(base: u64, bit: u64, bits: u32) -> (u64, u32) {
    let from = bit.wrapping_shr(5);
    let to = bit.saturating_add(bits.into()).div_ceil(32);
    let size = to.saturating_sub(from).saturating_mul(4);
    let at = base.saturating_add(from.saturating_mul(4));
    (at, u32::try_from(size).unwrap_or(u32::MAX))
}

/// Puts such bytes in order, after one that says how many bits of them are of the frame before.
pub(crate) fn unpack(own: &[u8], bit: u64, to: &mut Vec<u8>) -> Result<(), Error> {
    to.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
    to.push(u8::try_from(bit & 31).unwrap_or(0));
    crate::monkey::unpack(own, 0, to)
}
