//! AVI, as Microsoft made it (1992) and Matrox's `OpenDML` made it larger (1996): lists of chunks, with an index at the end or in parts, or none.
//!
//! No sample has a time of its own: pictures count, and so does what sound there was before.

use crate::Repaint;
use crate::entry::put;
use crate::line::{Line, One};
use crate::note::{About, Head, Letters, Notes};
use crate::plain::{Rows, list, low_eight, low_four, low_two, wave};
use crate::{Error, Kind, Sample, Shown, Track, wide};

/// So much is wanted at least where chunks are read: more than any head of a stream has but for its colours and what sets its codec up.
pub(crate) const PIECE: usize = 1 << 16;
/// So much is wanted at a time where only the heads of samples are looked at.
const HEADS: usize = 1 << 12;
/// So many bytes of a picture are looked at to know its kind: more than all that comes before it mostly has.
const LOOKED_AT: usize = 256;
/// And so many of the first one, for what sets its codec up: 5 times what a film of H.264 has there with the note that its usual encoder adds.
const FIRST: usize = 1 << 12;
/// The most streams that are read. (Their names have two digits.)
const STREAMS: usize = 100;
/// The most parts of an index that one stream can have: of a gigabyte each, as they are written.
const PARTS: usize = 1 << 14;
/// A stream's rate that is off by no more than one part in so many of what its sound's description says is that one, rounded. (The farthest in 69
/// real files is off by one in 650. One that is farther off is meant so, or the description is wrong.)
const ROUNDED: u128 = 100;
/// In the old index: decoding can begin here.
const KEY: u32 = 0x10;
/// In the new one: it can not.
const NO_KEY: u32 = 1 << 31;

/// Names that pictures of the same kind have, and what they are called here.
const NAMES: [(&[&[u8; 4]], [u8; 4]); 18] = [
    (
        &[
            b"XVID", b"DIVX", b"DX50", b"FMP4", b"MP4V", b"M4S2", b"MP4S", b"3IV2", b"RMP4",
            b"DXGM", b"BLZ0", b"HDX4",
        ],
        *b"mp4v",
    ),
    (&[b"DIV3", b"DIV4", b"DIV5", b"DIV6", b"MP43", b"MPG3", b"AP41", b"COL1"], *b"MP43"),
    (&[b"DIV2", b"MP42"], *b"MP42"),
    (&[b"MPG4", b"MP41"], *b"MPG4"),
    (&[b"H264", b"X264", b"AVC1", b"DAVC", b"VSSH"], *b"avc3"),
    (&[b"HEVC", b"H265", b"HEV1", b"HVC1"], *b"hev1"),
    (&[b"MPEG", b"MPG1", b"PIM1", b"MPG2", b"MMES", b"VCR2", b"EM2V", b"LMP2"], *b"mpgv"),
    (&[b"MJPG", b"JPEG", b"AVRN", b"DMB1", b"AVDJ", b"IJPG"], *b"jpeg"),
    (&[b"VP80"], *b"vp08"),
    (&[b"VP90"], *b"vp09"),
    (&[b"AV01"], *b"av01"),
    (&[b"WVC1"], *b"vc-1"),
    (&[b"CVID"], *b"cvid"),
    (&[b"CRAM", b"MSVC", b"WHAM"], *b"CRAM"),
    // (Numbers of Windows' own, in the place of a name: packed pixels of 8 bits, and of 4.)
    (&[&[1, 0, 0, 0], &[2, 0, 0, 0], b"MRLE", b"RLE "], *b"mrle"),
    (&[b"RPZA", b"AZPR"], *b"rpza"),
    (&[b"SMC "], *b"smc "),
    (&[b"DVSD", b"DV25", b"DVC ", b"DVCS", b"CDVC"], *b"dvc "),
];

/// What all of Windows' description of pictures is called, as a box: as the chunk that it is in AVI.
pub(crate) const WINDOWS: [u8; 4] = *b"strf";

/// What a stream's samples are counted by.
#[derive(Debug, Clone, Copy, Default)]
struct Count {
    /// So many units each second, over so many.
    rate: u64,
    scale: u32,
    /// How many bytes one unit has, or 0 where each chunk is one.
    size: u32,
    /// The rate that is counted by here.
    second: (u32, u32),
    /// When the stream begins, by that rate.
    start: u64,
}

impl Count {
    /// When something begins before which there are so many units.
    fn time(&self, units: u64) -> u64 {
        let over = u128::from(self.rate).saturating_mul(self.second.1.into()).max(1);
        let all = u128::from(units).saturating_mul(self.scale.into());
        let all = all.saturating_mul(self.second.0.into());
        u64::try_from(all.checked_div(over).unwrap_or(0)).unwrap_or(u64::MAX)
    }

    /// Counts by what the sound's own description says, if that is nearly the same: so many bytes for so many samples, of which there are `rate`
    /// each second. (The head of the stream has a rounded number there, which is off by up to a few seconds in an hour.)
    fn refine(&mut self, (bytes, moments): (u32, u32), rate: u32) {
        let own = u64::from(rate).saturating_mul(bytes.into());
        // (Both as bytes each second, times both scales.)
        let here = u128::from(own).saturating_mul(self.scale.into());
        let there = u128::from(self.rate).saturating_mul(self.size.into());
        let there = there.saturating_mul(moments.into());
        if here > 0 && here.abs_diff(there).saturating_mul(ROUNDED) <= here {
            (self.rate, self.scale, self.size) = (own, moments, 1);
        }
    }
}

/// How many bytes are how many samples of sound, if its description says so.
fn block(own: &[u8], rows: &Rows) -> Option<(u32, u32)> {
    if let Rows::Same { bytes, moments, .. } = rows {
        return Some((*bytes, *moments));
    }
    // MP3 whose frames all have one size (2: none is a byte longer): that size in bytes, and how many frames that is, of 1152 samples, or of
    // half as many where there are less than 32,000 a second.
    let is_one = low_two(own, 0) == Some(0x55) && low_four(own, 20) == Some(2);
    let (bytes, frames) = (low_two(own, 24)?, low_two(own, 26)?);
    let each = if low_four(own, 4)? < 32_000 { 576 } else { 1152 };
    (is_one && bytes > 0 && frames > 0)
        .then(|| (bytes.into(), u32::from(frames).saturating_mul(each)))
}

/// One of the streams.
#[derive(Debug, Default)]
struct Stream {
    /// What `strh` says it is.
    kind: [u8; 4],
    count: Count,
    track: Option<usize>,
    /// Another of the same samples: DV can have its sound in them.
    sound: Option<usize>,
    line: Line,
    /// Bytes or chunks up to here.
    all: u64,
    /// Where the parts of its index are.
    parts: Vec<(u64, u32)>,
    palettes: Vec<Repaint>,
}

/// What is read next.
#[derive(Debug, Clone, Copy)]
enum Stage {
    /// Lists and chunks up to the samples; and those after them, which should be an index.
    Lists,
    /// The old index: where it ends, and what its places are counted from, once that is known.
    Index {
        end: u64,
        base: Option<u64>,
    },
    /// The new one: which part of which stream, and what its places are counted from while it is read.
    Part {
        stream: usize,
        part: usize,
        open: Option<Open>,
    },
    /// There is none, so each sample's head is looked at.
    Walk,
    /// All are known, and the first of this stream has what sets its codec up: so many bytes of it are wanted.
    First {
        stream: usize,
        size: usize,
    },
    Over,
}

/// A part of the new index: where its entries end, and where they count from.
#[derive(Debug, Clone, Copy)]
struct Open {
    end: u64,
    base: u64,
}

/// A film of this kind, as far as it is known.
#[derive(Debug)]
pub(crate) struct Avi {
    at: u64,
    stage: Stage,
    streams: Vec<Stream>,
    /// Where the samples begin and end: after the name of their list.
    samples: Option<(u64, u64)>,
    room: usize,
    pub(crate) notes: Notes,
    pub(crate) skipped: usize,
}

/// Whether a file begins like one of these.
pub(crate) fn is_one(own: &[u8]) -> bool {
    own.starts_with(b"RIFF") && matches!(own.get(8..12), Some(b"AVI " | b"AVIX" | b"AVI\x19"))
}

/// A chunk's name, and how many bytes come after it and the number itself.
fn head(own: &[u8]) -> Option<([u8; 4], u32)> {
    Some((*own.first_chunk()?, low_four(own, 4)?))
}

/// Which stream's sample a chunk of this name is.
fn number(name: [u8; 4]) -> Option<usize> {
    let [high, low, kind @ ..] = name;
    let is_sample = matches!(&kind, b"dc" | b"db" | b"wb" | b"tx" | b"sb" | b"iv" | b"AC");
    let digit = |own: u8| own.is_ascii_digit().then(|| usize::from(own.wrapping_sub(b'0')));
    is_sample.then_some(digit(high)?.saturating_mul(10).saturating_add(digit(low)?))
}

/// Which stream's palette a chunk of this name changes.
fn repaints([high, low, kind @ ..]: [u8; 4]) -> Option<usize> {
    if kind == *b"pc" { number([high, low, b'd', b'c']) } else { None }
}

/// With its chunk's end, that of the byte that makes it even.
fn after(at: u64, size: u32) -> u64 {
    at.saturating_add(8).saturating_add(size.into()).saturating_add(u64::from(size & 1))
}

/// Whether a picture is whole by itself, by its first bytes: where no index says so.
pub(crate) fn is_whole(codec: [u8; 4], own: &[u8]) -> bool {
    let first = own.first().copied().unwrap_or(0);
    let own = own.get(..LOOKED_AT).unwrap_or(own);
    // The bytes after each start code: which kind of unit it is, and its beginning.
    let mut units = own.windows(5).filter(|own| own.starts_with(&[0, 0, 1]));
    match &codec {
        // (A sequence's head, or a picture of the first kind.)
        b"mp4v" => {
            units.any(|own| matches!(own, [_, _, _, 0x20..=0x2F, _] | [_, _, _, 0xB6, 0..=0x3F]))
        }
        b"mpgv" => units.any(|own| matches!(own, [_, _, _, 0xB3, _])),
        b"avc3" => units.any(|own| matches!(own, [_, _, _, kind, _] if matches!(kind & 31, 5 | 7))),
        b"MP43" | b"MP42" => first < 0x40,
        b"jpeg" | b"raw " | b"dvc " | b"HFYU" | b"FFVH" => true,
        _ => false,
    }
}

/// DV with its sound in the same samples ("type 1"). What describes it is what the tape says, and all of that is in each sample too.
fn taped(count: &Count) -> Option<Track> {
    // (It has 25 pictures a second of 576 lines, or a little less than 30 of 480.)
    let is_25 = count.rate.checked_div(count.scale.into())? <= 25;
    let size = (720, if is_25 { 576 } else { 480 });
    (count.rate > 0).then(|| Track::new(Kind::Picture, *b"dvc ", size, count.second))
}

/// The codec that Windows gives this name, and the name of what sets it up, which is `more`.
pub(crate) fn named(name: [u8; 4], more: &[u8]) -> ([u8; 4], [u8; 4]) {
    let upper = name.map(|own| own.to_ascii_uppercase());
    let known = NAMES.iter().find(|all| all.0.iter().any(|own| **own == upper));
    let codec = known.map_or(name, |own| own.1);
    match &codec {
        b"mp4v" => (codec, *b"esds"),
        b"avc3" if more.first() == Some(&1) => (*b"avc1", *b"avcC"),
        // (These go by how many bits a pixel has, and by the palette or tables of codes: all of Windows' description says that.)
        b"cvid" | b"CRAM" | b"mrle" | b"rpza" | b"smc " | b"HFYU" | b"FFVH" => (codec, WINDOWS),
        _ => (codec, *b"priv"),
    }
}

/// What a sample begins with, up to its first slice, if there is what sets the codec up. (After start codes: nothing here says how long a unit is.)
pub(crate) fn settings(codec: [u8; 4], own: &[u8]) -> Option<([u8; 4], &[u8])> {
    let mut is_there = false;
    let mut last = 0;
    for (own, at) in own.windows(4).zip(0..usize::MAX) {
        let &[0, 0, 1, kind] = own else { continue };
        let (is_slice, is_one) = if codec == *b"avc3" {
            (matches!(kind & 31, 1..=5), kind & 31 == 7)
        } else {
            (kind & 0x7E < 64, kind & 0x7E == 66)
        };
        last = at;
        if is_slice {
            break;
        }
        is_there |= is_one;
    }
    // (Without a slice, the last unit may go on beyond what is there.)
    let name = if codec == *b"avc3" { *b"avcC" } else { *b"hvcC" };
    if is_there { Some((name, own.get(..last)?)) } else { None }
}

/// What a stream of pictures is, by the head of a picture as Windows has them.
pub(crate) fn picture(own: &[u8], second: (u32, u32)) -> Result<Option<Track>, Error> {
    let read = |at| low_four(own, at).unwrap_or(0);
    let name = own.get(16..).and_then(<[u8]>::first_chunk::<4>).copied().unwrap_or_default();
    // (Without a name it is plain: 0, and 3 for one whose colours are told by masks.)
    let is_plain = name.iter().skip(1).all(|own| *own == 0);
    let more = own.get(40..).unwrap_or_default();
    let (codec, setup) = named(name, more);
    let is_plain = is_plain && codec == name;
    let codec = if is_plain { *b"raw " } else { codec };
    let size = (read(4), read(8).cast_signed().unsigned_abs());
    if second.0 == 0 || second.1 == 0 {
        return Ok(None);
    }
    let mut track = Track::new(Kind::Picture, codec, size, second);
    track.is_counted = true;
    if is_plain || setup == WINDOWS {
        put(&mut track, setup, own)?;
    } else if !more.is_empty() {
        put(&mut track, setup, more)?;
    }
    Ok(Some(track))
}

impl Avi {
    pub(crate) fn new(room: usize) -> Self {
        Self {
            at: 0,
            stage: Stage::Lists,
            streams: Vec::new(),
            samples: None,
            room,
            notes: Notes::default(),
            skipped: 0,
        }
    }

    /// Reads what is in these bytes, which are those from `from` on. Returns which are wanted next, or `None` if there are no more.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        loop {
            let own = usize::try_from(self.at.saturating_sub(from)).ok();
            let own = own.and_then(|own| bytes.get(own..)).unwrap_or_default();
            let left = length.saturating_sub(self.at);
            let is_all = wide(own.len()) >= left;
            let least = match self.stage {
                Stage::Walk => LOOKED_AT.saturating_add(8),
                Stage::Lists => PIECE,
                Stage::First { size, .. } => size,
                Stage::Index { .. } | Stage::Part { .. } | Stage::Over => 32,
            };
            if own.len() < least && !is_all {
                let most = if matches!(self.stage, Stage::Walk) { HEADS } else { usize::MAX };
                return Ok(Some((self.at, most.max(least))));
            }
            let is_done = match self.stage {
                Stage::Lists => self.lists(own, length, tracks)?,
                Stage::Index { end, base } => self.index(own, (end.min(length), base))?,
                Stage::Part { stream, part, open } => {
                    self.part(own, (stream, part), open, length)?
                }
                Stage::Walk => self.walk(own, length, tracks)?,
                Stage::First { stream, size } => {
                    let track = self.streams.get(stream).and_then(|own| tracks.get_mut(own.track?));
                    if let Some(track) = track
                        && let Some((name, own)) =
                            settings(track.codec, own.get(..size).unwrap_or(own))
                    {
                        put(track, name, own)?;
                    }
                    !self.first(stream.saturating_add(1), tracks)
                }
                Stage::Over => true,
            };
            let is_last = matches!(self.stage, Stage::First { .. });
            if is_done && !is_last && self.first(0, tracks) {
                continue;
            }
            if is_done {
                return if tracks.is_empty() {
                    Err(Error::Invalid("a film without tracks"))
                } else {
                    Ok(None)
                };
            }
        }
    }

    /// Goes to the first sample of the next stream, from this one on, whose codec is set up by its samples: whether there is one. Who begins later
    /// in the film has to know of it too.
    fn first(&mut self, stream: usize, tracks: &[Track]) -> bool {
        let next = self.streams.iter().zip(0..usize::MAX).skip(stream).find_map(|(own, stream)| {
            let codec = tracks.get(own.track?)?.codec;
            let first = own.line.get(0).filter(|_| matches!(&codec, b"avc3" | b"hev1"))?;
            let size = usize::try_from(first.size).unwrap_or(FIRST).min(FIRST);
            Some((first.at, Stage::First { stream, size }))
        });
        if let Some((at, stage)) = next {
            (self.at, self.stage) = (at, stage);
        }
        next.is_some()
    }

    /// Goes through the samples themselves, as nothing tells where they are.
    fn walked(&mut self) {
        for own in &mut self.streams {
            own.line.clear();
            own.all = 0;
            own.palettes.clear();
        }
        self.at = self.samples.map_or(0, |own| own.0);
        self.stage = Stage::Walk;
    }

    /// Reads one list or chunk that is not a sample: whether the film ends.
    fn lists(&mut self, own: &[u8], length: u64, tracks: &mut Vec<Track>) -> Result<bool, Error> {
        let Some((name, size)) = head(own) else {
            if self.samples.is_none() {
                return Err(Error::Truncated);
            }
            self.walked();
            return Ok(false);
        };
        let next = after(self.at, size);
        let inside = own.get(8..).unwrap_or_default();
        let body = usize::try_from(size).ok().and_then(|own| inside.get(..own));
        match (&name, inside.first_chunk::<4>()) {
            (b"RIFF", _) if self.samples.is_none() => self.at = self.at.saturating_add(12),
            (b"LIST", Some(b"hdrl" | b"strl" | b"odml")) => self.at = self.at.saturating_add(12),
            (b"LIST", Some(b"INFO")) => {
                list(&mut self.notes, body.unwrap_or(inside))?;
                self.at = next;
            }
            (b"LIST", Some(b"movi")) if self.samples.is_none() => {
                self.samples = Some((self.at.saturating_add(12), next.min(length)));
                if self.streams.iter().any(|own| !own.parts.is_empty()) {
                    self.turn(0, 0);
                } else if size > 4 && next < length {
                    self.at = next;
                } else {
                    self.walked();
                }
            }
            (b"idx1", _) if self.samples.is_some() => {
                let end = self.at.saturating_add(8).saturating_add(size.into());
                self.at = self.at.saturating_add(8);
                self.stage = Stage::Index { end, base: None };
            }
            // (Another part of a film that is larger than a gigabyte, whose index is nowhere.)
            (b"RIFF", _) => self.walked(),
            _ => {
                // (A list's head that is larger than what is read says nothing here.)
                self.chunk(name, body.unwrap_or(inside), tracks)?;
                self.at = next;
            }
        }
        Ok(false)
    }

    /// One of the chunks that say what the streams are.
    fn chunk(&mut self, name: [u8; 4], own: &[u8], tracks: &mut Vec<Track>) -> Result<(), Error> {
        if name == *b"strh" {
            if self.streams.len() >= STREAMS {
                self.skipped = self.skipped.saturating_add(1);
                return Ok(());
            }
            let read = |at| low_four(own, at).unwrap_or(0);
            let (scale, rate) = (read(20), read(24));
            let kind = own.first_chunk().copied().unwrap_or_default();
            // (A unit for a unit, so it begins as many of them late as it says. What sound is counted by comes later.)
            let (second, start) = ((rate, scale), read(28).into());
            let count = Count { rate: rate.into(), scale, size: read(44), second, start };
            self.streams.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.streams.push(Stream { kind, count, ..Stream::default() });
            return Ok(());
        }
        let number = self.streams.len().saturating_sub(1);
        let Some(stream) = self.streams.last_mut() else { return Ok(()) };
        match &name {
            b"strf" if stream.track.is_none() => {
                let mut bytes = None;
                let track = match &stream.kind {
                    b"vids" => picture(own, stream.count.second)?,
                    b"iavs" => taped(&stream.count),
                    b"auds" => wave(own)?.map(|(track, rows)| {
                        bytes = block(own, &rows);
                        track
                    }),
                    _ => None,
                };
                let Some(mut track) =
                    track.filter(|_| stream.count.rate > 0 && stream.count.scale > 0)
                else {
                    self.skipped = self.skipped.saturating_add(1);
                    return Ok(());
                };
                stream.count.second = track.second;
                stream.count.start = stream.count.time(stream.count.start);
                if stream.kind != *b"auds" {
                    stream.count.size = 0;
                }
                if let Some(own) = bytes.filter(|_| track.second.1 == 1) {
                    stream.count.refine(own, track.second.0);
                }
                track.id = u32::try_from(number).unwrap_or(0);
                stream.track = Some(tracks.len());
                tracks.try_reserve(2).map_err(|_unavailable| Error::OutOfMemory)?;
                tracks.push(track);
                if stream.kind == *b"iavs" {
                    stream.sound = Some(tracks.len());
                    let mut sound = Track::new(Kind::Sound, *b"dvc ", (0, 0), stream.count.second);
                    sound.id = u32::try_from(number).unwrap_or(0);
                    tracks.push(sound);
                }
            }
            b"strn" => {
                if let Some(track) = stream.track {
                    let end = own.iter().position(|own| *own == 0).unwrap_or(own.len());
                    let own = own.get(..end).unwrap_or(own);
                    self.notes.text(
                        &Head::new(About::Track(track), "strn"),
                        own,
                        Letters::Latin,
                    )?;
                }
            }
            b"indx" => {
                // (4 numbers for each entry, and that they are of parts.)
                let is_parts = own.first_chunk::<4>() == Some(&[4, 0, 0, 0]);
                let count = usize::try_from(low_four(own, 4).unwrap_or(0)).unwrap_or(0);
                let all = own.get(24..).unwrap_or_default().as_chunks::<16>().0;
                for own in all.iter().take(count.min(PARTS)).filter(|_| is_parts) {
                    let (Some(at), Some(size)) = (low_eight(own, 0), low_four(own, 8)) else {
                        break;
                    };
                    stream.parts.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                    stream.parts.push((at, size));
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// Adds a sample of a stream: where its bytes lie, and whether decoding can begin with it.
    fn add(&mut self, which: usize, at: u64, size: u32, begins: bool) -> Result<(), Error> {
        let Some(own) = self.streams.get_mut(which).filter(|own| own.track.is_some()) else {
            return Ok(());
        };
        let Count { size: unit, start, .. } = own.count;
        // How many units there were before.
        let units = own.all.checked_div(unit.into()).unwrap_or(own.all);
        let shown = start.saturating_add(own.count.time(units));
        let shown = i64::try_from(shown).unwrap_or(i64::MAX);
        let is_first = own.line.count() == 0;
        own.all = own.all.saturating_add(if unit > 0 { size.into() } else { 1 });
        // (An empty one says that the last picture stays.)
        if size == 0 {
            return Ok(());
        }
        let begins = begins || is_first || own.kind == *b"auds";
        own.line.push(One { at, size, shown, long: 0, begins }, &mut self.room)
    }

    fn repaint(&mut self, which: usize, at: u64, size: u32) -> Result<(), Error> {
        let Some(own) = self.streams.get_mut(which) else { return Ok(()) };
        self.room = self.room.checked_sub(size_of::<Repaint>()).ok_or(Error::TooLarge)?;
        own.palettes.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        own.palettes.push(Repaint { before: own.line.count(), at, size });
        Ok(())
    }

    /// Reads entries of the old index: whether that is all.
    fn index(&mut self, own: &[u8], (end, base): (u64, Option<u64>)) -> Result<bool, Error> {
        let (first, _) = self.samples.unwrap_or_default();
        let left = usize::try_from(end.saturating_sub(self.at)).unwrap_or(usize::MAX);
        let all = own.get(..left).unwrap_or(own).as_chunks::<16>().0;
        let mut base = base;
        for own in all {
            let read = |at| low_four(own, at).unwrap_or(0);
            let (flags, at, size) = (read(4), read(8), read(12));
            self.at = self.at.saturating_add(16);
            let name = own.first_chunk().copied().unwrap_or_default();
            // (By the name of the list of samples, as is meant, or by the file's beginning, as many are.)
            let from = *base.get_or_insert_with(|| {
                if u64::from(at) >= first { 0 } else { first.saturating_sub(4) }
            });
            let at = from.saturating_add(at.into()).saturating_add(8);
            if let Some(which) = number(name) {
                self.add(which, at, size, flags & KEY > 0)?;
            } else if let Some(which) = repaints(name) {
                self.repaint(which, at, size)?;
            }
        }
        self.stage = Stage::Index { end, base };
        if left >= 16 && !all.is_empty() {
            return Ok(false);
        }
        if self.streams.iter().all(|own| own.line.count() == 0) {
            self.walked();
            return Ok(false);
        }
        Ok(true)
    }

    /// Goes on in the new index, one part of each stream after the other, so that all of them are known from the film's beginning on.
    /// Whether that is all.
    fn part(
        &mut self,
        own: &[u8],
        (stream, part): (usize, usize),
        open: Option<Open>,
        length: u64,
    ) -> Result<bool, Error> {
        let Some(Open { end, base }) = open else {
            // (Two numbers for each sample, and that they are of samples.)
            let is_one = low_two(own, 8) == Some(2) && own.get(10..12) == Some(&[0, 1]);
            let read = (low_four(own, 12), low_eight(own, 20));
            let (Some(count), Some(base)) = read else {
                self.walked();
                return Ok(false);
            };
            if !is_one {
                self.walked();
                return Ok(false);
            }
            self.at = self.at.saturating_add(32);
            let end = self.at.saturating_add(u64::from(count).saturating_mul(8)).min(length);
            self.stage = Stage::Part { stream, part, open: Some(Open { end, base }) };
            return Ok(false);
        };
        let left = usize::try_from(end.saturating_sub(self.at)).unwrap_or(usize::MAX);
        let all = own.get(..left).unwrap_or(own).as_chunks::<8>().0;
        for own in all {
            let read = |at| low_four(own, at).unwrap_or(0);
            let (at, size) = (read(0), read(4));
            self.at = self.at.saturating_add(8);
            self.add(stream, base.saturating_add(at.into()), size & !NO_KEY, size & NO_KEY == 0)?;
        }
        if left >= 8 && !all.is_empty() {
            return Ok(false);
        }
        self.turn(stream.saturating_add(1), part);
        let is_done = matches!(self.stage, Stage::Over);
        if is_done && self.streams.iter().all(|own| own.line.count() == 0) {
            self.walked();
            return Ok(false);
        }
        Ok(is_done)
    }

    /// Goes to a part of a stream's index, or to the next one there is.
    fn turn(&mut self, stream: usize, part: usize) {
        for (part, first) in [(part, stream), (part.saturating_add(1), 0)] {
            let mut all = self.streams.iter().zip(0..usize::MAX).skip(first);
            let next = all.find_map(|(own, which)| Some((own.parts.get(part)?.0, which)));
            if let Some((at, stream)) = next {
                self.at = at;
                self.stage = Stage::Part { stream, part, open: None };
                return;
            }
        }
        self.stage = Stage::Over;
    }

    /// Looks at the next sample, where no index tells of it: whether the film ends.
    fn walk(&mut self, own: &[u8], length: u64, tracks: &[Track]) -> Result<bool, Error> {
        let Some((name, size)) = head(own) else { return Ok(true) };
        if matches!(&name, b"LIST" | b"RIFF") {
            self.at = self.at.saturating_add(12);
            return Ok(false);
        }
        let which = number(name).filter(|own| *own < self.streams.len());
        let is_name = |own: &u8| own.is_ascii_graphic() || *own == b' ';
        let next = after(self.at, size);
        if which.is_none() && !name.iter().all(is_name) {
            // Something is damaged: up to where a sample begins that fits.
            let all = own.windows(8).zip(0..usize::MAX).skip(1);
            let mut all = all.filter_map(|(own, at)| Some((head(own)?, at)));
            let found = all.find(|((name, size), at)| {
                let is_one = number(*name).is_some_and(|own| own < self.streams.len());
                is_one && after(self.at.saturating_add(wide(*at)), *size) <= length
            });
            let by = found.map_or(own.len().saturating_sub(7).max(1), |own| own.1);
            self.at = self.at.saturating_add(wide(by));
            return Ok(false);
        }
        let at = self.at.saturating_add(8);
        if at.saturating_add(size.into()) > length {
            return Err(Error::Truncated);
        }
        if let Some(which) = which {
            let track = self.streams.get(which).and_then(|own| tracks.get(own.track?));
            let begins =
                track.is_some_and(|track| is_whole(track.codec, own.get(8..).unwrap_or_default()));
            self.add(which, at, size, begins)?;
        } else if let Some(which) = repaints(name) {
            self.repaint(which, at, size)?;
        }
        self.at = next;
        Ok(false)
    }

    fn of(&self, track: usize) -> Option<&Stream> {
        self.streams.iter().find(|own| Some(track) == own.track || Some(track) == own.sound)
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.of(track).map_or(0, |own| own.line.count())
    }

    pub(crate) fn sample(&self, track: usize, number: usize, is_whole: bool) -> Option<Sample> {
        let line = &self.of(track)?.line;
        let own = line.get(number)?;
        let until = line.until(own, is_whole);
        Some(Sample {
            at: own.at,
            size: own.size,
            form: 0,
            shown: own.shown,
            until,
            begins: Some(own.begins),
        })
    }

    pub(crate) fn repaints(&self, track: usize) -> &[Repaint] {
        self.of(track).map_or(&[], |own| &own.palettes)
    }

    pub(crate) fn at(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        self.of(track).map_or(Shown::Nothing, |own| own.line.at(time, is_whole))
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        self.of(track)?.line.begin(number)
    }
}
