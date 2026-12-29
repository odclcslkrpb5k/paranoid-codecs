//! Flash's own files, `.flv`: tags one after the other, each with a time, of pictures, sound, or what is said of the film (Adobe Flash Video File Format
//! 10.1, annex E; and what "Enhanced RTMP" adds, by which codecs have four letters). No table says where they are, but the film may say where one can begin.

use crate::amf::{self, Said};
use crate::avi::PIECE;
use crate::entry::put;
use crate::frames::aac;
use crate::line::{DEEP, Line, One};
use crate::note::Notes;
use crate::{Error, Kind, Sample, Shown, Sound, Track, wide};

/// So much is asked for from each tag on: some small ones lie in that, and little is read of large ones.
const TASTE: usize = 1 << 12;
/// A tag begins with its kind, its length in 3 bytes, its time in 4, of which the last is the highest, and 3 that are 0.
const HEAD: usize = 11;
/// After it, its length again with that of the head.
const AFTER: usize = 4;
/// The most of a tag's own bytes that can come before those of the codec: a byte or two, four letters, and a time; and some things that few have.
const INNER: usize = 64;
/// The most bytes of what is said of a film: places to begin at take 18 bytes each, and there is one a second, or ten, for some hours.
const SAID: u32 = 1 << 22;
/// Times that go back by more than so many milliseconds begin another count: files are put together out of several.
const BACK: i64 = 1000;
/// A film whose first sample has a later time than this, in milliseconds, was cut out of what was sent: its times are counted from there.
const LATE: i64 = 1000;
/// A part of the file so small is read, and not cut into smaller ones: half a megabyte.
const SMALL: u64 = 1 << 19;
/// So many places that look like a tag, and end outside of what is known, are gone after, before it is said that there is none.
const CHECKS: u32 = 16;

/// What a tag begins with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Tag {
    kind: u8,
    size: u32,
    time: u32,
}

impl Tag {
    /// Sound, by its number (E.4.1).
    const SOUND: u8 = 8;
    /// Pictures.
    const PICTURE: u8 = 9;
    /// What is said of the film.
    const SAID: u8 = 18;

    /// `None` if it is none of these.
    fn new(own: &[u8; HEAD]) -> Option<Self> {
        let kind = *own.first()?;
        let number = |at: usize| own.get(at..)?.first_chunk().map(|own| u32::from_be_bytes(*own));
        // (Bit 5 says that it is locked: its kind is then none of these. Of the time the highest byte comes last.)
        matches!(kind, Self::SOUND | Self::PICTURE | Self::SAID).then_some(())?;
        let size = number(0)? & 0xFF_FFFF;
        Some(Self { kind, size, time: number(4)?.rotate_right(8) })
    }

    /// The length of it all.
    fn all(self) -> u64 {
        u64::from(self.size).saturating_add(wide(HEAD)).saturating_add(wide(AFTER))
    }
}

/// What lies in a tag: which codec, and what its bytes are after the first few.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Inner {
    codec: Codec,
    /// Which of several tracks of one kind.
    track: u8,
    /// So many bytes are not the codec's.
    skip: u32,
    is_setup: bool,
    /// It is shown so much later than its tag says.
    later: i32,
    begins: bool,
}

/// A codec: what it is called, what the thing is called that sets it up, and how many pictures may be stored before one that is shown before
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Codec {
    name: [u8; 4],
    setup: [u8; 4],
    depth: usize,
    sound: Option<Sound>,
}

impl Codec {
    const fn new(name: [u8; 4], setup: [u8; 4], depth: usize) -> Self {
        Self { name, setup, depth, sound: None }
    }

    /// Whether packets say how much later they are shown.
    fn has_time(&self) -> bool {
        matches!(&self.name, b"avc1" | b"hvc1")
    }

    /// By four letters.
    fn named(name: [u8; 4]) -> Option<Self> {
        Some(match &name {
            b"avc1" => Self::new(name, *b"avcC", DEEP),
            b"hvc1" => Self::new(name, *b"hvcC", DEEP),
            b"av01" => Self::new(name, *b"av1C", 0),
            b"vp09" | b"vp08" => Self::new(name, *b"vpcC", 0),
            b"mp4a" => Self::new(name, *b"esds", 0),
            b"Opus" => Self::new(name, *b"dOps", 0),
            b"fLaC" => Self::new(name, *b"dfLa", 0),
            b"ac-3" | b"ec-3" => Self::new(name, *b"priv", 0),
            b".mp3" => Self::new(*b"mpga", *b"priv", 0),
            _ => return None,
        })
    }
}

/// Which kind of packet it is where codecs have four letters, and where what follows begins. (What only few programs know is passed over.)
fn packet(first: u8, own: &[u8]) -> Option<(u8, usize)> {
    let mut kind = first & 15;
    let mut at = 1usize;
    // Something more for the packet after it, whose length comes first.
    while kind == 7 {
        let mut size = usize::from(*own.get(at)?);
        at = at.saturating_add(1);
        if size == 255 {
            size = usize::from(u16::from_be_bytes(*own.get(at..)?.first_chunk()?));
            at = at.saturating_add(2);
        }
        at = at.saturating_add(size).saturating_add(1);
        kind = own.get(at)? & 15;
        at = at.saturating_add(1);
    }
    Some((kind, at))
}

/// Which kind of packet it is, of which codec, where its bytes begin, and of which track. `several` is the kind that has the number of a track.
fn enhanced(first: u8, own: &[u8], several: u8) -> Option<(u8, Codec, usize, u8)> {
    let (mut kind, mut at) = packet(first, own)?;
    let has_number = kind == several;
    if has_number {
        let how = *own.get(at)?;
        // (Those of many tracks at once are another matter: see [`Several`].)
        (how < 16).then_some(())?;
        (kind, at) = (how, at.saturating_add(1));
    }
    let codec = Codec::named(*own.get(at..)?.first_chunk()?)?;
    at = at.saturating_add(4);
    if has_number {
        return Some((kind, codec, at.saturating_add(1), *own.get(at)?));
    }
    Some((kind, codec, at, 0))
}

/// Packets of many tracks in one tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Several {
    /// Which kind all of them are.
    kind: u8,
    /// The codec of all; `None` if each says its own.
    codec: Option<Codec>,
    is_picture: bool,
    begins: bool,
    time: u32,
    /// Where the last ends.
    end: u64,
}

impl Several {
    /// What comes before a packet at the most: a codec, the number of its track, its length, and a later time.
    const HEAD: usize = 4 + 1 + 3 + 3;

    /// What a tag begins with that has them, and how long that is.
    fn new(tag: Tag, own: &[u8], end: u64) -> Option<(Self, usize)> {
        let first = *own.first()?;
        let is_picture = tag.kind == Tag::PICTURE;
        let is_enhanced = if is_picture { first & 0x80 != 0 } else { first >> 4 == 9 };
        is_enhanced.then_some(())?;
        let (kind, at) = packet(first, own)?;
        let how = *own.get(at)?;
        let is_several = kind == if is_picture { 6 } else { 5 };
        (is_several && matches!(how >> 4, 1 | 2)).then_some(())?;
        let at = at.saturating_add(1);
        let (codec, at) = if how >> 4 == 1 {
            (Some(Codec::named(*own.get(at..)?.first_chunk()?)?), at.saturating_add(4))
        } else {
            (None, at)
        };
        let begins = !is_picture || first.wrapping_shr(4) & 7 == 1;
        Some((Self { kind: how & 15, codec, is_picture, begins, time: tag.time, end }, at))
    }

    /// Of the next packet: what it is, if that is known; how long its head is, and itself without that.
    fn next(self, own: &[u8]) -> Option<(Option<Inner>, usize, u32)> {
        let mut at = 0usize;
        let mut codec = self.codec;
        if codec.is_none() {
            codec = Codec::named(*own.first_chunk()?);
            at = 4;
        }
        let [track, a, b, c] = *own.get(at..)?.first_chunk()?;
        let size = u32::from_be_bytes([0, a, b, c]);
        at = at.saturating_add(4);
        let found = codec.and_then(|codec| {
            let has_time = self.is_picture && self.kind == 1 && codec.has_time();
            let later = if has_time { later(own, at)? } else { 0 };
            let is_setup = self.kind == 0;
            let is_one = matches!(self.kind, 0 | 1) || self.is_picture && self.kind == 3;
            let skip = if has_time { 3 } else { 0 };
            is_one.then_some(Inner { codec, track, skip, is_setup, later, begins: self.begins })
        });
        Some((found, at, size))
    }
}

/// A time of three bytes, which can be below 0.
fn later(own: &[u8], at: usize) -> Option<i32> {
    let [a, b, c] = *own.get(at..)?.first_chunk()?;
    Some(i32::from_be_bytes([a, b, c, 0]).wrapping_shr(8))
}

/// What a tag of pictures has. `None` if that is nothing to decode, or not known.
fn picture(own: &[u8]) -> Option<Inner> {
    let first = *own.first()?;
    let kind = first.wrapping_shr(4) & 7;
    let begins = matches!(kind, 1 | 4);
    // (Something that a server says, and no picture.)
    if kind == 5 {
        return None;
    }
    if first & 0x80 != 0 {
        let (kind, codec, at, track) = enhanced(first, own, 6)?;
        let has_time = kind == 1 && codec.has_time();
        let (later, more) = if has_time { (later(own, at)?, 3) } else { (0, 0) };
        let skip = u32::try_from(at.saturating_add(more)).ok()?;
        let is_setup = kind == 0;
        return matches!(kind, 0 | 1 | 3).then_some(Inner {
            codec,
            track,
            skip,
            is_setup,
            later,
            begins,
        });
    }
    let plain = |name: &[u8; 4]| Inner {
        codec: Codec::new(*name, *b"priv", 0),
        track: 0,
        skip: 1,
        is_setup: false,
        later: 0,
        begins,
    };
    Some(match first & 15 {
        2 => plain(b"FLV1"),
        3 => plain(b"FSV1"),
        4 => plain(b"VP6F"),
        5 => plain(b"VP6A"),
        6 => plain(b"FSV2"),
        // (The second is what some programs wrote before there were four letters.)
        own_codec @ (7 | 12) => {
            let codec = Codec::named(if own_codec == 7 { *b"avc1" } else { *b"hvc1" })?;
            let kind = *own.get(1)?;
            let later = if kind == 1 { later(own, 2)? } else { 0 };
            return (kind < 2).then_some(Inner {
                codec,
                track: 0,
                skip: 5,
                is_setup: kind == 0,
                later,
                begins,
            });
        }
        _ => return None,
    })
}

/// What a tag of sound has.
fn sound(own: &[u8]) -> Option<Inner> {
    /// Samples a second.
    const RATES: [u32; 4] = [5_512, 11_025, 22_050, 44_100];
    let first = *own.first()?;
    let form = first.wrapping_shr(4);
    let inner =
        |codec, skip, is_setup| Inner { codec, track: 0, skip, is_setup, later: 0, begins: true };
    if form == 9 {
        let (kind, codec, at, track) = enhanced(first, own, 5)?;
        let inner = inner(codec, u32::try_from(at).ok()?, kind == 0);
        return (kind < 2).then_some(Inner { track, ..inner });
    }
    if form == 10 {
        let kind = *own.get(1)?;
        return (kind < 2).then_some(inner(Codec::named(*b"mp4a")?, 2, kind == 0));
    }
    let rate = RATES.get(usize::from(first.wrapping_shr(2) & 3)).copied().unwrap_or(0);
    let bits = if first & 2 == 0 { 8 } else { 16 };
    let channels = u32::from(first & 1).wrapping_add(1);
    let (name, rate, channels, bits) = match form {
        // (Of numbers as they are the first kind has the order of the machine that wrote it, which was this one.)
        0 | 3 => (if bits == 8 { *b"raw " } else { *b"ipcm" }, rate, channels, bits),
        1 => (*b"SWFA", rate, channels, 0),
        2 => (*b"mpga", rate, channels, 0),
        4 => (*b"NELL", 16_000, 1, 0),
        5 => (*b"NELL", 8_000, 1, 0),
        6 => (*b"NELL", rate, channels, 0),
        7 => (*b"alaw", 8_000, channels, 0),
        8 => (*b"ulaw", 8_000, channels, 0),
        11 => (*b"spex", 16_000, 1, 0),
        14 => (*b"mpga", 8_000, channels, 0),
        _ => return None,
    };
    let sound = Some(Sound { channels, rate, bits });
    Some(inner(Codec { sound, ..Codec::new(name, *b"priv", 0) }, 1, false))
}

/// What is being read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Stage {
    #[default]
    Head,
    Tag,
    /// What sets up the codec of a track.
    Setup(Inner, bool, u32),
    /// The next packet of [`Flv::several`].
    Several,
    /// What is said of the film: so many bytes of it are still to come.
    Said(u32),
    /// The next tag is looked for: from here on it is not known where one begins.
    Lost,
    /// Something at this place looks like one, and ends where it is looked at now.
    Check(u64),
    Done,
}

/// The samples of a track.
#[derive(Debug)]
struct Stream {
    is_picture: bool,
    number: u8,
    /// What sets its codec up is known.
    is_set: bool,
    codec: [u8; 4],
    depth: usize,
    line: Line,
    /// The last time that a tag of it had, as it was taken.
    last: Option<i64>,
    /// How long after the one before that.
    step: i64,
    /// When one is shown that nobody can decode who begins within the film.
    passed: Option<i64>,
}

/// The way to a time of a track: between these places it begins, and one was tried.
#[derive(Debug, Clone, Copy)]
struct Way {
    track: usize,
    time: i64,
    low: u64,
    high: u64,
    tried: u64,
    /// The index is made, from this place on.
    is_reading: bool,
    from: u64,
    /// How far to go back if that was too late; or to where, if the film says that decoding can begin there.
    back: u64,
    before: Option<u64>,
}

/// The film.
#[derive(Debug, Default)]
pub(crate) struct Flv {
    stage: Stage,
    at: u64,
    /// The first tag.
    first: u64,
    streams: Vec<Stream>,
    /// What is said of the film, while it is read, and then what is known of that.
    held: Vec<u8>,
    said: Said,
    pub(crate) notes: Notes,
    pub(crate) skipped: usize,
    /// What was skipped: pictures, and sound.
    is_skipped: [bool; 2],
    room: usize,
    /// When the first sample is shown, as the file says it, if that is late; what is added to times since they began again; and the last one as the file
    /// says it, or about that.
    base: Option<i64>,
    more: i64,
    raw: Option<i64>,
    way: Option<Way>,
    several: Option<Several>,
    /// Another film begins here.
    is_other: bool,
    is_near: bool,
    checks: u32,
}

/// Whether it is one.
pub(crate) fn is_one(own: &[u8]) -> bool {
    matches!(own, [b'F', b'L', b'V', 1..=4, _, 0, 0, _, 9..=u8::MAX, ..])
}

/// Where something looks like a tag that ends within the `left` bytes of the file, and, if it ends in here, does so as it should.
fn find(own: &[u8], left: u64) -> Option<(usize, bool)> {
    (0..own.len()).find_map(|at| {
        let rest = own.get(at..)?;
        if is_one(rest) {
            return Some((at, true));
        }
        let head = rest.first_chunk::<HEAD>()?;
        let tag = Tag::new(head).filter(|own| head.ends_with(&[0, 0, 0]) && own.size > 0)?;
        (wide(at).saturating_add(tag.all()) <= left).then_some(())?;
        let size = usize::try_from(tag.size).ok()?.saturating_add(HEAD);
        let Some(after) = rest.get(size..).and_then(<[u8]>::first_chunk::<AFTER>) else {
            return Some((at, false));
        };
        (usize::try_from(u32::from_be_bytes(*after)) == Ok(size)).then_some((at, true))
    })
}

impl Flv {
    pub(crate) fn new(room: usize) -> Self {
        Self { room, ..Self::default() }
    }

    /// Reads on: where from, and how much is wanted; or `None` at the end.
    pub(crate) fn read(
        &mut self,
        (from, bytes): (u64, &[u8]),
        length: u64,
        tracks: &mut Vec<Track>,
    ) -> Result<Option<(u64, usize)>, Error> {
        loop {
            let left = length.saturating_sub(self.at);
            if left == 0 && self.stage != Stage::Done {
                self.stage = Stage::Done;
                if let Some(way) = self.way.filter(|own| !own.is_reading) {
                    // (Nothing has a time from there on.)
                    self.halve(Way { high: way.tried, ..way });
                    continue;
                }
                // (Too late, if nothing was found: from an earlier place on.)
                if self.is_late(true) && self.back() {
                    continue;
                }
            }
            let least = match self.stage {
                Stage::Head => HEAD,
                Stage::Tag => HEAD.saturating_add(INNER),
                Stage::Setup(_, _, size) | Stage::Said(size) => {
                    usize::try_from(size).unwrap_or(PIECE).min(PIECE)
                }
                Stage::Several => Several::HEAD,
                Stage::Lost => PIECE,
                Stage::Check(_) => AFTER,
                Stage::Done => return Ok(None),
            };
            let least = usize::try_from(left).unwrap_or(usize::MAX).min(least);
            let skip = self.at.checked_sub(from).and_then(|own| usize::try_from(own).ok());
            let own = skip.and_then(|own| bytes.get(own..)).filter(|own| own.len() >= least);
            // (Never more than that, whatever was given: or what is found would depend on it.)
            let Some(own) = own.and_then(|own| own.get(..least)) else {
                return Ok(Some((self.at, least.max(TASTE))));
            };
            match self.stage {
                Stage::Head => {
                    let first = own.get(5..).and_then(<[u8]>::first_chunk);
                    let first = first.map_or(0, |own| u32::from_be_bytes(*own));
                    self.first = u64::from(first).saturating_add(wide(AFTER));
                    (self.at, self.stage) = (self.first, Stage::Tag);
                }
                Stage::Tag => self.tag(own, left, tracks)?,
                Stage::Setup(inner, is_picture, _) => {
                    self.stream(&inner, is_picture, own, tracks)?;
                    self.at = self.at.saturating_add(wide(own.len()));
                    if self.several.is_some() {
                        self.stage = Stage::Several;
                    } else {
                        self.at = self.at.saturating_add(wide(AFTER));
                        self.stage = Stage::Tag;
                    }
                }
                Stage::Several => self.next(own, tracks)?,
                Stage::Said(size) => self.say(own, size, tracks)?,
                Stage::Lost => self.look(own, left),
                Stage::Check(tag) => {
                    let size = self.at.saturating_sub(tag);
                    let is_so = own.first_chunk().map(|own| u32::from_be_bytes(*own).into());
                    if is_so == Some(size) {
                        self.found(tag);
                    } else {
                        (self.at, self.stage) = (tag.saturating_add(1), Stage::Lost);
                    }
                }
                Stage::Done => return Ok(None),
            }
        }
    }

    /// Reads a tag, whose first bytes these are.
    fn tag(&mut self, own: &[u8], left: u64, tracks: &mut Vec<Track>) -> Result<(), Error> {
        let Some((head, inner)) = own.split_first_chunk::<HEAD>() else {
            // (Some files end with less than one.)
            self.at = self.at.saturating_add(left);
            return Ok(());
        };
        let Some(tag) = Tag::new(head) else {
            if is_one(own) {
                // (Films that were put together as they are.)
                // (Who looks for a time has none yet that these would follow.)
                self.is_other = !self.is_near;
                let first = own.get(5..).and_then(<[u8]>::first_chunk);
                let first = first.map_or(0, |own| u32::from_be_bytes(*own));
                let skip = u64::from(first).saturating_add(wide(AFTER));
                self.at = self.at.saturating_add(skip);
                return Ok(());
            }
            // (One that is locked, or of a kind that nobody knows, is passed over as well.)
            let is_other = head.ends_with(&[0, 0, 0]) && head[0] & 0xC0 == 0 && head[0] != 0;
            let size = u32::from_be_bytes([0, head[1], head[2], head[3]]);
            if is_other && u64::from(size) < left {
                let all = u64::from(size).saturating_add(wide(HEAD)).saturating_add(wide(AFTER));
                self.at = self.at.saturating_add(all);
                return Ok(());
            }
            // (Where films were put together, the last length of one may be missing.)
            self.at = self.at.saturating_sub(wide(AFTER)).max(self.first);
            self.stage = Stage::Lost;
            return Ok(());
        };
        if tag.all().saturating_sub(wide(AFTER)) > left {
            // (Of the last one something is missing.)
            self.at = self.at.saturating_add(left);
            return Ok(());
        }
        let here = self.at;
        self.at = here.saturating_add(tag.all());
        let size = usize::try_from(tag.size).unwrap_or(usize::MAX);
        let inner = inner.get(..size).unwrap_or(inner);
        if tag.kind == Tag::SAID {
            if self.said.is_known || tag.size > SAID || self.is_near {
                return Ok(());
            }
            self.held.clear();
            self.at = here.saturating_add(wide(HEAD));
            self.stage = Stage::Said(tag.size);
            return Ok(());
        }
        let is_picture = tag.kind == Tag::PICTURE;
        let own_at = here.saturating_add(wide(HEAD));
        let end = own_at.saturating_add(tag.size.into());
        if let Some((several, skip)) = Several::new(tag, inner, end) {
            (self.several, self.stage) = (Some(several), Stage::Several);
            self.at = own_at.saturating_add(wide(skip));
            return Ok(());
        }
        let found = if is_picture { picture(inner) } else { sound(inner) };
        let is_empty = inner.len() < 6;
        if found.is_none() && is_empty {
            return Ok(());
        }
        self.one((found, is_picture), (own_at, tag.size), tag.time, tracks)
    }

    /// Reads the next packet of a tag that has several.
    fn next(&mut self, own: &[u8], tracks: &mut Vec<Track>) -> Result<(), Error> {
        let several = self.several.filter(|several| self.at < several.end);
        let next = several.and_then(|several| Some((several, several.next(own)?)));
        // (One that would go past the end of its tag is none.)
        let next = next.filter(|(several, (_, skip, size))| {
            let end = self.at.saturating_add(wide(*skip)).saturating_add((*size).into());
            end <= several.end
        });
        let Some((several, (found, skip, size))) = next else {
            let end = self.several.take().map_or(self.at, |own| own.end);
            (self.at, self.stage) = (end.saturating_add(wide(AFTER)), Stage::Tag);
            return Ok(());
        };
        let at = self.at.saturating_add(wide(skip));
        self.at = at.saturating_add(size.into());
        self.one((found, several.is_picture), (at, size), several.time, tracks)
    }

    /// One packet of a codec, that lies there with what comes before its own bytes.
    fn one(
        &mut self,
        (found, is_picture): (Option<Inner>, bool),
        (at, size): (u64, u32),
        written: u32,
        tracks: &mut Vec<Track>,
    ) -> Result<(), Error> {
        let number = found.map_or(0, |own| own.track);
        let fits = |own: &Stream| own.is_picture == is_picture && own.number == number;
        let known = self.streams.iter().position(fits);
        let Some(found) = found else {
            // (Nothing, or a codec that is not known: that is told of once.)
            let which = usize::from(is_picture);
            if known.is_none()
                && let Some(is_skipped) = self.is_skipped.get_mut(which)
                && !std::mem::replace(is_skipped, true)
            {
                self.skipped = self.skipped.saturating_add(1);
            }
            return Ok(());
        };
        let begins = at.saturating_add(found.skip.into());
        let Some(size) = size.checked_sub(found.skip).filter(|own| *own > 0) else {
            return Ok(());
        };
        if found.is_setup {
            // (Of those that come later than the first none is told of: they are mostly the same.)
            let known = known.and_then(|own| self.streams.get(own));
            let is_new = known.is_none_or(|own| !own.is_set && own.codec == found.codec.name);
            if is_new && !self.is_near && size <= u32::try_from(PIECE).unwrap_or(0) {
                (self.at, self.stage) = (begins, Stage::Setup(found, is_picture, size));
            }
            return Ok(());
        }
        let which = if let Some(which) = known {
            which
        } else if self.is_near {
            return Ok(());
        } else {
            self.stream(&found, is_picture, &[], tracks)?;
            self.streams.len().saturating_sub(1)
        };
        let time = self.time(which, written);
        let shown = time.saturating_add(found.later.into());
        let Some(stream) = self.streams.get_mut(which) else { return Ok(()) };
        if stream.codec != found.codec.name {
            return Ok(());
        }
        // (Who begins within a film can do nothing with pictures before one that is whole.)
        if self.is_near && !found.begins && stream.line.count() == 0 {
            stream.passed = Some(shown);
        } else {
            let own = One { at: begins, size, shown, long: 0, begins: found.begins };
            stream.line.push(own, &mut self.room)?;
        }
        self.arrived();
        Ok(())
    }

    /// What a written time of a stream is.
    fn time(&mut self, which: usize, written: u32) -> i64 {
        // (They have 32 bits, which are 50 days, and begin again after that.)
        let raw = self.raw.map_or(i64::from(written), |about| {
            let low = u32::try_from(about & i64::from(u32::MAX)).unwrap_or(0);
            about.saturating_add(written.wrapping_sub(low).cast_signed().into())
        });
        self.raw = Some(raw);
        let base = *self.base.get_or_insert(if raw > LATE { raw } else { 0 });
        let mut time = raw.saturating_sub(base).saturating_add(self.more);
        let last = self.streams.get(which).and_then(|own| own.last);
        let is_back = last.is_some_and(|last| time < last.saturating_sub(BACK));
        if std::mem::take(&mut self.is_other) || is_back {
            // (It follows all that was there, each shown as long as the one before it.)
            let ends =
                self.streams.iter().filter_map(|own| Some(own.last?.saturating_add(own.step)));
            if let Some(end) = ends.max() {
                self.more = self.more.saturating_add(end.saturating_sub(time));
                time = end;
            }
        }
        if let Some(stream) = self.streams.get_mut(which) {
            stream.step = last.map_or(0, |last| time.saturating_sub(last).max(0));
            stream.last = Some(time);
        }
        time
    }

    /// A new track, or what sets up the codec of one that was begun without that.
    fn stream(
        &mut self,
        found: &Inner,
        is_picture: bool,
        setup: &[u8],
        tracks: &mut Vec<Track>,
    ) -> Result<(), Error> {
        let Inner { codec, track: number, .. } = *found;
        let fits = |own: &Stream| own.is_picture == is_picture && own.number == number;
        let known = self.streams.iter().position(fits);
        if let Some((own, track)) =
            known.and_then(|own| Some((self.streams.get_mut(own)?, tracks.get_mut(own)?)))
        {
            own.is_set = true;
            track.sound = track.sound.or_else(|| aac(setup).filter(|_| codec.name == *b"mp4a"));
            return put(track, codec.setup, setup);
        }
        let kind = if is_picture { Kind::Picture } else { Kind::Sound };
        let size = if is_picture { self.said.size } else { (0, 0) };
        let mut track = Track::new(kind, codec.name, size, (1000, 1));
        let tag = if is_picture { Tag::PICTURE } else { Tag::SOUND };
        track.id = u32::from(u16::from_be_bytes([number, tag]));
        track.is_default = number == 0;
        track.long = self.said.long;
        track.sound = codec.sound.or_else(|| aac(setup).filter(|_| codec.name == *b"mp4a"));
        if !setup.is_empty() {
            put(&mut track, codec.setup, setup)?;
        }
        if codec.name == *b"ipcm" {
            // (The lowest byte comes first.)
            put(&mut track, *b"pcmC", &[0, 0, 0, 0, 1, 16])?;
        }
        self.streams.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
        self.streams.push(Stream {
            is_picture,
            number,
            is_set: !setup.is_empty(),
            codec: codec.name,
            depth: codec.depth,
            line: Line::new(codec.depth),
            last: None,
            step: 0,
            passed: None,
        });
        tracks.push(track);
        Ok(())
    }

    /// More of what is said of the film.
    fn say(&mut self, own: &[u8], left: u32, tracks: &mut [Track]) -> Result<(), Error> {
        let few = u32::try_from(own.len()).unwrap_or(u32::MAX);
        self.held.try_reserve(own.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        self.held.extend_from_slice(own);
        self.at = self.at.saturating_add(few.into());
        let left = left.saturating_sub(few);
        if left > 0 {
            self.stage = Stage::Said(left);
            return Ok(());
        }
        self.at = self.at.saturating_add(wide(AFTER));
        self.stage = Stage::Tag;
        let held = std::mem::take(&mut self.held);
        amf::read(&held, &mut self.said, &mut self.notes, &mut self.room)?;
        // (Mostly it comes before all others.)
        for own in tracks.iter_mut() {
            own.long = self.said.long;
            if own.kind == Kind::Picture {
                own.size = self.said.size;
            }
        }
        Ok(())
    }

    /// Looks for the next tag.
    fn look(&mut self, own: &[u8], left: u64) {
        match find(own, left) {
            Some((at, true)) => self.found(self.at.saturating_add(wide(at))),
            Some(_) if self.checks >= CHECKS => self.nothing(),
            Some((at, false)) => {
                self.checks = self.checks.saturating_add(1);
                let tag = own.get(at..).and_then(<[u8]>::first_chunk).and_then(Tag::new);
                let all = tag.map_or(0, |own| own.all().saturating_sub(wide(AFTER)));
                let tag = self.at.saturating_add(wide(at));
                (self.stage, self.at) = (Stage::Check(tag), tag.saturating_add(all));
            }
            None => {
                let size = wide(own.len());
                if size >= left {
                    self.nothing();
                } else {
                    // (One may begin at the end of this.)
                    self.at = self.at.saturating_add(size.saturating_sub(wide(HEAD)).max(1));
                }
            }
        }
    }

    /// There is no tag from here on.
    fn nothing(&mut self) {
        self.checks = 0;
        if let Some(way) = self.way.filter(|own| !own.is_reading) {
            self.halve(Way { high: way.tried, ..way });
        } else {
            self.at = u64::MAX;
        }
    }

    /// Here is a tag.
    fn found(&mut self, at: u64) {
        self.checks = 0;
        (self.at, self.stage) = (at, Stage::Tag);
    }

    /// Tries the place in the middle, or begins where it is not later, if that is close.
    fn halve(&mut self, way: Way) {
        let span = way.high.saturating_sub(way.low);
        let half = span.wrapping_shr(1);
        let is_reading = span <= SMALL;
        let from = if is_reading { way.low } else { way.low.saturating_add(half) };
        self.at = from;
        self.several = None;
        self.stage = if from == self.first { Stage::Tag } else { Stage::Lost };
        self.raw = Some(way.time.saturating_add(self.base.unwrap_or(0)));
        self.way = Some(Way { is_reading, from, tried: from, ..way });
    }

    /// After each sample: whether what is looked for is there, or was missed.
    fn arrived(&mut self) {
        let Some(way) = self.way else { return };
        if !way.is_reading {
            // (A place was tried, and this is the first time from there on.)
            let last = self.streams.iter().filter_map(|own| own.last).max();
            let is_early = last.is_some_and(|own| own <= way.time);
            self.clear();
            self.halve(if is_early {
                Way { low: way.tried, ..way }
            } else {
                Way { high: way.tried, ..way }
            });
        } else if self.is_late(false) {
            self.back();
        } else if matches!(self.at(way.track, way.time, false), Shown::Sample(_)) {
            self.way = None;
        }
    }

    fn clear(&mut self) {
        for own in &mut self.streams {
            own.line.clear();
            (own.last, own.passed) = (None, None);
        }
    }

    /// Whether what is looked for lies before the place that was begun at, as far as is known.
    fn is_late(&self, is_whole: bool) -> bool {
        let Some(way) = self.way.filter(|own| own.is_reading && own.from > self.first) else {
            return false;
        };
        self.at(way.track, way.time, is_whole) == Shown::Nothing
            || self.streams.get(way.track).is_some_and(|own| {
                own.passed.is_some_and(|own| own > way.time) && own.line.count() == 0
            })
    }

    /// Reads from an earlier place on, if there is one.
    fn back(&mut self) -> bool {
        let Some(way) = self.way else { return false };
        self.clear();
        let before = way.before.filter(|own| *own < way.from);
        let from = before.unwrap_or(way.from.saturating_sub(way.back)).max(self.first);
        self.at = from;
        self.several = None;
        self.stage = if from == self.first { Stage::Tag } else { Stage::Lost };
        self.raw = Some(way.time.saturating_add(self.base.unwrap_or(0)));
        self.way = Some(Way { from, before: None, back: way.back.saturating_mul(2), ..way });
        true
    }

    /// The same film from another place on, to be found: that of a time of a track. Also what it wants first.
    pub(crate) fn near(
        &self,
        (track, time): (usize, i64),
        length: u64,
        room: usize,
    ) -> Option<(Self, (u64, usize))> {
        let base = self.base?;
        self.streams.get(track)?;
        let mut streams = Vec::new();
        streams.try_reserve_exact(self.streams.len()).ok()?;
        for own in &self.streams {
            streams.push(Stream {
                line: Line::new(own.depth),
                last: None,
                step: 0,
                passed: None,
                ..*own
            });
        }
        let mut own =
            Self { streams, first: self.first, base: Some(base), is_near: true, ..Self::new(room) };
        let low = self.first;
        let way = Way {
            track,
            time,
            low,
            high: length,
            tried: low,
            is_reading: false,
            from: low,
            back: SMALL,
            before: None,
        };
        // The film may say where. (Of times it says when they are decoded, or when they are shown: before that is right for both.)
        let raw = time.saturating_add(base);
        let end = self.said.keys.partition_point(|own| own.0 <= raw);
        let key = |back: usize| {
            let own = self.said.keys.get(end.checked_sub(back)?)?.1;
            (own >= self.first && own < length).then_some(own)
        };
        if let Some(last) = key(1) {
            own.halve(Way { low: last, high: last, before: key(2), ..way });
        } else {
            own.halve(way);
        }
        let least = if own.stage == Stage::Lost { PIECE } else { TASTE };
        let next = (own.at, least);
        Some((own, next))
    }

    pub(crate) fn count(&self, track: usize) -> usize {
        self.streams.get(track).map_or(0, |own| own.line.count())
    }

    pub(crate) fn sample(&self, track: usize, number: usize, is_whole: bool) -> Option<Sample> {
        let line = &self.streams.get(track)?.line;
        let own = line.get(number)?;
        let until = line.until(own, is_whole);
        let begins = Some(own.begins);
        Some(Sample { at: own.at, size: own.size, form: 0, shown: own.shown, until, begins })
    }

    pub(crate) fn begin(&self, track: usize, number: usize) -> Option<usize> {
        self.streams.get(track)?.line.begin(number)
    }

    pub(crate) fn at(&self, track: usize, time: i64, is_whole: bool) -> Shown {
        self.streams.get(track).map_or(Shown::Nothing, |own| own.line.at(time, is_whole))
    }
}
