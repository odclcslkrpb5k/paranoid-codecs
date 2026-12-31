//! What Matroska and `WebM` say of a track.

use crate::boxes::Span;
use crate::ebml::{broken, elements, first, floor, signed, whole};
use crate::facts::{Light, Screen};
use crate::id;
use crate::line::Line;
use crate::names::{Named, PRIVATE, of_matroska, of_wave};
use crate::woven::Woven;
use crate::{Colour, Crop, Error, Fields, Kind, Sound, Track};

/// A second in the units of all that is not counted in the film's own: nanoseconds.
pub(crate) const SECOND: u64 = 1_000_000_000;

/// A track, and what its samples are read by.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Entry {
    pub(crate) number: u64,
    /// The one that it has for life, or 0.
    pub(crate) for_life: u64,
    /// How long each sample is, or 0; and how much of the sound comes before what is to be heard: both in nanoseconds.
    pub(crate) each: u64,
    pub(crate) delay: u64,
    /// What every sample begins with, and is not in the film.
    pub(crate) lead: Vec<u8>,
    /// Each sample is stored as a stream of zlib.
    pub(crate) is_zlib: bool,
    /// So many of its blocks are one sample.
    pub(crate) woven: Option<Woven>,
    /// (Text is shown as long as is said of each sample, and not until the next.)
    pub(crate) kind: Option<Kind>,
    /// Decoding can begin with every sample, whatever the film says.
    pub(crate) is_free: bool,
    pub(crate) depth: usize,
}

impl Entry {
    pub(crate) fn is_picture(&self) -> bool {
        self.kind == Some(Kind::Picture)
    }
    /// Where its samples are to be put.
    pub(crate) fn line(&self) -> Line {
        if self.kind == Some(Kind::Text) { Line::of_text() } else { Line::new(self.depth) }
    }
}

/// The elements of a track, by name.
struct Said<'a> {
    data: &'a [u8],
    own: Span,
}

impl<'a> Said<'a> {
    fn find(&self, id: u32) -> Option<&'a [u8]> {
        first(self.data, self.own, id).map(|own| own.of(self.data))
    }

    fn whole(&self, id: u32) -> Option<u64> {
        self.find(id).and_then(whole)
    }

    fn small(&self, id: u32) -> Option<u32> {
        self.whole(id).and_then(|own| u32::try_from(own).ok())
    }

    fn within(&self, id: u32) -> Self {
        Self { data: self.data, own: first(self.data, self.own, id).unwrap_or_default() }
    }
}

/// Two numbers without what divides both, so small that each has 32 bits: neither is 0 if neither was.
pub(crate) fn reduced(one: u64, other: u64) -> (u32, u32) {
    let (mut a, mut b) = (one, other);
    while b > 0 {
        (a, b) = (b, a.checked_rem(b).unwrap_or(0));
    }
    let (one, other) = (one.checked_div(a).unwrap_or(0), other.checked_div(a).unwrap_or(0));
    let by = 32u32.saturating_sub(one.max(other).leading_zeros());
    let small = |own: u64| u32::try_from(own.wrapping_shr(by).max(own.min(1))).unwrap_or(u32::MAX);
    (small(one), small(other))
}

/// Adds a box, as [`Track::setup`] finds it.
pub(crate) fn put(track: &mut Track, name: [u8; 4], own: &[u8]) -> Result<(), Error> {
    let length = own.len().saturating_add(8);
    let Ok(written) = u32::try_from(length) else { return Ok(()) };
    track.setup.try_reserve_exact(length).map_err(|_unavailable| Error::OutOfMemory)?;
    track.setup.extend_from_slice(&written.to_be_bytes());
    track.setup.extend_from_slice(&name);
    track.setup.extend_from_slice(own);
    Ok(())
}

/// Reads a `TrackEntry` of a film whose times are in units of `second`; `None` where it makes no sense, or its samples cannot be given.
pub(crate) fn entry(
    data: &[u8],
    own: Span,
    second: (u32, u32),
) -> Result<Option<(Track, Entry)>, Error> {
    let said = Said { data, own };
    let Some(number) = said.whole(id::TRACK_NUMBER).filter(|own| *own > 0) else { return Ok(None) };
    let kind = match said.whole(id::TRACK_KIND) {
        Some(1) => Kind::Picture,
        Some(2) => Kind::Sound,
        Some(17) => Kind::Text,
        _ => Kind::Other,
    };
    let Some((lead, is_zlib)) = lead(&said) else { return Ok(None) };
    // (Pictures and sounds do not get smaller by it; what is looked for in their first bytes would not be there.)
    if is_zlib && matches!(kind, Kind::Picture | Kind::Sound) {
        return Ok(None);
    }
    let id = said.find(id::CODEC).unwrap_or_default();
    let private = said.find(id::PRIVATE).unwrap_or_default();
    let mut track = Track::new(kind, *b"????", (0, 0), second);
    track.id = u32::try_from(number).unwrap_or(u32::MAX);
    track.is_default =
        said.whole(id::IS_DEFAULT) != Some(0) && said.whole(id::IS_ENABLED) != Some(0);
    track.is_forced = said.whole(id::IS_FORCED).is_some_and(|own| own != 0);
    track.language = said.find(id::LANGUAGE).and_then(|own| own.first_chunk()).copied();
    let mut named = of_matroska(id);
    let mut setup = private;
    match kind {
        Kind::Picture => {
            picture(&mut track, &said.within(id::PICTURE));
            if id == b"V_MS/VFW/FOURCC" {
                // (A head of Windows' pictures, 40 bytes, with the codec's name in it.)
                setup = private.get(40..).unwrap_or_default();
                if let Some(own) = private.get(16..).and_then(<[u8]>::first_chunk) {
                    (named.codec, named.setup) = crate::avi::named(*own, setup);
                    if named.setup == crate::avi::WINDOWS {
                        setup = private;
                    }
                }
            } else if id == b"V_QUICKTIME" {
                // (Its description begins with its length, which some leave out.)
                let at = if private.first() == Some(&0) { 4 } else { 0 };
                let name = private.get(at..).and_then(<[u8]>::first_chunk);
                named.codec = name.copied().unwrap_or(named.codec);
            } else if id == b"V_PRORES" {
                named.codec = private.first_chunk().copied().unwrap_or(named.codec);
                named.depth = 0;
            }
        }
        Kind::Sound => sound(&mut track, &said.within(id::SOUND), (id, &mut named), &mut setup)?,
        Kind::Text | Kind::Other => {}
    }
    track.codec = named.codec;
    put(&mut track, *b"name", id)?;
    if !setup.is_empty() {
        put(&mut track, named.setup, setup)?;
    }
    let woven =
        if kind == Kind::Sound && id.starts_with(b"A_REAL/") { Woven::new(private) } else { None };
    if woven.is_some() && !lead.is_empty() {
        // (No program takes something off them.)
        return Ok(None);
    }
    let mut own = Entry {
        number,
        for_life: said.whole(id::TRACK_FOR_LIFE).unwrap_or(0),
        each: said.whole(id::EACH).unwrap_or(0),
        delay: said.whole(id::DELAY).unwrap_or(0),
        lead: Vec::new(),
        is_zlib,
        woven,
        kind: Some(kind),
        // (TrueHD can only be begun at some of its frames, which films mark.)
        is_free: kind != Kind::Picture && &named.codec != b"mlpa",
        depth: named.depth,
    };
    own.lead.try_reserve_exact(lead.len()).map_err(|_unavailable| Error::OutOfMemory)?;
    own.lead.extend_from_slice(lead);
    Ok(Some((track, own)))
}

/// What samples begin with that was taken off them, or whether each is a stream of zlib. `None` if they are changed in another way.
fn lead<'a>(said: &Said<'a>) -> Option<(&'a [u8], bool)> {
    let Said { data, own } = said.within(id::ENCODINGS);
    let mut lead: &[u8] = &[];
    let mut is_zlib = false;
    for (_, own) in elements(data, own).filter(|own| own.0 == id::ENCODING) {
        let own = Said { data, own };
        // (Bit 0 is for the samples, and it is what is meant if nothing is said.)
        if own.whole(id::SCOPE).unwrap_or(1) & 1 == 0 {
            continue;
        }
        let how = own.within(id::COMPRESSION);
        // (3 is that bytes were taken off. 0 is meant if nothing is said: zlib.)
        let algorithm = how.whole(id::ALGORITHM).unwrap_or(0);
        if own.whole(id::ENCODING_KIND).unwrap_or(0) != 0 || is_zlib || !lead.is_empty() {
            return None;
        }
        match algorithm {
            0 => is_zlib = true,
            3 => lead = how.find(id::STRIPPED).unwrap_or_default(),
            _ => return None,
        }
    }
    Some((lead, is_zlib))
}

fn picture(track: &mut Track, said: &Said<'_>) {
    let (wide, high) = (said.small(id::WIDTH).unwrap_or(0), said.small(id::HEIGHT).unwrap_or(0));
    track.size = (wide, high);
    let off = |id| said.small(id).unwrap_or(0);
    let (left, top, right, bottom) =
        (off(id::CROP_LEFT), off(id::CROP_TOP), off(id::CROP_RIGHT), off(id::CROP_BOTTOM));
    let side = |all: u32, from: u32, to: u32| {
        all.checked_sub(from)?.checked_sub(to).filter(|own| *own > 0)
    };
    if let (Some(width), Some(height)) = (side(wide, left, right), side(high, top, bottom))
        && (width, height) != (wide, high)
    {
        track.crop = Some(Crop { x: left, y: top, width, height });
    }
    let seen = track.crop.map_or(track.size, |own| (own.width, own.height));
    // How large it is to be shown: what is not said is as it is stored. (4 is that nobody knows.)
    let shown = |id, own| said.small(id).unwrap_or(own);
    let shown = (shown(id::SHOWN_WIDTH, seen.0), shown(id::SHOWN_HEIGHT, seen.1));
    if said.whole(id::SHOWN_UNIT).unwrap_or(0) < 4
        && ![shown.0, shown.1, seen.0, seen.1].contains(&0)
    {
        let times = |a: u32, b: u32| u64::from(a).saturating_mul(b.into());
        track.pixel = reduced(times(shown.0, seen.1), times(shown.1, seen.0));
    }
    let colour = said.within(id::COLOUR);
    // (2 is what is not told.)
    let read = |id| colour.whole(id).and_then(|own| u16::try_from(own).ok()).unwrap_or(2);
    let own = Colour {
        primaries: read(id::PRIMARIES),
        transfer: read(id::TRANSFER),
        matrix: read(id::MATRIX),
        is_full: match colour.whole(id::RANGE) {
            Some(1) => Some(false),
            Some(2) => Some(true),
            _ => None,
        },
    };
    let is_said = own.is_full.is_some() || [own.primaries, own.transfer, own.matrix] != [2; 3];
    track.colour = is_said.then_some(own);
    track.light = light(&colour);
    // (1 and 9 are for the upper field first, 6 and 14 for the lower one; what else they tell is of how whole pictures are stored.)
    track.fields = match said.whole(id::FIELD_ORDER) {
        Some(1 | 9) => Some(Fields { is_upper_stored_first: true, is_upper_shown_first: true }),
        Some(6 | 14) => Some(Fields { is_upper_stored_first: false, is_upper_shown_first: false }),
        _ => None,
    };
    // Degrees against the clock.
    let turned = said.within(id::PROJECTION).find(id::ROLL).and_then(broken).unwrap_or(0.0);
    let turns = floor(turned.abs() / 90.0).unwrap_or(0) & 3;
    let turns = u8::try_from(turns).unwrap_or(0);
    track.turn = if turned > 0.0 { 4u8.wrapping_sub(turns) & 3 } else { turns };
}

/// Sound, and what is known of it only from what sets its codec up.
fn sound(
    track: &mut Track,
    said: &Said<'_>,
    (id, named): (&[u8], &mut Named),
    setup: &mut &[u8],
) -> Result<(), Error> {
    // (8000 and one channel are meant if nothing is said.)
    let rate = said.find(id::RATE).and_then(broken).and_then(floor).unwrap_or(8000);
    let mut own = Sound {
        channels: said.small(id::CHANNELS).unwrap_or(1),
        rate: u32::try_from(rate).unwrap_or(0),
        bits: said.small(id::BITS).unwrap_or(0),
    };
    // Numbers as they are: 1 for those whose lowest byte comes first, as MP4 says it.
    let mut plain = match id {
        b"A_PCM/INT/LIT" => Some((*b"ipcm", 1)),
        b"A_PCM/INT/BIG" => Some((*b"ipcm", 0)),
        b"A_PCM/FLOAT/IEEE" => Some((*b"fpcm", 1)),
        _ => None,
    };
    if id == b"A_MS/ACM" {
        // What WAV files say of sound; here the lowest byte comes first.
        let two = |at: usize| {
            setup.get(at..).and_then(<[u8]>::first_chunk).map(|own| u16::from_le_bytes(*own))
        };
        let number = two(0).unwrap_or(0);
        // (0xFFFE is that the number comes later.)
        let number = if number == 0xFFFE { two(24).unwrap_or(0) } else { number };
        named.codec = of_wave(number);
        (track.speakers, track.speed) = crate::heard::of_wave(setup);
        own.bits = two(14).map_or(own.bits, u32::from);
        plain = matches!(&named.codec, b"ipcm" | b"fpcm").then_some((named.codec, 1));
        named.setup = if number == 0xFF { *b"esds" } else { PRIVATE };
        if number == 0xFF {
            *setup = setup.get(18..).unwrap_or_default();
        }
    }
    if let Some((codec, is_low)) = plain {
        // (Those of one byte have no sign, which MP4 has no name for, and QuickTime has.)
        named.codec = if codec == *b"ipcm" && own.bits <= 8 { *b"raw " } else { codec };
        let bits = u8::try_from(own.bits).unwrap_or(0);
        put(track, *b"pcmC", &[0, 0, 0, 0, is_low, bits])?;
    }
    track.sound = Some(own);
    Ok(())
}

/// How much is cut off a sample's end, in nanoseconds; below 0 it would be at its beginning, which is not done.
pub(crate) fn cut(own: &[u8]) -> u64 {
    signed(own).and_then(|own| u64::try_from(own).ok()).unwrap_or(0)
}

/// How light its pictures are.
fn light(colour: &Said<'_>) -> Option<Light> {
    let own = colour.within(id::SCREEN);
    // In units of which so many are 1, to the nearest.
    let read = |id: u32, units: f64| floor(own.find(id).and_then(broken)?.mul_add(units, 0.5));
    let point = |id: u32| {
        let read = |id| read(id, 50_000.0).and_then(|own| u16::try_from(own).ok());
        Some((read(id)?, read(id.checked_add(1)?)?))
    };
    let shade = |id| read(id, 10_000.0).and_then(|own| u32::try_from(own).ok());
    let screen = || {
        Some(Screen {
            red: point(id::RED)?,
            green: point(id::GREEN)?,
            blue: point(id::BLUE)?,
            white: point(id::WHITE)?,
            most: shade(id::LIGHTEST)?,
            least: shade(id::DARKEST)?,
        })
    };
    let level = |id| colour.small(id).filter(|own| *own > 0);
    Light { screen: screen(), most: level(id::MOST), mean: level(id::MEAN) }.told()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractions_are_as_small_as_they_can_be() {
        assert_eq!(reduced(1_000_000_000, 1_000_000), (1000, 1));
        assert_eq!(reduced(1_000_000_000, 41_666), (500_000_000, 20_833));
        assert_eq!(reduced(1024 * 576, 576 * 720), (64, 45));
        let (a, b) = reduced(u64::MAX, 1);
        assert_eq!((a, b), (u32::MAX, 1));
        assert_eq!(reduced(u64::MAX, 3 << 40).1, 512);
    }
}
