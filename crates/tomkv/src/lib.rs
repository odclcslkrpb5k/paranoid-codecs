#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
//! Writes films in Matroska (RFC 9559, `.mkv`): pictures, sound and text of any codec, each in a track, and a list of where pictures begin, so that a player is at any of them
//! at once.
//!
//! A [`Writer`] does not write files itself: it gives bytes, which are to be written one after the other, and at the [`End`] a few that belong over others at the beginning.
//! Before that, or if it never comes, the film can be played all the same; only how long it is and the list are missing.

mod ebml;

use std::fmt;

/// Why nothing is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// Memory could not be reserved.
    AllocationFailed,
    /// No tracks, or more than 126; or one of a size or a rate of 0.
    BadTrack,
    /// A sample of a track that there is not, or that is so much earlier than one before it that it can be in no cluster with it (3 seconds).
    BadSample,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::AllocationFailed => "memory could not be reserved",
            Self::BadTrack => "a film cannot have these tracks",
            Self::BadSample => "a sample that does not belong here",
        })
    }
}

impl std::error::Error for Error {}

/// How samples of pictures are to be understood, as numbers of ITU-T H.273; 2 is "not known".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
    /// Black is 0 and white all ones, and not 16 and 235 of 255.
    pub is_full: bool,
}

/// What is in a track.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub enum Kind {
    Pictures {
        width: u32,
        height: u32,
        /// How large it is to be shown, if its pixels are not square.
        shown: Option<(u32, u32)>,
        colour: Option<Colour>,
        /// Every other line is of half a picture earlier or later: of the upper lines first, if it is true.
        fields: Option<bool>,
    },
    Sound {
        /// Samples a second.
        rate: u32,
        channels: u32,
        /// Bits of a sample, where that says something.
        depth: Option<u32>,
    },
    Text,
}

/// A track of a film.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Track<'a> {
    pub kind: Kind,
    /// Matroska's name of the codec: `V_FFV1`, `V_MJPEG`, `A_FLAC`, `A_PCM/INT/LIT`, `S_TEXT/UTF8`.
    pub codec: &'a str,
    /// What the codec has to know before the first sample (`CodecPrivate`); empty, if nothing.
    pub setup: &'a [u8],
    /// How long each sample lasts in nanoseconds, if all last as long.
    pub each: Option<u64>,
    /// By the letters of ISO 639-2, or BCP 47 if it has more.
    pub language: Option<&'a str>,
    pub name: Option<&'a str>,
}

/// A sample of a track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sample<'a> {
    /// Which track it is of, from 0 on.
    pub track: usize,
    /// When it is shown or heard, in nanoseconds from the beginning. (The file has tenths of milliseconds.)
    pub time: u64,
    /// How long, if the track does not say it: text needs it.
    pub lasts: Option<u64>,
    /// It needs none before it.
    pub begins: bool,
    pub data: &'a [u8],
}

/// What is to be done when all samples are written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct End {
    /// The last bytes, after all others.
    pub last: Vec<u8>,
    /// Bytes to be written over others, and from which place of the file on.
    pub over: Vec<(u64, Vec<u8>)>,
}

/// Nanoseconds of a unit of time in the file.
const UNIT: u64 = 100_000;
/// How long a cluster is at the most, in these units: a sample's time is told from that of its cluster, in 15 bits. A second is as often as a player may have to look.
const LASTS: u64 = 10_000;
/// How many bytes it has before another one begins.
const BYTES: usize = 5 << 20;
/// The most tracks: their numbers take one byte.
const TRACKS: usize = 126;
/// Bytes that are kept for the list of parts, at the beginning: three names and their places take 21 each.
const PARTS: usize = 96;

/// Names of elements (RFC 9559, 5.1).
mod id {
    /// What the file is, and who can read it.
    pub(crate) const EBML: u32 = 0x1A45_DFA3;
    /// The film itself: all that follows.
    pub(crate) const SEGMENT: u32 = 0x1853_8067;
    /// Where the other parts are.
    pub(crate) const SEEK_HEAD: u32 = 0x114D_9B74;
    /// What is told of the whole film.
    pub(crate) const INFO: u32 = 0x1549_A966;
    /// What is told of its tracks.
    pub(crate) const TRACKS: u32 = 0x1654_AE6B;
    /// Samples of a second or so.
    pub(crate) const CLUSTER: u32 = 0x1F43_B675;
    /// Where pictures begin.
    pub(crate) const CUES: u32 = 0x1C53_BB6B;
    /// How long the film is, among what is told of it.
    pub(crate) const DURATION: u32 = 0x4489;
}

/// Makes room for so many more.
pub(crate) fn reserve<T>(to: &mut Vec<T>, more: usize) -> Result<(), Error> {
    to.try_reserve(more).map_err(|_e| Error::AllocationFailed)
}

fn wide(own: usize) -> u64 {
    u64::try_from(own).unwrap_or(u64::MAX)
}

/// Where a picture begins.
#[derive(Debug, Clone, Copy)]
struct Cue {
    time: u64,
    track: u64,
    /// Where its cluster is in the segment, and it in that.
    cluster: u64,
    inside: u64,
}

/// Writes a film.
#[derive(Debug)]
pub struct Writer {
    /// How many bytes were given by now.
    given: u64,
    /// Where what is in the segment begins; and in it what is told of the film and its tracks, and how long it is.
    segment: u64,
    info: u64,
    tracks: u64,
    duration: u64,
    /// Of each track how long a sample lasts in nanoseconds, or 0.
    each: Vec<u64>,
    /// Which track the list is of.
    main: usize,
    has_pictures: bool,
    /// The samples of the cluster that is not given yet, and its time.
    cluster: Vec<u8>,
    time: Option<u64>,
    /// When the last sample ends.
    end: u64,
    cues: Vec<Cue>,
}

impl Writer {
    /// Of a film with these tracks: what it writes them with, and its first bytes.
    ///
    /// # Errors
    /// [`Error::BadTrack`] and [`Error::AllocationFailed`].
    pub fn new(tracks: &[Track<'_>]) -> Result<(Self, Vec<u8>), Error> {
        if tracks.is_empty() || tracks.len() > TRACKS {
            return Err(Error::BadTrack);
        }
        let mut to = Vec::new();
        ebml::bytes(id::EBML, &about()?, &mut to)?;
        // (How long the segment is comes at the end.)
        reserve(&mut to, ebml::HEAD.saturating_add(PARTS))?;
        to.extend_from_slice(&id::SEGMENT.to_be_bytes());
        to.extend_from_slice(&ebml::UNKNOWN);
        let segment = to.len();
        let after = segment.saturating_add(PARTS);
        ebml::fill(&mut to, after)?;
        let inside = |to: &Vec<u8>| wide(to.len().saturating_sub(segment));
        let info = inside(&to);
        let mut own = Vec::new();
        ebml::number(0x002A_D7B1, UNIT, &mut own)?;
        for id in [0x4D80, 0x5741] {
            ebml::bytes(id, b"paranoid-tomkv", &mut own)?;
        }
        // (Nothing where its length will be: a name of two bytes, one for the size, and eight.)
        let all = own.len().saturating_add(11);
        ebml::fill(&mut own, all)?;
        ebml::bytes(id::INFO, &own, &mut to)?;
        let duration = wide(to.len().saturating_sub(11));
        let place = inside(&to);
        let mut all = Vec::new();
        let mut each = Vec::new();
        reserve(&mut each, tracks.len())?;
        for (track, number) in tracks.iter().zip(1u64..) {
            ebml::bytes(0xAE, &entry(track, number)?, &mut all)?;
            each.push(track.each.unwrap_or(0));
        }
        ebml::bytes(id::TRACKS, &all, &mut to)?;
        // (That of the first pictures, or else of the first track.)
        let main = tracks.iter().position(|own| matches!(own.kind, Kind::Pictures { .. }));
        let own = Self {
            given: wide(to.len()),
            segment: wide(segment),
            info,
            tracks: place,
            duration,
            each,
            main: main.unwrap_or(0),
            has_pictures: main.is_some(),
            cluster: Vec::new(),
            time: None,
            end: 0,
            cues: Vec::new(),
        };
        let parts = own.parts(None)?;
        let from = to.get_mut(segment..after).unwrap_or_default();
        for (to, own) in from.iter_mut().zip(parts) {
            *to = own;
        }
        Ok((own, to))
    }

    /// The next sample, in the order in which they are decoded; those of all tracks as they are needed, by their times. What is to be written now: mostly nothing, and
    /// then a second of the film.
    ///
    /// # Errors
    /// [`Error::BadSample`] and [`Error::AllocationFailed`]. Nothing is written of this sample then, and others can follow.
    pub fn sample(&mut self, own: &Sample<'_>) -> Result<Vec<u8>, Error> {
        /// It begins anew.
        const BEGINS: u8 = 0x80;
        let each = *self.each.get(own.track).ok_or(Error::BadSample)?;
        let number = u8::try_from(own.track.saturating_add(1)).map_err(|_e| Error::BadSample)?;
        let time = own.time.saturating_add(UNIT / 2) / UNIT;
        // (Of sound alone once for each cluster.)
        let is_cue = own.begins && own.track == self.main;
        let is_over = self.time.is_some_and(|from| {
            // (At a picture that begins, if there is one in time.)
            let long = time.saturating_sub(from);
            self.cluster.len() > BYTES || long > LASTS.saturating_mul(2) || is_cue && long >= LASTS
        });
        // (It may be a little earlier than the cluster, as pictures are that are stored after those they are made of.)
        let from = self.time.filter(|_| !is_over).unwrap_or(time);
        let far = i64::try_from(time).ok().zip(i64::try_from(from).ok());
        let far = far.and_then(|(time, from)| i16::try_from(time.checked_sub(from)?).ok());
        let [a, b] = far.ok_or(Error::BadSample)?.to_be_bytes();
        let size = own.data.len().saturating_add(4);
        let (mut head, mut more) = (Vec::new(), Vec::new());
        if let Some(lasts) = own.lasts {
            ebml::number(0x9B, lasts.saturating_add(UNIT / 2) / UNIT, &mut more)?;
            if !own.begins {
                // (That it needs another is said by which: the one right before it, for want of better knowledge.)
                ebml::bytes(0xFB, &[0xFF], &mut more)?;
            }
            ebml::head(0xA1, size, &mut head)?;
            let all = head.len().saturating_add(size).saturating_add(more.len());
            let mut group = Vec::new();
            ebml::head(0xA0, all, &mut group)?;
            reserve(&mut group, head.len())?;
            group.extend_from_slice(&head);
            head = group;
        } else {
            ebml::head(0xA3, size, &mut head)?;
        }
        // (All memory is there before anything changes: what is finished would be lost otherwise.)
        let all = head.len().saturating_add(size).saturating_add(more.len());
        reserve(&mut self.cluster, all)?;
        reserve(&mut self.cues, 1)?;
        let out = if is_over { self.close()? } else { Vec::new() };
        self.time = Some(from);
        let inside = wide(self.cluster.len());
        let is_listed = is_cue && (self.has_pictures || inside == 0);
        // (A block in a group says by what else is in it whether it begins anew.)
        let flags = if own.begins && own.lasts.is_none() { BEGINS } else { 0 };
        self.cluster.extend_from_slice(&head);
        self.cluster.extend_from_slice(&[number | 0x80, a, b, flags]);
        self.cluster.extend_from_slice(own.data);
        self.cluster.extend_from_slice(&more);
        if is_listed {
            let track = u64::from(number);
            self.cues.push(Cue { time, track, cluster: u64::MAX, inside });
        }
        self.end = self.end.max(own.time.saturating_add(own.lasts.unwrap_or(each)));
        Ok(out)
    }

    /// Ends the cluster that is being written, and gives it.
    fn close(&mut self) -> Result<Vec<u8>, Error> {
        let mut to = Vec::new();
        let Some(time) = self.time else { return Ok(to) };
        let mut head = Vec::new();
        ebml::number(0xE7, time, &mut head)?;
        ebml::head(id::CLUSTER, head.len().saturating_add(self.cluster.len()), &mut to)?;
        to.extend_from_slice(&head);
        to.extend_from_slice(&self.cluster);
        let place = self.given.saturating_sub(self.segment);
        for own in self.cues.iter_mut().rev().take_while(|own| own.cluster == u64::MAX) {
            own.cluster = place;
            own.inside = own.inside.saturating_add(wide(head.len()));
        }
        self.cluster.clear();
        self.time = None;
        self.given = self.given.saturating_add(wide(to.len()));
        Ok(to)
    }

    /// The list of parts, as long as it always is.
    fn parts(&self, cues: Option<u64>) -> Result<Vec<u8>, Error> {
        let mut all = Vec::new();
        let places = [
            Some((id::INFO, self.info)),
            Some((id::TRACKS, self.tracks)),
            cues.map(|own| (id::CUES, own)),
        ];
        for (id, place) in places.into_iter().flatten() {
            let mut own = Vec::new();
            ebml::bytes(0x53AB, &id.to_be_bytes(), &mut own)?;
            ebml::place(0x53AC, place, &mut own)?;
            ebml::bytes(0x4DBB, &own, &mut all)?;
        }
        let mut to = Vec::new();
        ebml::bytes(id::SEEK_HEAD, &all, &mut to)?;
        ebml::fill(&mut to, PARTS)?;
        Ok(to)
    }

    /// Ends the film.
    ///
    /// # Errors
    /// [`Error::AllocationFailed`].
    pub fn end(mut self) -> Result<End, Error> {
        let mut last = self.close()?;
        let place = self.given.saturating_sub(self.segment);
        let mut all = Vec::new();
        for own in &self.cues {
            let (mut one, mut at) = (Vec::new(), Vec::new());
            ebml::number(0xB3, own.time, &mut one)?;
            for (id, own) in [(0xF7, own.track), (0xF1, own.cluster), (0xF0, own.inside)] {
                ebml::number(id, own, &mut at)?;
            }
            ebml::bytes(0xB7, &at, &mut one)?;
            ebml::bytes(0xBB, &one, &mut all)?;
        }
        let cues = (!all.is_empty()).then_some(place);
        if cues.is_some() {
            let before = last.len();
            ebml::bytes(id::CUES, &all, &mut last)?;
            self.given = self.given.saturating_add(wide(last.len().saturating_sub(before)));
        }
        let mut lasts = Vec::new();
        ebml::float(id::DURATION, units(self.end), &mut lasts)?;
        let mut size = Vec::new();
        reserve(&mut size, 8)?;
        size.extend_from_slice(&ebml::long(self.given.saturating_sub(self.segment)));
        let mut over = Vec::new();
        reserve(&mut over, 3)?;
        over.push((self.segment.saturating_sub(8), size));
        over.push((self.segment, self.parts(cues)?));
        over.push((self.duration, lasts));
        Ok(End { last, over })
    }
}

/// Nanoseconds in units of the file, with what is less than one.
fn units(own: u64) -> f64 {
    let part = |own: u64| u32::try_from(own).map_or(f64::MAX, f64::from);
    // (In two parts, each of which a number with a point has exactly.)
    let (whole, rest) = (own / UNIT, own % UNIT);
    part(whole >> 32) * 4_294_967_296.0 + part(whole & 0xFFFF_FFFF) + part(rest) / part(UNIT)
}

/// What the file is: Matroska of version 4, which readers of version 2 can read.
fn about() -> Result<Vec<u8>, Error> {
    let mut to = Vec::new();
    for (id, own) in [(0x4286, 1), (0x42F7, 1), (0x42F2, 4), (0x42F3, 8)] {
        ebml::number(id, own, &mut to)?;
    }
    ebml::bytes(0x4282, b"matroska", &mut to)?;
    ebml::number(0x4287, 4, &mut to)?;
    ebml::number(0x4285, 2, &mut to)?;
    Ok(to)
}

/// What is told of a track.
fn entry(own: &Track<'_>, number: u64) -> Result<Vec<u8>, Error> {
    let mut to = Vec::new();
    let kind = match own.kind {
        Kind::Pictures { .. } => 1,
        Kind::Sound { .. } => 2,
        Kind::Text => 17,
    };
    // Its number, which is its name among all films too; its kind; and that samples are not put together.
    for (id, own) in [(0xD7, number), (0x73C5, number), (0x83, kind), (0x9C, 0)] {
        ebml::number(id, own, &mut to)?;
    }
    // (Without a word of it a track is English, so that "not known" has to be said. Three letters are of ISO 639-2, which older readers know alone.)
    let language = own.language.unwrap_or("und");
    let is_short = language.len() == 3;
    ebml::bytes(0x0022_B59C, if is_short { language } else { "und" }.as_bytes(), &mut to)?;
    if !is_short {
        ebml::bytes(0x0022_B59D, language.as_bytes(), &mut to)?;
    }
    if let Some(own) = own.name {
        ebml::bytes(0x536E, own.as_bytes(), &mut to)?;
    }
    ebml::bytes(0x86, own.codec.as_bytes(), &mut to)?;
    if !own.setup.is_empty() {
        ebml::bytes(0x63A2, own.setup, &mut to)?;
    }
    if let Some(own) = own.each.filter(|own| *own > 0) {
        ebml::number(0x0023_E383, own, &mut to)?;
    }
    let mut all = Vec::new();
    match own.kind {
        Kind::Pictures { width, height, shown, colour, fields } => {
            let shown = shown.unwrap_or((width, height));
            if [width, height, shown.0, shown.1].contains(&0) {
                return Err(Error::BadTrack);
            }
            // (1: of fields; 2: of whole pictures.)
            ebml::number(0x9A, if fields.is_some() { 1 } else { 2 }, &mut all)?;
            if let Some(is_upper) = fields {
                ebml::number(0x9D, if is_upper { 1 } else { 6 }, &mut all)?;
            }
            let sizes = [(0xB0, width), (0xBA, height), (0x54B0, shown.0), (0x54BA, shown.1)];
            for (id, own) in sizes {
                ebml::number(id, own.into(), &mut all)?;
            }
            if let Some(own) = colour {
                let mut to = Vec::new();
                let range = if own.is_full { 2 } else { 1 };
                let numbers = [
                    (0x55B1, own.matrix),
                    (0x55B9, range),
                    (0x55BA, own.transfer),
                    (0x55BB, own.primaries),
                ];
                for (id, own) in numbers {
                    ebml::number(id, own.into(), &mut to)?;
                }
                ebml::bytes(0x55B0, &to, &mut all)?;
            }
            ebml::bytes(0xE0, &all, &mut to)?;
        }
        Kind::Sound { rate, channels, depth } => {
            if rate == 0 || channels == 0 {
                return Err(Error::BadTrack);
            }
            ebml::float(0xB5, rate.into(), &mut all)?;
            ebml::number(0x9F, channels.into(), &mut all)?;
            if let Some(own) = depth {
                ebml::number(0x6264, own.into(), &mut all)?;
            }
            ebml::bytes(0xE1, &all, &mut to)?;
        }
        Kind::Text => {}
    }
    Ok(to)
}
