//! The part of a packet after the core, or without one (7): what is in it, and where.

use crate::bits::Bits;
use std::ops::Range;

/// What it begins with.
pub(crate) const MARK: u32 = 0x6458_2025;
/// What sums are made with, x^16 + x^12 + x^5 + 1 (annex B), the highest left out.
const POLYNOMIAL: u16 = 0x1021;
/// Speakers that a mask of 16 bits has two of, one on each side (table 7-10).
const PAIRS: u32 = 0xAE66;

/// The sum of bytes that end with one, which is 0 if they are what they were.
pub(crate) fn sum(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0xFFFF, |sum, own| {
        (0..8).fold(sum ^ u16::from(*own).wrapping_shl(8), |sum: u16, _| {
            let next = sum.wrapping_shl(1);
            if sum & 0x8000 == 0 { next } else { next ^ POLYNOMIAL }
        })
    })
}

/// Whether all is what it was between two places that are at the beginning of a byte.
pub(crate) fn is_whole(bits: &Bits<'_>, from: usize, to: usize) -> bool {
    let own = bits.data.get(from.wrapping_shr(3)..to.wrapping_shr(3));
    own.is_some_and(|own| own.len() > 2 && sum(own) == 0)
}

/// Sound without loss, and what is known of where it begins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Lossless {
    pub(crate) bytes: Range<usize>,
    /// How many bytes after the first a frame begins, and how many packets later it is to be played: more bytes than usual were stored
    /// before they are needed.
    pub(crate) begins: Option<(usize, u32)>,
    /// The number of the stream: another one has nothing of the one before.
    pub(crate) stream: u32,
}

/// Where in the substream each kind of sound is, if there is one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Parts {
    /// A core that is not in front.
    pub(crate) core: Option<Range<usize>>,
    /// More bits for the core's bands (XBR).
    pub(crate) finer: Option<Range<usize>>,
    /// More channels (XXCH).
    pub(crate) channels: Option<Range<usize>>,
    /// Twice as many samples a second (X96).
    pub(crate) higher: Option<Range<usize>>,
    /// Sound of few bytes, which needs no core (LBR).
    pub(crate) express: Option<Range<usize>>,
    pub(crate) lossless: Option<Lossless>,
    /// Each channel is for one speaker.
    pub(crate) has_speakers: bool,
    /// How long the substream is.
    pub(crate) size: usize,
}

/// How many speakers a mask has.
fn speakers(mask: u32) -> u32 {
    mask.count_ones().saturating_add((mask & PAIRS).count_ones())
}

/// What the head says that the parts are to be read with.
#[derive(Clone, Copy, Debug, Default)]
struct Ways {
    /// Bits of a size.
    long: u32,
    has_fixed: bool,
    /// Sound to be mixed with another: for how many ways to play it, and how many speakers each has.
    mixes: Option<(usize, [u32; 4])>,
}

/// How many bytes the substream has that begins here, and whether it is the first of its frame.
pub(crate) fn size(data: &[u8]) -> Option<(usize, bool)> {
    let mut bits = Bits::new(data);
    if bits.read(32) != MARK {
        return None;
    }
    bits.skip(8);
    let index = bits.read(2);
    let is_wide = bits.flag();
    let head = bits.count(if is_wide { 12 } else { 8 });
    let size = bits.count(if is_wide { 20 } else { 16 });
    (size > head && !bits.is_over()).then_some((size.checked_add(1)?, index == 0))
}

/// Reads the head (7.5.2). `None` if it is not what it was, or if it is of a kind of which no stream is known: more than one programme.
pub(crate) fn read(data: &[u8]) -> Option<Parts> {
    let mut bits = Bits::new(data);
    if bits.read(32) != MARK {
        return None;
    }
    bits.skip(8);
    let index = bits.read(2);
    let is_wide = bits.flag();
    let head = bits.count(if is_wide { 12 } else { 8 }).checked_add(1)?;
    if !is_whole(&bits, 40, head.checked_mul(8)?) {
        return None;
    }
    let mut ways = Ways { long: if is_wide { 20 } else { 16 }, ..Ways::default() };
    let size = bits.count(ways.long).checked_add(1).filter(|own| *own <= data.len())?;
    ways.has_fixed = bits.flag();
    if ways.has_fixed {
        // Of which clock, and how long a frame is.
        bits.skip(5);
        if bits.flag() {
            bits.skip(36);
        }
        if bits.read(6) != 0 {
            return None;
        }
        let active = bits.count(index.checked_add(1)?);
        bits.skip(usize::try_from(active.count_ones()).ok()?.checked_mul(8)?);
        if bits.flag() {
            bits.skip(2);
            let long = bits.read(2).wrapping_add(1).wrapping_mul(4);
            let count = bits.count(2).wrapping_add(1);
            let mut all = [0; 4];
            for to in all.iter_mut().take(count) {
                *to = speakers(bits.read(long));
            }
            ways.mixes = Some((count, all));
        }
    }
    let long = bits.count(ways.long).checked_add(1)?;
    let end = head.checked_add(long).filter(|own| *own <= size)?;
    let mut parts = asset(&mut bits, &ways, head..end)?;
    parts.size = size;
    Some(parts)
}

/// Reads what is said of the sound (7.5.3).
fn asset(bits: &mut Bits<'_>, ways: &Ways, room: Range<usize>) -> Option<Parts> {
    let mut parts = Parts::default();
    let end = bits.at.checked_add(bits.count(9).checked_add(1)?.checked_mul(8)?)?;
    // Its number.
    bits.skip(3);
    let mut channels = 0u32;
    let mut has_two = false;
    if ways.has_fixed {
        if bits.flag() {
            bits.skip(4);
        }
        if bits.flag() {
            // The language.
            bits.skip(24);
        }
        if bits.flag() {
            let long = bits.count(10).checked_add(1)?;
            bits.skip(long.checked_mul(8)?);
        }
        // How many bits a sample has, and how many of them there are a second: told again with each kind of sound.
        bits.skip(9);
        channels = bits.read(8).checked_add(1)?;
        parts.has_speakers = bits.flag();
        if parts.has_speakers {
            let all = channels;
            has_two = all > 2 && bits.flag();
            let has_six = all > 6 && bits.flag();
            channels = all.checked_add(if has_two { 2 } else { 0 })?;
            channels = channels.checked_add(if has_six { 6 } else { 0 })?;
            remap(bits)?;
        } else {
            // What the two channels are.
            bits.skip(3);
        }
    }
    // How much quieter loud sound can be made, and how loud speech is.
    let has_range = bits.flag();
    if has_range {
        bits.skip(8);
    }
    if bits.flag() {
        bits.skip(5);
    }
    if has_range && has_two {
        bits.skip(8);
    }
    if let Some((count, all)) = ways.mixes
        && bits.flag()
    {
        bits.skip(7);
        let long = if bits.read(2) == 3 { 8 } else { 3 };
        bits.skip(long);
        let each = bits.flag();
        for speakers in all.iter().take(count) {
            let more = if each { *speakers } else { 1 };
            bits.skip(usize::try_from(more).ok()?.checked_mul(6)?);
        }
        for speakers in all.iter().take(count) {
            for _ in 0..channels {
                let mask = bits.read(*speakers);
                bits.skip(usize::try_from(mask.count_ones()).ok()?.checked_mul(6)?);
            }
            if *speakers == 0 || bits.is_over() {
                return None;
            }
        }
    }
    kinds(bits, ways, room, &mut parts)?;
    (bits.at <= end && !bits.is_over()).then_some(parts)
}

/// Goes over what says how to play the channels with other speakers than theirs.
fn remap(bits: &mut Bits<'_>) -> Option<()> {
    let mut long = 0;
    if bits.flag() {
        long = bits.read(2).wrapping_add(1).wrapping_mul(4);
        bits.read(long);
    }
    let count = bits.count(3);
    if count > 0 && long == 0 {
        return None;
    }
    let mut all = [0u32; 8];
    for to in all.iter_mut().take(count) {
        *to = speakers(bits.read(long));
    }
    for speakers in all.iter().take(count) {
        let channels = bits.read(5).wrapping_add(1);
        for _ in 0..*speakers {
            let mask = bits.read(channels);
            bits.skip(usize::try_from(mask.count_ones()).ok()?.checked_mul(5)?);
        }
    }
    Some(())
}

/// Reads which kinds of sound there are, and how long each is. They follow each other in the order in which they are here.
fn kinds(bits: &mut Bits<'_>, ways: &Ways, room: Range<usize>, to: &mut Parts) -> Option<()> {
    let mask = match bits.read(2) {
        0 => bits.read(12),
        1 => 0x200,
        2 => 0x100,
        // (Sound of another kind altogether.)
        _ => return None,
    };
    let mut from = room.start;
    let mut next = |size: usize| {
        let own = from..from.checked_add(size.checked_add(1)?).filter(|own| *own <= room.end)?;
        from = own.end;
        Some(own)
    };
    let short = |bits: &mut Bits<'_>| {
        let size = bits.count(14);
        if bits.flag() {
            bits.skip(2);
        }
        size
    };
    if mask & 0x10 != 0 {
        to.core = Some(next(short(bits))?);
    }
    if mask & 0x20 != 0 {
        to.finer = Some(next(bits.count(14))?);
    }
    if mask & 0x40 != 0 {
        to.channels = Some(next(bits.count(14))?);
    }
    if mask & 0x80 != 0 {
        to.higher = Some(next(bits.count(12))?);
    }
    if mask & 0x100 != 0 {
        to.express = Some(next(short(bits))?);
    }
    if mask & 0x200 != 0 {
        let bytes = next(bits.count(ways.long))?;
        let mut begins = None;
        if bits.flag() {
            bits.skip(4);
            let long = bits.read(5).wrapping_add(1);
            let later = bits.read(long);
            begins = Some((bits.count(ways.long), later));
        }
        // (Two kinds that are not known yet come before its number.)
        bits.skip(if mask & 0x400 != 0 { 16 } else { 0 });
        bits.skip(if mask & 0x800 != 0 { 16 } else { 0 });
        to.lossless = Some(Lossless { bytes, begins, stream: bits.read(3) });
    }
    Some(())
}
