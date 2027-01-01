//! What an MXF says of its tracks (SMPTE ST 377-1, 9 and annexes A to G): sets of items that refer to each other.

use crate::entry::{put, reduced};
use crate::plain::numbers;
use crate::{Colour, Error, Kind, Sound, Track};

/// The most bytes of sets that are kept: thirty times what Avid's programs write, without what they say of their own kinds of sets.
const MOST: usize = 1 << 22;
/// And the most sets: each is looked at a few times for each track.
const SETS: usize = 1 << 14;
/// How many names of others are read of one set, and how many packages are looked at where nothing says which one it is: more than there are tracks.
const NAMES: usize = 256;

/// How many clips of a track are followed to where they are shown.
const CLIPS: usize = 8;

/// The kinds of sets that are of use, by the 15th byte of their keys.
const SEQUENCE: u8 = 0x0F;
const CLIP: u8 = 0x11;
const CONTAINER: u8 = 0x23;
const MATERIAL: u8 = 0x36;
const SOURCE: u8 = 0x37;
const TRACK: u8 = 0x3B;
const SEVERAL: u8 = 0x44;
/// Those that describe what is stored: of any kind, of pictures (with two for how colours are stored, and that of MPEG-2), of data, and of sound.
const DESCRIPTORS: [u8; 9] = [0x25, 0x27, 0x28, 0x29, 0x51, 0x43, 0x42, 0x47, 0x48];

/// How long the name is that a package has for the whole world.
const NAME: usize = 32;

/// All sets that are of use, as they are in the file: for each its kind, how many bytes it has, and these.
#[derive(Debug, Default)]
pub(crate) struct Sets {
    all: Vec<u8>,
    count: usize,
}

/// One of them: items, each with a number, how many bytes it has, and these.
#[derive(Debug, Clone, Copy)]
struct Set<'a> {
    kind: u8,
    items: &'a [u8],
}

impl<'a> Set<'a> {
    fn item(self, number: u16) -> Option<&'a [u8]> {
        let mut rest = self.items;
        while let Some((head, more)) = rest.split_first_chunk::<4>() {
            let (own, after) =
                more.split_at_checked(usize::from(u16::from_be_bytes([head[2], head[3]])))?;
            if u16::from_be_bytes([head[0], head[1]]) == number {
                return Some(own);
            }
            rest = after;
        }
        None
    }

    fn four(self, number: u16) -> Option<u32> {
        self.item(number)?.first_chunk().map(|own| u32::from_be_bytes(*own))
    }

    fn eight(self, number: u16) -> Option<i64> {
        self.item(number)?.first_chunk().map(|own| i64::from_be_bytes(*own))
    }

    /// Two numbers, one over the other, of which neither is 0.
    fn ratio(self, number: u16) -> Option<(u32, u32)> {
        let (one, other) = self.item(number)?.split_first_chunk()?;
        let own = (u32::from_be_bytes(*one), u32::from_be_bytes(*other.first_chunk()?));
        (own.0 > 0 && own.1 > 0).then_some(own)
    }

    /// The names of others.
    fn others(self, number: u16) -> &'a [[u8; 16]] {
        let own = self.item(number).and_then(|own| own.get(8..)).unwrap_or_default();
        let own = own.as_chunks::<16>().0;
        own.get(..NAMES).unwrap_or(own)
    }

    fn is_named_in(self, names: &[[u8; 16]]) -> bool {
        self.item(0x3C0A).and_then(|own| own.first_chunk()).is_some_and(|own| names.contains(own))
    }

    /// The byte of a label that tells it from others of its kind.
    fn label(self, number: u16, at: usize) -> u8 {
        self.item(number).and_then(|own| own.get(at)).copied().unwrap_or(0)
    }
}

/// What a track of plain sound has a block of, in bytes, and how many of these come a second; or how the 8 channels of AES3 are to be taken apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Plain {
    pub(crate) block: u32,
    pub(crate) rate: u32,
    pub(crate) channels: u32,
    pub(crate) bytes: u32,
}

impl Sets {
    /// Keeps a set of this key, if it is of use.
    pub(crate) fn add(&mut self, key: [u8; 16], own: &[u8]) -> Result<(), Error> {
        let kind = key[14];
        let is_set = key[4..6] == [2, 0x53] && key[8..14] == [0x0D, 1, 1, 1, 1, 1];
        let is_wanted =
            matches!(kind, SEQUENCE | CLIP | CONTAINER | MATERIAL | SOURCE | TRACK | SEVERAL)
                || DESCRIPTORS.contains(&kind);
        // (One without a name is of no use.)
        if !is_set || !is_wanted || (Set { kind, items: own }).item(0x3C0A).is_none() {
            return Ok(());
        }
        let size = u32::try_from(own.len()).map_err(|_e| Error::TooLarge)?;
        let more = own.len().saturating_add(5);
        // (What comes after so many is left out: what the file has can still be found without it.)
        if self.all.len().saturating_add(more) > MOST || self.count >= SETS {
            return Ok(());
        }
        self.all.try_reserve(more).map_err(|_e| Error::OutOfMemory)?;
        self.count = self.count.saturating_add(1);
        self.all.push(kind);
        self.all.extend_from_slice(&size.to_be_bytes());
        self.all.extend_from_slice(own);
        Ok(())
    }

    pub(crate) fn clear(&mut self) {
        self.all.clear();
        self.count = 0;
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    fn each(&self) -> impl Iterator<Item = Set<'_>> {
        let mut rest = &self.all[..];
        std::iter::from_fn(move || {
            let (head, more) = rest.split_first_chunk::<5>()?;
            let [kind, a, b, c, d] = *head;
            let size = usize::try_from(u32::from_be_bytes([a, b, c, d])).ok()?;
            let (items, after) = more.split_at_checked(size)?;
            rest = after;
            Some(Set { kind, items })
        })
    }

    fn named(&self, name: [u8; 16]) -> Option<Set<'_>> {
        self.each().find(|own| own.item(0x3C0A) == Some(&name[..]))
    }

    /// One that another refers to.
    fn other(&self, own: Set<'_>, number: u16) -> Option<Set<'_>> {
        self.named(*own.item(number)?.first_chunk()?)
    }

    /// The package whose essence a stream is.
    fn package(&self, body: u32) -> Option<Set<'_>> {
        let sources = || self.each().filter(|own| own.kind == SOURCE);
        let mut told = self.each().filter(|own| own.kind == CONTAINER);
        let name = told.find(|own| own.four(0x2707) == Some(body)).and_then(|own| own.item(0x2701));
        let known = name.and_then(|name| sources().find(|own| own.item(0x4401) == Some(name)));
        // (Or else the first that describes something stored, if nothing says whose it is.)
        known.or_else(|| sources().take(NAMES).find(|own| self.other(*own, 0x4701).is_some()))
    }

    /// The track of an element, by the number in its key; or the only one there is, if the stream `is_one` element and no number is right.
    fn track(&self, package: Set<'_>, number: u32, is_one: bool) -> Option<Set<'_>> {
        // (Each set is looked at once, and not once for each name.)
        let names = package.others(0x4403);
        let all = || self.each().filter(|own| own.kind == TRACK && own.is_named_in(names));
        let known = all().find(|own| own.four(0x4804) == Some(number));
        known.or_else(|| all().find(|own| is_one && own.four(0x4804).unwrap_or(0) > 0))
    }

    /// What describes the track of this number: of several, the one that says so, or else the first of its kind.
    fn descriptor(&self, package: Set<'_>, id: u32, kind: Kind) -> Option<Set<'_>> {
        let own = self.other(package, 0x4701)?;
        if own.kind != SEVERAL {
            return Some(own);
        }
        let names = own.others(0x3F01);
        let all = || self.each().filter(|own| own.is_named_in(names));
        let is_it = |own: &Set<'_>| match kind {
            Kind::Picture => own.item(0x3203).is_some(),
            Kind::Sound | Kind::Text | Kind::Other => own.item(0x3D03).is_some(),
        };
        all().find(|own| own.four(0x3006) == Some(id)).or_else(|| all().find(is_it))
    }

    /// A track for an element of a stream, whose times are in its edit units; and what its sound is made of, if that is plain. `None` if nothing
    /// says how many units a second has, unless `second` does.
    pub(crate) fn made(
        &self,
        (body, number): (u32, u32),
        (kind, codec): (Kind, [u8; 4]),
        second: Option<(u32, u32)>,
        is_one: bool,
    ) -> Result<Option<(Track, Plain)>, Error> {
        let package = self.package(body);
        let own = package.and_then(|own| self.track(own, number, is_one));
        let id = own.and_then(|own| own.four(0x4801)).unwrap_or(0);
        let Some(second) = own.and_then(|own| own.ratio(0x4B01)).or(second) else {
            return Ok(None);
        };
        let mut track = Track::new(kind, codec, (0, 0), second);
        track.id = id;
        let mut plain = Plain::default();
        if let Some(said) = package.and_then(|own| self.descriptor(own, id, kind)) {
            if kind == Kind::Picture {
                picture(&mut track, said);
            } else {
                plain = sound(&mut track, said)?;
            }
        }
        if let Some((package, own)) = package.zip(own) {
            self.times(&mut track, package, own);
        }
        Ok(Some((track, plain)))
    }

    /// When it begins and ends, as what is to be shown of the file says.
    fn times(&self, track: &mut Track, package: Set<'_>, own: Set<'_>) {
        // (What comes before is there to decode the rest.)
        let origin = own.eight(0x4B02).unwrap_or(0).max(0);
        track.starts = origin;
        track.long = self.other(own, 0x4803).and_then(|own| own.eight(0x0202));
        // (An open file says -1.)
        track.long = track.long.filter(|own| *own >= 0);
        // What is shown has a track of a sequence of clips, of which one is of this track: that is followed back from the clip.
        let (name, id) = (package.item(0x4401).filter(|own| own.len() == NAME), own.four(0x4801));
        let clips = self.each().filter(|own| {
            own.kind == CLIP && name.is_some() && own.item(0x1101) == name && own.four(0x1102) == id
        });
        for clip in clips.take(CLIPS) {
            let Some(own_name) = clip.item(0x3C0A) else { continue };
            let is_first = |own: &Set<'_>| {
                own.kind == SEQUENCE
                    && own.others(0x1001).first().is_some_and(|own| own == own_name)
            };
            let Some(parts) = self.each().find(is_first) else { continue };
            let is_its =
                |own: &Set<'_>| own.kind == TRACK && own.item(0x4803) == parts.item(0x3C0A);
            // (If both count by the same.)
            let is_alike = |shown: &Set<'_>| shown.ratio(0x4B01) == own.ratio(0x4B01);
            if !self.each().find(is_its).is_some_and(|shown| is_alike(&shown)) {
                continue;
            }
            track.is_edited |= parts.others(0x1001).len() > 1;
            track.starts = origin.saturating_add(clip.eight(0x1201).unwrap_or(0).max(0));
            let long = clip.eight(0x0202).filter(|own| *own > 0);
            track.ends = long.map(|own| track.starts.saturating_add(own));
            track.long = long.or(track.long);
            return;
        }
    }
}

/// What is said of pictures (annex G).
fn picture(track: &mut Track, own: Set<'_>) {
    let stored = (own.four(0x3203).unwrap_or(0), own.four(0x3202).unwrap_or(0));
    let shown = (own.four(0x3209).unwrap_or(0), own.four(0x3208).unwrap_or(0));
    let (width, mut height) = if shown.0 > 0 && shown.1 > 0 { shown } else { stored };
    // (Of two fields, or of two halves of the lines, it is how high one is.)
    if matches!(own.label(0x320C, 0), 1 | 4) {
        height = height.saturating_mul(2);
    }
    track.size = (width, height);
    if let Some((across, down)) = own.ratio(0x320E).filter(|_| width > 0 && height > 0) {
        let wide = u64::from(across).saturating_mul(height.into());
        track.pixel = reduced(wide, u64::from(down).saturating_mul(width.into()));
    }
    // (The last byte of each label that differs: measured on what `FFmpeg` writes for each number.)
    let primaries = match own.label(0x3219, 13) {
        1 => 6,
        2 => 5,
        3 => 1,
        4 => 9,
        5 => 10,
        6 => 12,
        10 => 11,
        _ => 2,
    };
    let transfer = match own.label(0x3210, 13) {
        1 => 5,
        2 => 1,
        3 => 7,
        5 => 12,
        6 => 8,
        7 => 17,
        8 => 11,
        9 => 14,
        10 => 16,
        11 => 18,
        _ => 2,
    };
    let matrix = match own.label(0x321A, 13) {
        1 => 6,
        2 => 1,
        3 => 7,
        5 => 0,
        6 => 9,
        _ => 2,
    };
    // (Black is 0 only if all numbers are used.)
    let is_full = own.four(0x3304).map(|own| own == 0);
    if (primaries, transfer, matrix) != (2, 2, 2) || is_full.is_some() {
        track.colour = Some(Colour { primaries, transfer, matrix, is_full });
    }
}

/// What is said of sound.
fn sound(track: &mut Track, own: Set<'_>) -> Result<Plain, Error> {
    let (rate, by) = own.ratio(0x3D03).unwrap_or((0, 1));
    let rate = rate.checked_div(by).unwrap_or(0);
    let (channels, bits) = (own.four(0x3D07).unwrap_or(0), own.four(0x3D01).unwrap_or(0));
    track.sound = Some(Sound { channels, rate, bits });
    let bytes = if track.codec == *b"ipcm" { bits.div_ceil(8) } else { 1 };
    if track.codec == *b"ipcm" {
        numbers(track, bytes, true)?;
    }
    Ok(Plain { block: channels.saturating_mul(bytes), rate, channels, bytes })
}

/// What a picture is coded with, by what it begins with: labels differ from writer to writer, and some say nothing. With it goes what sets a codec up.
pub(crate) fn codec(own: &[u8]) -> [u8; 4] {
    let units = || {
        let all = own.windows(4);
        all.filter_map(|own| if let [0, 0, 1, kind] = own { Some(*kind) } else { None })
    };
    let first = units().next();
    let vc3 = |own: &[u8; 0x2C]| {
        own[..2] == [0, 0] && own[0x28..0x2A] == [0, 0] && matches!(own[0x2A], 4 | 5)
    };
    match own {
        [0x1F, 7, 0, ..] => *b"dvc ",
        [0xFF, 0x4F, 0xFF, 0x51, ..] => *b"mjp2",
        [0xFF, 0xD8, 0xFF, ..] => *b"jpeg",
        [_, _, _, _, b'i', b'c', b'p', b'f', ..] => *b"apch",
        _ if own.first_chunk().is_some_and(vc3) => *b"AVdn",
        _ => match first {
            Some(0 | 0xB0 | 0xB5 | 0xB6 | 0x20..=0x2F) if units().any(|own| own == 0xB6) => {
                *b"mp4v"
            }
            // (A picture, a head, or a group of pictures.)
            Some(0 | 0xB3 | 0xB8) => *b"mpgv",
            Some(0x0F) => *b"vc-1",
            Some(own) if matches!(own & 0x7F, 0x40 | 0x42 | 0x46) => *b"hev1",
            Some(own) if matches!(own & 0x9F, 1 | 5 | 6 | 7 | 8 | 9) => *b"avc3",
            _ => *b"????",
        },
    }
}

/// Puts what sets its codec up into a track, from its first sample: the headers of MPEG-1 and MPEG-2, as films in packets have them.
pub(crate) fn headers(track: &mut Track, own: &[u8]) -> Result<(), Error> {
    if track.codec != *b"mpgv" {
        return Ok(());
    }
    let unit = |from: usize, wanted: &dyn Fn(u8) -> bool| {
        let rest = own.get(from..)?;
        let at = rest.windows(4).position(|own| {
            own.starts_with(&[0, 0, 1]) && own.get(3).is_some_and(|own| wanted(*own))
        })?;
        Some(from.saturating_add(at))
    };
    let Some(from) = unit(0, &|own| own == 0xB3) else { return Ok(()) };
    // (Up to the group or the picture.)
    let end = unit(from, &|own| matches!(own, 0xB8 | 0)).unwrap_or(own.len());
    let own = own.get(from..end).unwrap_or_default();
    let is_two = own.windows(4).any(|own| own == [0, 0, 1, 0xB5]);
    track.codec = if is_two { *b"mpg2" } else { *b"mpg1" };
    put(track, *b"priv", own)
}
