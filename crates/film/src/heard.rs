//! What a track's sound is, as its codec's own headers say it: for who wants to show it. Nothing is decoded.

use crate::boxes::four;
use crate::facts::Bits;
use crate::frames::{self, Form, part};
use crate::lossless;
use crate::plain::{low_four, low_two};
use crate::{Kind, Track};

/// How sound is coded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct SoundCoding {
    /// The name that the codec's specification has for the set of tools it uses (`HE-AAC`, `Layer III`), if it has such and it is known here.
    pub profile: Option<&'static str>,
    /// Which loudspeakers it is for, one bit for each, as WAV files have them: 1 front left, 2 front right, 4 the middle, 8 the one for low sounds, 0x10
    /// and 0x20 behind, 0x40 and 0x80 between the middle and the front ones, 0x100 behind in the middle, 0x200 and 0x400 at the sides, and from 0x800 on
    /// those above. 0 if it is not said.
    pub speakers: u32,
    /// Bits a second, as the file or the codec says it, which may be what was asked for and not what came of it. (Not of MP3, where each frame
    /// says its own.)
    pub speed: Option<u32>,
}

/// Loudspeakers as WAV files have them: those in front,
const FRONT: u32 = 3;
/// the one in the middle, that for low sounds,
const MIDDLE: u32 = 4;
const LOW: u32 = 8;
/// those behind, those between the front ones and the middle,
const BEHIND: u32 = 0x30;
const BETWEEN: u32 = 0xC0;
/// the one behind in the middle, those at the sides,
const BACK: u32 = 0x100;
const SIDES: u32 = 0x600;
/// and above: over the head, and in front left, middle and right.
const ABOVE: u32 = 0x800;
const HIGH_FRONT: u32 = 0x5000;
const HIGH_MIDDLE: u32 = 0x2000;

/// Those of FLAC, Vorbis and Opus by how many channels there are (RFC 9639, 9.1.3; Vorbis I, 4.3.9; RFC 7845, 5.1.1.2), which all mean the same ones.
const COUNTED: [u32; 9] = [
    0,
    MIDDLE,
    FRONT,
    FRONT | MIDDLE,
    FRONT | BEHIND,
    FRONT | MIDDLE | BEHIND,
    FRONT | MIDDLE | LOW | BEHIND,
    FRONT | MIDDLE | LOW | BACK | SIDES,
    FRONT | MIDDLE | LOW | BEHIND | SIDES,
];
/// Those of AAC by the number that it has for them (ISO/IEC 14496-3, table 1.19).
const AAC: [u32; 15] = [
    0,
    MIDDLE,
    FRONT,
    FRONT | MIDDLE,
    FRONT | MIDDLE | BACK,
    FRONT | MIDDLE | BEHIND,
    FRONT | MIDDLE | LOW | BEHIND,
    FRONT | MIDDLE | LOW | BEHIND | BETWEEN,
    0,
    0,
    0,
    FRONT | MIDDLE | LOW | BEHIND | BACK,
    FRONT | MIDDLE | LOW | BEHIND | SIDES,
    0,
    FRONT | MIDDLE | LOW | BEHIND | HIGH_FRONT,
];
/// Those of AC-3 (ETSI TS 102 366, table 4.3). The first is of two sounds that have nothing to do with each other.
const AC3: [u32; 8] = [
    0,
    MIDDLE,
    FRONT,
    FRONT | MIDDLE,
    FRONT | BACK,
    FRONT | MIDDLE | BACK,
    FRONT | SIDES,
    FRONT | MIDDLE | SIDES,
];
/// More of them that E-AC-3 can have, by the bits that MP4 has for them, the lowest first (ETSI TS 102 366, table F.2). Those without a place in WAV files are 0.
const MORE: [u32; 9] = [BETWEEN, BEHIND, BACK, ABOVE, 0, 0, HIGH_FRONT, HIGH_MIDDLE, 0];
/// Those of a core of DTS (ETSI TS 102 114, table 5-4), as far as there are names for them.
const DTS: [u32; 10] = [
    MIDDLE,
    0,
    FRONT,
    FRONT,
    FRONT,
    FRONT | MIDDLE,
    FRONT | BACK,
    FRONT | MIDDLE | BACK,
    FRONT | SIDES,
    FRONT | MIDDLE | SIDES,
];
/// What follows a core of DTS if there is more than that.
const DTS_MORE: [u8; 4] = [0x64, 0x58, 0x20, 0x25];

fn of(table: &[u32], own: u32) -> u32 {
    usize::try_from(own).ok().and_then(|own| table.get(own)).copied().unwrap_or(0)
}

/// Kinds of AAC (ISO/IEC 14496-3, table 1.17, and 23003-3).
fn aac_profile(own: u32) -> Option<&'static str> {
    Some(match own {
        1 => "Main",
        2 => "LC",
        3 => "SSR",
        4 => "LTP",
        5 => "HE-AAC",
        23 => "LD",
        29 => "HE-AAC v2",
        39 => "ELD",
        42 => "xHE-AAC",
        _ => return None,
    })
}

/// A kind of sound in MPEG-4: five bits, or eleven.
fn kind(bits: &mut Bits<'_>) -> Option<u32> {
    match bits.read(5)? {
        31 => bits.read(6)?.checked_add(32),
        own => Some(own),
    }
}

/// Samples a second: four bits, or 28.
fn rate(bits: &mut Bits<'_>) -> Option<()> {
    if bits.read(4)? == 15 { bits.skip(24) } else { Some(()) }
}

/// What sets a decoder of AAC up (ISO/IEC 14496-3, 1.6.2.1).
fn aac(own: &[u8]) -> Option<SoundCoding> {
    let mut bits = Bits::new(own);
    let first = kind(&mut bits)?;
    rate(&mut bits)?;
    let channels = bits.read(4)?;
    let later = if first == 2 && channels > 0 { more(&mut bits) } else { None };
    let is_two = later == Some(29) || first == 29;
    let told =
        SoundCoding { profile: aac_profile(later.unwrap_or(first)), ..SoundCoding::default() };
    // (The second makes two channels of one.)
    Some(SoundCoding { speakers: if is_two { FRONT } else { of(&AAC, channels) }, ..told })
}

/// Whether there is more than LC, said behind it for decoders that do not know it (1.6.6): 5 for sounds above, and 29 for two channels made of one as well.
fn more(bits: &mut Bits<'_>) -> Option<u32> {
    // How long a frame is, and two bits that are 0 in all but a few.
    if bits.read(3)? & 3 != 0 || bits.read(11)? != 0x2B7 || kind(bits)? != 5 || !bits.flag()? {
        return None;
    }
    let has_two = rate(bits).and_then(|()| Some(bits.read(11)? == 0x548 && bits.flag()?));
    Some(if has_two == Some(true) { 29 } else { 5 })
}

/// A part of `esds`: what is in one of this kind that `own` begins with. (Its length has up to four bytes, of which all but the last have the upper bit.)
fn descriptor(own: &[u8], kind: u8) -> Option<&[u8]> {
    let (first, mut rest) = own.split_first()?;
    for _ in 0..4 {
        let (long, after) = rest.split_first()?;
        rest = after;
        if long & 0x80 == 0 {
            break;
        }
    }
    (*first == kind).then_some(rest)
}

/// AAC in MP4 (ISO/IEC 14496-1, 7.2.6.5 and 6), or what sets the decoder up alone, as other films have it.
fn esds(own: &[u8]) -> Option<SoundCoding> {
    let Some(first) =
        own.get(4..).filter(|_| own.starts_with(&[0; 4])).and_then(|own| descriptor(own, 3))
    else {
        return aac(own);
    };
    // (What stands between is hardly ever there.)
    let own = first.get(3..).filter(|_| first.get(2).is_some_and(|own| own & 0xE0 == 0))?;
    let own = descriptor(own, 4)?;
    let speed = four(own, 9).filter(|own| *own > 0);
    let told = own.get(13..).and_then(|own| aac(descriptor(own, 5)?)).unwrap_or_default();
    Some(SoundCoding { speed, ..told })
}

/// Bits a second, to the nearest that is so many times a whole number: of 44,100 samples a second frames are longer and shorter by turns.
fn speed(own: &frames::Head, unit: u64) -> Option<u32> {
    let bits = u64::from(own.size).saturating_mul(8).saturating_mul(own.rate.into());
    let all = bits.checked_div(own.moments.into())?.saturating_add(unit.wrapping_shr(1));
    u32::try_from(all.checked_div(unit)?.checked_mul(unit)?).ok()
}

/// AC-3, by its first frame; and E-AC-3, if that is all there is of it: a second one has more channels, and does not say here which.
fn ac3(own: &[u8]) -> Option<SoundCoding> {
    let head = Form::Ac3.read(own)?;
    let all = u64::from_be_bytes(*own.first_chunk()?);
    let rest = usize::try_from(head.size).ok().and_then(|size| own.get(size..));
    let has_more = rest.and_then(|own| Form::Ac3.read(own)).is_some_and(|own| own.is_more);
    let is_old = head.codec == *b"ac-3";
    let mode = part(all, if is_old { 48 } else { 36 }, 3);
    let speakers = of(&AC3, mode);
    // (How many channels there are says whether one is for low sounds.)
    let low = if head.channels > speakers.count_ones() { LOW } else { 0 };
    let is_known = speakers > 0 && !has_more;
    Some(SoundCoding {
        profile: None,
        speakers: if is_known { speakers | low } else { 0 },
        speed: speed(&head, 1000).filter(|_| !has_more),
    })
}

/// What MP4 has of E-AC-3, `dec3` (ETSI TS 102 366, F.6): which channels there are in all, and whether there are things in it that have places of their own.
fn dec3(own: &[u8]) -> Option<SoundCoding> {
    let mut bits = Bits::new(own);
    let speed = bits.read(13)?.checked_mul(1000).filter(|own| *own > 0);
    let programs = bits.read(3)?;
    let mut speakers = 0;
    for which in 0..=programs {
        bits.skip(12)?;
        let mode = bits.read(3)?;
        let low = if bits.flag()? { LOW } else { 0 };
        bits.skip(3)?;
        let mut own = if mode == 0 { 0 } else { of(&AC3, mode) | low };
        if bits.read(4)? > 0 {
            let others = bits.read(9)?;
            for (which, speaker) in (0u32..).zip(MORE) {
                own |= if others.wrapping_shr(which) & 1 == 1 { speaker } else { 0 };
            }
        } else {
            bits.skip(1)?;
        }
        // (Others than the first are other programmes, such as what tells the blind what is to be seen.)
        speakers = if which == 0 { own } else { speakers };
    }
    let has_places = bits.skip(7).and_then(|()| bits.flag()) == Some(true);
    Some(SoundCoding { profile: has_places.then_some("Dolby Atmos"), speakers, speed })
}

/// DTS, by its core; if there is more, that may have other channels.
fn dts(own: &[u8]) -> Option<SoundCoding> {
    let more = |own: &[u8]| {
        let (kind, speakers) = lossless::dts(own).unwrap_or_default();
        Some(SoundCoding { profile: kind.or(Some("DTS-HD")), speakers, speed: None })
    };
    if own.starts_with(&DTS_MORE) {
        return more(own);
    }
    let head = Form::Dts.read(own)?;
    let size = usize::try_from(head.size).ok()?;
    if let Some(own) = own.get(size..).filter(|own| own.starts_with(&DTS_MORE)) {
        return more(own);
    }
    let speakers = of(&DTS, part(four(own, 7)?.into(), 36, 6));
    let low = if head.channels > speakers.count_ones() { LOW } else { 0 };
    let speakers = if speakers == 0 { 0 } else { speakers | low };
    Some(SoundCoding { profile: None, speakers, speed: speed(&head, 1) })
}

/// MPEG's layers.
fn mpeg(own: &[u8]) -> Option<SoundCoding> {
    let head = Form::Mpeg.read(own)?;
    let layer = 4u32.wrapping_sub(part(four(own, 0)?.into(), 45, 2));
    let (profile, is_even) = match layer {
        // (Its frames are counted in four bytes, which is too rough.)
        1 => ("Layer I", false),
        2 => ("Layer II", true),
        _ => ("Layer III", false),
    };
    Some(SoundCoding {
        profile: Some(profile),
        speakers: of(&COUNTED, head.channels),
        speed: speed(&head, 1000).filter(|_| is_even),
    })
}

/// The first of Vorbis' packets (Vorbis I, 4.2.2), wherever in the setup it is: how many channels there are, and how many bits a second were asked for.
fn vorbis(own: &[u8]) -> Option<SoundCoding> {
    /// What it begins with, and how many bytes it is looked for in: before it are how many packets there are, and how long they are.
    const MARK: &[u8] = b"\x01vorbis";
    const NEAR: usize = 64;
    let near = own.get(..NEAR).unwrap_or(own);
    let own = near.windows(30).find(|own| own.starts_with(MARK))?;
    let speed = low_four(own, 20).filter(|own| *own > 0 && own.cast_signed() > 0);
    let speakers = of(&COUNTED, u32::from(*own.get(11)?));
    Some(SoundCoding { profile: None, speakers, speed })
}

/// Opus, by what MP4 has of it or its own first packet (RFC 7845, 5.1): the same but for eight letters. Only two ways of dealing with channels name them.
fn opus(own: &[u8]) -> Option<SoundCoding> {
    let own = own.strip_prefix(b"OpusHead").unwrap_or(own);
    let count = u32::from(*own.get(1)?);
    let speakers = match own.get(10)? {
        0 | 1 => of(&COUNTED, count),
        _ => 0,
    };
    Some(SoundCoding { speakers, ..SoundCoding::default() })
}

/// What a file says of sound as WAV does: its loudspeakers, and how many bits it has a second.
pub(crate) fn of_wave(own: &[u8]) -> (u32, u32) {
    /// The numbers of a longer head, and of WMA Pro, which have the loudspeakers: at these bytes.
    const LONG: (u16, usize) = (0xFFFE, 20);
    const PRO: (u16, usize) = (0x162, 20);
    let number = low_two(own, 0).unwrap_or(0);
    let place = [LONG, PRO].into_iter().find(|own| own.0 == number);
    let speakers = place.and_then(|place| low_four(own, place.1)).unwrap_or(0);
    let count = low_two(own, 2).map_or(0, u32::from);
    let is_right = speakers.count_ones() == count;
    let speed = low_four(own, 8).unwrap_or(0).saturating_mul(8);
    (if is_right { speakers } else { 0 }, speed)
}

impl Track {
    /// How its sound is coded, by what the film has to set the codec up and by its first sample: the bytes that [`crate::Film::unpack`] gives of it, or none
    /// if they are not at hand. `None` if nothing is said of it, or it is no sound.
    #[must_use]
    pub fn sound_coding(&self, first: &[u8]) -> Option<SoundCoding> {
        if self.kind != Kind::Sound {
            return None;
        }
        let set = |name| self.setup(name);
        let own =
            match &self.codec {
                b"mp4a" => set(*b"esds").and_then(esds),
                b"adts" => {
                    let kind = part(four(first, 0)?.into(), 48, 2).wrapping_add(1);
                    let speakers = of(&AAC, part(u64::from_be_bytes(*first.first_chunk()?), 23, 3));
                    let profile = Form::Adts.read(first).and_then(|_| aac_profile(kind));
                    profile.map(|_| SoundCoding { profile, speakers, speed: None })
                }
                b"ac-3" => ac3(first),
                b"ec-3" => set(*b"dec3").and_then(dec3).or_else(|| ac3(first)),
                b"dtsc" | b"dtsh" | b"dtsl" => dts(first),
                b"mlpa" | b"mlp " => lossless::truehd(first)
                    .map(|(profile, speakers)| SoundCoding { profile, speakers, speed: None }),
                b"mpga" => mpeg(first),
                b"vorb" => set(*b"priv").and_then(vorbis),
                b"Opus" => set(*b"dOps").and_then(opus),
                b"fLaC" => Some(SoundCoding {
                    speakers: of(&COUNTED, self.sound.map_or(0, |own| own.channels)),
                    ..SoundCoding::default()
                }),
                _ => None,
            };
        let mut own = own.unwrap_or_default();
        // (What the file says itself of the loudspeakers is what someone meant, and of the speed the codec knows better.)
        if self.speakers > 0 {
            own.speakers = self.speakers;
        }
        own.speed = own.speed.or(Some(self.speed).filter(|own| *own > 0));
        (own != SoundCoding::default()).then_some(own)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(own: Option<SoundCoding>) -> (Option<&'static str>, u32, Option<u32>) {
        own.map(|own| (own.profile, own.speakers, own.speed)).unwrap()
    }

    /// Setups as programs write them: each kind by its own number, or as LC with the rest said behind it.
    #[test]
    fn kinds_of_aac() {
        assert_eq!(told(aac(&[0x12, 0x10])), (Some("LC"), FRONT, None));
        assert_eq!(told(aac(&[0x11, 0xB0])), (Some("LC"), 0x3F, None));
        // HE-AAC of 24,000 and 48,000 samples; and what makes two channels of one.
        assert_eq!(told(aac(&[0x2B, 0x11, 0x88, 0x00])), (Some("HE-AAC"), FRONT, None));
        assert_eq!(told(aac(&[0xEB, 0x09, 0x88, 0x00])), (Some("HE-AAC v2"), FRONT, None));
        assert_eq!(told(aac(&[0x13, 0x10, 0x56, 0xE5, 0x98])), (Some("HE-AAC"), FRONT, None));
        assert_eq!(
            told(aac(&[0x13, 0x08, 0x56, 0xE5, 0x9D, 0x48, 0x80])),
            (Some("HE-AAC v2"), FRONT, None)
        );
        // (It is said that there is none; or something else follows.)
        assert_eq!(told(aac(&[0x13, 0x10, 0x56, 0xE5, 0x00])), (Some("LC"), FRONT, None));
        assert_eq!(told(aac(&[0x13, 0x10, 0x56, 0xC5, 0x98])), (Some("LC"), FRONT, None));
        // USAC, whose number has eleven bits: 31, and 10 more than 32.
        assert_eq!(told(aac(&[0xF9, 0x46, 0x40])), (Some("xHE-AAC"), FRONT, None));
        assert_eq!(aac(&[0x12]), None);
    }

    /// What MP4 has of AAC: a part within a part, with lengths of one byte or of four, and the bits a second before what sets it up.
    #[test]
    fn parts_within_parts() {
        let inner = [
            &[4, 17, 0x40, 0x15, 0, 0, 0][..],
            &[0, 2, 0, 0],
            &[0, 1, 0xF4, 0],
            &[5, 2, 0x12, 0x10],
        ]
        .concat();
        let short = [&[0, 0, 0, 0, 3, 22, 0, 1, 0][..], &inner].concat();
        assert_eq!(told(esds(&short)), (Some("LC"), FRONT, Some(128_000)));
        let long = [&[0, 0, 0, 0, 3, 0x80, 0x80, 0x80, 22, 0, 1, 0][..], &inner].concat();
        assert_eq!(esds(&long), esds(&short));
        for end in 0..short.len() {
            let _own = esds(&short[..end]);
        }
    }

    /// `dec3` of 5.1 with two more behind, and with places above; and with another programme after it.
    #[test]
    fn more_channels_of_e_ac_3() {
        // 768 thousand, one programme: 48,000, version 16, a mode of 7, low sounds; one more frame each time, with those behind.
        let own = [0x18, 0x00, 0x20, 0x0F, 0x02, 0x02];
        assert_eq!(told(dec3(&own)), (None, 0x63F, Some(768_000)));
        let own = [0x18, 0x00, 0x20, 0x0F, 0x02, 0x02, 0x01, 0x10];
        assert_eq!(told(dec3(&own)), (Some("Dolby Atmos"), 0x63F, Some(768_000)));
        let own = [0x18, 0x00, 0x20, 0x0F, 0x00, 0x01, 0x10];
        assert_eq!(told(dec3(&own)), (Some("Dolby Atmos"), 0x60F, Some(768_000)));
        let own = [0x18, 0x01, 0x20, 0x0F, 0x00, 0x20, 0x02, 0x00];
        assert_eq!(told(dec3(&own)), (None, 0x60F, Some(768_000)));
        assert_eq!(dec3(&own[..5]), None);
    }

    /// Bytes by lot are no harm to anything here.
    #[test]
    fn any_bytes_can_be_asked() {
        let mut seed = 1u32;
        for turn in 0..20_000usize {
            let mut own = [0u8; 90];
            for to in &mut own {
                seed ^= seed.wrapping_shl(13);
                seed ^= seed.wrapping_shr(17);
                seed ^= seed.wrapping_shl(5);
                *to = if seed & 0x300 == 0 { 0 } else { seed.to_le_bytes()[2] };
            }
            let starts: [&[u8]; 5] =
                [&[], &[0x0B, 0x77], &[0x7F, 0xFE, 0x80, 0x01], &[0xFF, 0xFD], b"\x01vorbis"];
            let start = starts[turn.wrapping_rem(5)];
            own[..start.len()].copy_from_slice(start);
            let own = own.get(..turn.wrapping_rem(91)).unwrap();
            let _all = (aac(own), esds(own), ac3(own), dec3(own), dts(own), mpeg(own));
            let _all =
                (vorbis(own), opus(own), of_wave(own), lossless::dts(own), lossless::truehd(own));
        }
    }
}
