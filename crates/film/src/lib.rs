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
//! Where the pictures and sounds of a film lie in its file, for one that nobody vouches for.
//!
//! A [`Reader`] reads nothing itself. It says which bytes it wants next, is given them, and goes on, until its [`Film`]
//! is whole. The film can be asked all the while: what is not known yet is told from what is not there.
//!
//! ```
//! # fn read_at(film: &[u8], own: std::ops::Range<u64>) -> &[u8] {
//! #     let [from, to] = [own.start, own.end].map(|v| usize::try_from(v).unwrap());
//! #     &film[from..to.min(film.len())]
//! # }
//! # fn main() -> Result<(), paranoid_film::Error> {
//! # let mut file = b"DKIF\0\0\x20\0AV01\x40\x01\xf0\0\x18\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0".to_vec();
//! # file.extend(b"\x03\0\0\0\0\0\0\0\0\0\0\0abc");
//! use paranoid_film::{Limits, Reader, Shown};
//!
//! let mut reader = Reader::new(file.len() as u64, Limits::default());
//! while let Some(wanted) = reader.wants() {
//!     reader.give(read_at(&file, wanted))?;
//! }
//! let film = reader.film();
//! assert_eq!(film.at(0, 0), Shown::Sample(0));
//! assert_eq!(film.sample(0, 0).map(|own| (own.at, own.size)), Some((44, 3)));
//! # Ok(())
//! # }
//! ```

mod amf;
mod ape;
mod asf;
mod avi;
mod bare;
mod boxes;
#[cfg(any(feature = "h264", feature = "hevc"))]
mod coded;
#[cfg(not(any(feature = "h264", feature = "hevc")))]
#[path = "uncoded.rs"]
mod coded;
mod disc;
mod dv;
mod ebml;
mod entry;
mod facts;
mod flv;
mod frames;
mod halves;
mod heard;
mod id;
mod id3;
mod ivf;
mod line;
mod lossless;
mod mkv;
mod monkey;
mod mp4;
mod music;
mod mxf;
mod mxf_heads;
mod mxf_index;
mod names;
mod near;
mod note;
mod note_mkv;
mod note_mp4;
mod ogg;
mod ogg_heads;
mod older;
mod pack;
mod packed;
mod packets;
mod pair;
mod pictures;
mod plain;
mod real;
mod real_heads;
mod short;
mod sony;
mod tables;
mod tape;
mod way;
mod woven;

pub use facts::{Chroma, Coding, Level, Light, Screen};
pub use heard::SoundCoding;
pub use note::{About, Key, Note, Value};
use std::fmt;
use std::ops::Range;

/// Why a film's index goes no further. What was read before is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// None of the kinds of files that are read here.
    Unknown,
    /// The file ends within something that it says is there.
    Truncated,
    /// What the file says of itself cannot be.
    Invalid(&'static str),
    /// The index is larger than [`Limits::index`].
    TooLarge,
    /// There is no memory for the index.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unknown => f.write_str("not a kind of film that is known"),
            Self::Truncated => f.write_str("the film ends early"),
            Self::Invalid(what) => write!(f, "invalid: {what}"),
            Self::TooLarge => f.write_str("the film's index is larger than allowed"),
            Self::OutOfMemory => f.write_str("no memory for the film's index"),
        }
    }
}

impl std::error::Error for Error {}

/// What kind of file a film is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Container {
    Ivf,
    Mp4,
    /// `QuickTime`'s own, MOV: files that say so, or say nothing, as those from before there was MP4.
    QuickTime,
    Matroska,
    WebM,
    /// MPEG's, as on discs: `.mpg`, `.vob`.
    ProgramStream,
    /// MPEG's, as it is sent: `.ts`, `.m2ts`.
    TransportStream,
    /// None: pictures alone.
    Bare,
    /// Subtitles of discs of high definition alone, which are pictures: `.sup`. Their times are those of the film that they are for.
    Pgs,
    /// Subtitles of a DVD alone, with an index of text beside them: `.sub` and `.idx`. Their times are those of the film that they are for.
    VobSub,
    /// Ogg: `.ogg`, `.oga`, `.ogv`, `.opus` and `.spx`.
    Ogg,
    /// AVI, with one index or many.
    Avi,
    /// MXF of broadcasters and editors: `.mxf`.
    Mxf,
    /// Microsoft's ASF: `.wmv`, `.wma`, `.asf`.
    Asf,
    /// Flash's own: `.flv`. (Its later `.f4v` is MP4.)
    Flv,
    /// `RealMedia`: `.rm`, `.rmvb`.
    Real,
    /// `RealAudio` alone: `.ra`.
    RealAudio,
    /// DV as it comes from a tape: `.dv`, `.dif`.
    Dv,
    /// WAV, and what was made of it for more than 4 GB: RF64, BW64 and Sony's W64.
    Wav,
    /// AIFF and AIFF-C.
    Aiff,
    /// Apple's Core Audio Format.
    Caf,
    /// Sun's and `NeXT`'s: `.au`, `.snd`.
    Au,
    /// What was taken from a `MiniDisc`: `.aea`.
    Aea,
    /// Sony's `OpenMG`: `.oma`, `.aa3`.
    Oma,
    /// FLAC as it is.
    Flac,
    /// `WavPack` as it is: `.wv`.
    WavPack,
    /// True Audio: `.tta`.
    Tta,
    /// Monkey's Audio: `.ape`.
    Ape,
    /// Shorten: `.shn`.
    Shorten,
    /// Musepack: `.mpc`.
    Musepack,
    /// Sound of one bit a sample, as DSDIFF: `.dff`.
    Dsdiff,
    /// The same, as Sony has it: `.dsf`.
    Dsf,
    /// The frames of a codec for sound, one after the other, with no more than tags around them: `.mp3`, `.aac`, `.ac3`, `.eac3`, `.dts`,
    /// `.amr`.
    Frames,
}

/// See [`Film::layout`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[expect(clippy::exhaustive_enums, reason = "there is no other way")]
pub enum Layout {
    /// Before its pictures and sounds ("fast start").
    IndexFirst,
    /// After them, as most cameras write it.
    IndexLast,
    /// In parts, each before some pictures and sounds.
    Fragments,
}

/// What a film may cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes wanted at once; at least [`LEAST_RANGE`], whatever is said here, and as many as the largest page has in Ogg (65,311).
    pub range: usize,
    /// The most bytes of memory that the index takes.
    pub index: usize,
}

/// The least that is wanted at once where there is so much: what most kinds of files are told by. Of films in packets it is
/// 2,048 bytes.
pub const LEAST_RANGE: usize = 64;

/// The least that is wanted at once of a film in packets: some ten of them, of 188 bytes, or the largest head of one.
const PACKETS: usize = 2048;

impl Default for Limits {
    /// A megabyte at once, which a disk reads in some milliseconds; and an index of 64 MiB, which is one of days.
    fn default() -> Self {
        Self { range: 1 << 20, index: 1 << 26 }
    }
}

/// What a track is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Kind {
    Picture,
    Sound,
    Text,
    Other,
}

/// One of the things that a film holds side by side.
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
#[non_exhaustive]
pub struct Track {
    pub kind: Kind,
    /// The codec as the file names it (`AV01`), known here or not. MP4 calls sound of many kinds `mp4a`: it is `mp4a` here only if it is AAC, or if
    /// nothing says what it is. MP3 is `mpga`, as in MPEG streams. `????` is sound that has no name, and pictures in an MPEG stream that
    /// nothing here can read.
    pub codec: [u8; 4],
    /// The width and height of pictures as the file has them, which a codec's own headers may contradict.
    pub size: (u32, u32),
    /// A second is so many units of time, over so many: `(24000, 1001)` for 24000 / 1001 a second. Neither is 0.
    pub second: (u32, u32),
    /// The number the file gives it.
    pub id: u32,
    /// Which of its descriptions this is, counted from 0: in MP4 and MOV the one that most samples have, if it has more than one. See [`Sample::form`].
    pub form: usize,
    /// Three letters of ISO 639-2, where the file says: `und` if it says that it does not know.
    pub language: Option<[u8; 3]>,
    /// Whether it is one of those meant to be shown when nobody chooses.
    pub is_default: bool,
    /// Whether it is meant to be shown also to those who want no subtitles, as it has only what the film's own language leaves unsaid: signs, and
    /// speech in others. Matroska says so of any track, and MP4 of texts (`tx3g`); other files do not.
    pub is_forced: bool,
    /// How wide a pixel is, and how high: `(1, 1)` where the file does not say. Neither is 0.
    pub pixel: (u32, u32),
    /// The part of each picture that is meant to be seen, before it is turned; `None` for all of it.
    pub crop: Option<Crop>,
    /// Quarter turns clockwise, 0 to 3, that show a picture upright; and whether it is mirrored from left to right first.
    pub turn: u8,
    pub is_mirrored: bool,
    pub colour: Option<Colour>,
    /// How pictures are made of two fields, one of every other line: `None` if they are not, or if nothing says so. MOV and Matroska may say it, and
    /// the codec's own data may contradict.
    pub fields: Option<Fields>,
    pub sound: Option<Sound>,
    /// When it begins, and when it ends if the file says: samples or parts of them that are shown outside of this are
    /// there to decode others, and not to be seen or heard.
    pub starts: i64,
    pub ends: Option<i64>,
    /// How much of the sound that is decoded comes before what is to be heard, and after it, in nanoseconds, where the file says that so: Matroska
    /// does, whose units of time are mostly too long for it. Times have the first taken off, and the second is known once the end was read. MP4
    /// says the same by `starts` and `ends`.
    pub before: u64,
    pub after: u64,
    /// How long the file says that it is, if it does: known before all is read, and not always true.
    pub long: Option<i64>,
    /// Whether the file cuts it into parts, of which only where the first one begins was kept to: times past it are not as
    /// the file means them.
    pub is_edited: bool,
    /// The file tells no times, but only which picture is stored after which, as AVI does: [`Sample::shown`] is right for each picture unless some
    /// are stored before others that are shown earlier. Then the pictures have the same times all together, in the order in which their
    /// codec shows them.
    pub is_counted: bool,
    /// What the film says of [`Track::light`].
    light: Option<Light>,
    /// What the file says itself of [`Track::sound_coding`]: loudspeakers, and bits a second; 0 for either if it does not.
    speakers: u32,
    speed: u32,
    setup: Vec<u8>,
}

impl Track {
    fn new(kind: Kind, codec: [u8; 4], size: (u32, u32), second: (u32, u32)) -> Self {
        Self {
            kind,
            codec,
            size,
            second,
            id: 0,
            form: 0,
            language: None,
            is_default: true,
            is_forced: false,
            pixel: (1, 1),
            crop: None,
            turn: 0,
            is_mirrored: false,
            colour: None,
            fields: None,
            sound: None,
            starts: 0,
            ends: None,
            before: 0,
            after: 0,
            long: None,
            is_edited: false,
            is_counted: false,
            light: None,
            speakers: 0,
            speed: 0,
            setup: Vec::new(),
        }
    }

    /// What the file holds to set the codec up with, by the name it has there: `av1C`, `avcC`, `hvcC`, `vpcC`, `esds`,
    /// `dOps`. MOV may have it in a box called `wave`, which is looked into.
    ///
    /// AVI has nothing of the kind for H.264 and HEVC: there `avcC` and `hvcC` are what the first sample begins with, up to its first slice: units with
    /// start codes, not the box of that name. (Without them, nobody could begin later in such a film.)
    ///
    /// Of Matroska it is what the film calls `CodecPrivate`, under the name that MP4 has for that codec: `esds` is then an
    /// `AudioSpecificConfig` alone, and `dOps` an `OpusHead`; of plain sound `pcmC`; and `priv` for codecs that MP4 has no name for. The
    /// codec's whole name is `name`.
    ///
    /// Of codecs that go by a palette, or by how many bits a pixel has (`cvid`, `rle `, `rpza`, `smc `, `CRAM` and `mrle`), there is all that the film says
    /// of its pictures. In AVI, and in Matroska with names of Windows, that is `strf`: a `BITMAPINFOHEADER`, and the palette. In MOV it is `stsd`: all
    /// descriptions, one after the other, each with its length and the codec's name. ([`Sample::form`] says which.) Matroska with `QuickTime`'s names
    /// has one such description, in `priv`.
    ///
    /// Of MPEG-1, MPEG-2, MPEG-4 and VC-1 in packets `priv` is the first headers that were found, which are before the first picture too: for who begins
    /// at a picture that has none of its own.
    #[must_use]
    pub fn setup(&self, name: [u8; 4]) -> Option<&[u8]> {
        let all = boxes::Span { from: 0, to: self.setup.len() };
        let own = boxes::first(&self.setup, all, name).or_else(|| {
            boxes::first(&self.setup, boxes::first(&self.setup, all, *b"wave")?, name)
        })?;
        Some(own.of(&self.setup))
    }
}

/// A part of a picture, in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "a rectangle has no more")]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// What colours are, by the numbers of ISO/IEC 23091-2, as the file has them; a codec's own headers may contradict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Colour {
    pub primaries: u16,
    pub transfer: u16,
    pub matrix: u16,
    /// Whether samples use all of their range; `None` where it is not said.
    pub is_full: Option<bool>,
}

/// Of pictures made of two fields, which is which: the upper field has the first of all lines.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(clippy::exhaustive_structs, reason = "there is no more to say of two")]
pub struct Fields {
    pub is_upper_stored_first: bool,
    /// It is of an earlier time.
    pub is_upper_shown_first: bool,
}

/// What sound is, as the file has it; a codec's own headers may contradict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Sound {
    /// 0 where only the sound itself tells.
    pub channels: u32,
    /// Samples a second.
    pub rate: u32,
    /// Bits of a sample, or 0 where it is not said. Only of plain sound is it certain.
    pub bits: u32,
}

/// What is decoded at once: a picture, or some sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Sample {
    /// Where it begins in the file, and its bytes. In an MP4 that is cut off, or says what is not so, it may lie past the
    /// file's end.
    pub at: u64,
    pub size: u32,
    /// Which description it goes by, counted from 0. That of [`Track::form`] is the one that the track tells of; of others only `stsd` tells: see
    /// [`Track::setup`]. They may be of another codec: some films begin with a still picture.
    pub form: usize,
    /// When it is shown, in the track's units. Below 0 it is not: it is there to decode others.
    pub shown: i64,
    /// Until when: `None` where that is not known, as of the last one that was read.
    pub until: Option<i64>,
    /// Whether decoding can begin with it: `None` where the file does not say.
    pub begins: Option<bool>,
}

/// New colours for pictures that go by a palette, in AVI: a chunk of the first number that changes, how many do (0 for 256), two bytes that mean nothing,
/// and red, green, blue and a fourth byte for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Repaint {
    /// The first sample that has them.
    pub before: usize,
    /// Where they are in the file, and how many bytes.
    pub at: u64,
    pub size: u32,
}

/// What is shown at some time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// The sample of this number, in the order of decoding.
    Sample(usize),
    /// What is read so far does not tell: read on.
    NotYet,
    /// None: there is no such track, or it begins later.
    Nothing,
}

/// A film, as far as it is known.
#[derive(Debug, Default)]
pub struct Film {
    tracks: Vec<Track>,
    whole: bool,
    source: Source,
}

/// What samples are found in.
#[derive(Debug, Default)]
#[expect(clippy::large_enum_variant, reason = "a film has one")]
enum Source {
    #[default]
    None,
    Ivf(ivf::Frames),
    Mp4(mp4::Mp4),
    Packed(packed::Packed),
    Mkv(mkv::Mkv),
    Ogg(ogg::Ogg),
    Plain(plain::Plain),
    Bare(bare::Bare),
    Music(music::Music),
    Avi(avi::Avi),
    Mxf(mxf::Mxf),
    Asf(asf::Asf),
    Flv(flv::Flv),
    Real(real::Real),
    Dv(dv::Dv),
    Pair(pair::Pair),
}

impl Film {
    /// Its tracks: none until they are known.
    #[must_use]
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// What kind of file it is, once that is known: that is before its tracks are.
    #[must_use]
    pub fn container(&self) -> Option<Container> {
        Some(match &self.source {
            Source::None => return None,
            Source::Ivf(_) => Container::Ivf,
            Source::Mp4(own) if !own.is_told() => return None,
            Source::Mp4(own) => match own.brands().first() {
                Some(own) if own != b"qt  " => Container::Mp4,
                _ => Container::QuickTime,
            },
            Source::Mkv(own) if own.is_web? => Container::WebM,
            Source::Mkv(_) => Container::Matroska,
            Source::Ogg(_) => Container::Ogg,
            Source::Plain(own) => own.container(),
            Source::Bare(own) => return own.container(),
            Source::Music(own) => own.container(),
            Source::Avi(_) => Container::Avi,
            Source::Mxf(_) => Container::Mxf,
            Source::Asf(_) => Container::Asf,
            Source::Flv(_) => Container::Flv,
            Source::Real(own) if own.is_alone() => Container::RealAudio,
            Source::Real(_) => Container::Real,
            Source::Dv(_) => Container::Dv,
            Source::Pair(_) => Container::VobSub,
            Source::Packed(own) => own.container(),
        })
    }

    /// Where an MP4 or MOV has its index, once that is known; `None` for other films. A player that has only the beginning of a film can show it at once in
    /// all but [`Layout::IndexLast`].
    #[must_use]
    pub fn layout(&self) -> Option<Layout> {
        if let Source::Mp4(own) = &self.source { own.layout() } else { None }
    }

    /// The kinds that an MP4 says it is, by four letters each (`isom`, `avc1`): the first is what it is above all, and may come again. Empty
    /// for other films.
    #[must_use]
    pub fn brands(&self) -> &[[u8; 4]] {
        if let Source::Mp4(own) = &self.source { own.brands() } else { &[] }
    }

    /// What the film says about itself and its tracks, as far as that was read: MP4 has it with its tracks, and Matroska partly at its end.
    /// A film that is read from [`Reader::near`] a place has none, as the reader before it has them.
    #[must_use]
    pub fn notes(&self) -> &[Note] {
        self.said().map_or(&[], |own| &own.all)
    }

    /// How many notes there are besides, for which there was no room. (Of tags in Matroska that are too many altogether, each list counts as one.)
    #[must_use]
    pub fn notes_left_out(&self) -> usize {
        self.said().map_or(0, |own| own.left_out)
    }

    fn said(&self) -> Option<&note::Notes> {
        match &self.source {
            Source::Mp4(own) => Some(&own.notes),
            Source::Mkv(own) => Some(&own.notes),
            Source::Ogg(own) => Some(&own.notes),
            Source::Plain(own) => Some(&own.notes),
            Source::Bare(own) => Some(&own.notes),
            Source::Music(own) => Some(&own.notes),
            Source::Avi(own) => Some(&own.notes),
            Source::Mxf(own) => Some(&own.notes),
            Source::Asf(own) => Some(&own.notes),
            Source::Flv(own) => Some(&own.notes),
            Source::Real(own) => Some(&own.notes),
            Source::Pair(own) => Some(&own.notes),
            Source::None | Source::Ivf(_) | Source::Packed(_) | Source::Dv(_) => None,
        }
    }

    /// Whether all is read that will be: no more samples come. (After an error too: there are none past it.)
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.whole
    }

    /// How many samples of a track are known.
    #[must_use]
    pub fn count(&self, track: usize) -> usize {
        match &self.source {
            Source::Ivf(own) if track == 0 => own.count(),
            Source::Mp4(own) => own.count(track),
            Source::Packed(own) => own.count(track),
            Source::Mkv(own) => own.count(track),
            Source::Ogg(own) => own.count(track),
            Source::Avi(own) => own.count(track),
            Source::Mxf(own) => own.count(track),
            Source::Asf(own) => own.count(track),
            Source::Flv(own) => own.count(track),
            Source::Real(own) => own.count(track),
            Source::Pair(own) => own.count(track),
            Source::Dv(own) if track < 2 => own.count(),
            Source::Plain(own) if track == 0 => own.count(),
            Source::Bare(own) if track == 0 => own.count(),
            Source::Music(own) if track == 0 => own.count(),
            Source::None
            | Source::Ivf(_)
            | Source::Plain(_)
            | Source::Bare(_)
            | Source::Music(_)
            | Source::Dv(_) => 0,
        }
    }

    /// Where the palette of a track changes, in the order of its samples: in AVI, as far as its index says. (In MOV, each [`Sample::form`] can have its
    /// own.)
    #[must_use]
    pub fn repaints(&self, track: usize) -> &[Repaint] {
        if let Source::Avi(own) = &self.source { own.repaints(track) } else { &[] }
    }

    /// The sample of this number, in the order of decoding.
    #[must_use]
    pub fn sample(&self, track: usize, number: usize) -> Option<Sample> {
        match &self.source {
            Source::Ivf(own) if track == 0 => own.sample(number),
            Source::Mp4(own) => own.sample(track, number, self.whole),
            Source::Packed(own) => own.sample(track, number),
            Source::Mkv(own) => own.sample(track, number, self.whole),
            Source::Ogg(own) => own.sample(track, number, self.whole),
            Source::Avi(own) => own.sample(track, number, self.whole),
            Source::Mxf(own) => own.sample(track, number, self.whole),
            Source::Asf(own) => own.sample(track, number, self.whole),
            Source::Flv(own) => own.sample(track, number, self.whole),
            Source::Real(own) => own.sample(track, number, self.whole),
            Source::Pair(own) => own.sample(track, number),
            Source::Dv(own) if track < 2 => own.sample(number),
            Source::Plain(own) if track == 0 => own.sample(number, self.whole),
            Source::Bare(own) if track == 0 => own.sample(number, self.whole),
            Source::Music(own) if track == 0 => own.sample(number, self.whole),
            Source::None
            | Source::Ivf(_)
            | Source::Plain(_)
            | Source::Bare(_)
            | Source::Music(_)
            | Source::Dv(_) => None,
        }
    }

    /// The last sample up to this one that decoding can begin with, so that this one is decoded: `None` where there is none, or the file
    /// does not say. What is stored after such a sample, but shown before it, may be made of others that are stored before it: for that
    /// it is the one before, if there is one.
    #[must_use]
    pub fn begin(&self, track: usize, number: usize) -> Option<usize> {
        let last = |number| match &self.source {
            Source::Mp4(own) => own.begin(track, number),
            Source::Packed(own) => own.begin(track, number),
            Source::Mkv(own) => own.begin(track, number),
            Source::Ogg(own) => own.begin(track, number),
            Source::Avi(own) => own.begin(track, number),
            Source::Mxf(own) => own.begin(track, number),
            Source::Asf(own) => own.begin(track, number),
            Source::Flv(own) => own.begin(track, number),
            Source::Real(own) => own.begin(track, number),
            Source::Pair(own) => own.begin(track, number),
            Source::Dv(own) if track < 2 => (number < own.count()).then_some(number),
            Source::Plain(own) if track == 0 => own.begin(number),
            Source::Bare(own) if track == 0 => own.begin(number),
            Source::Music(own) if track == 0 => own.begin(number),
            Source::None
            | Source::Ivf(_)
            | Source::Plain(_)
            | Source::Bare(_)
            | Source::Music(_)
            | Source::Dv(_) => None,
        };
        let begin = last(number)?;
        let shown = |number| self.sample(track, number).map(|own| own.shown);
        let is_led = shown(number) < shown(begin);
        let before = begin.checked_sub(1).filter(|_| is_led).and_then(last);
        before.or(Some(begin))
    }

    /// How many tracks there are besides, that made no sense or were too many.
    #[must_use]
    pub fn skipped(&self) -> usize {
        match &self.source {
            Source::Mp4(own) => own.skipped,
            Source::Packed(own) => own.skipped,
            Source::Mkv(own) => own.skipped,
            Source::Ogg(own) => own.skipped,
            Source::Avi(own) => own.skipped,
            Source::Mxf(own) => own.skipped,
            Source::Asf(own) => own.skipped,
            Source::Flv(own) => own.skipped,
            Source::Real(own) => own.skipped,
            Source::None
            | Source::Ivf(_)
            | Source::Plain(_)
            | Source::Bare(_)
            | Source::Music(_)
            | Source::Dv(_)
            | Source::Pair(_) => 0,
        }
    }

    /// Whether samples have to be put together, by [`Self::unpack`]: they lie in packets, among others, or the file has something once
    /// that all of them begin with.
    #[must_use]
    pub fn is_packed(&self) -> bool {
        match &self.source {
            Source::Packed(_)
            | Source::Mxf(_)
            | Source::Ogg(_)
            | Source::Asf(_)
            | Source::Real(_)
            | Source::Pair(_) => true,
            Source::Mkv(own) => own.is_packed(),
            Source::Music(own) => own.is_packed(),
            Source::Plain(own) => own.is_packed(),
            Source::None
            | Source::Ivf(_)
            | Source::Mp4(_)
            | Source::Avi(_)
            | Source::Flv(_)
            | Source::Dv(_)
            | Source::Bare(_) => false,
        }
    }

    /// Adds a sample's own bytes to `to`. `bytes` are those of the file that [`Sample::at`] and [`Sample::size`] tell. Where
    /// films are not packed, all of them are its own, and this only copies them.
    ///
    /// # Errors
    /// [`Error::Truncated`] if there are fewer bytes than it has: those that are there were added. [`Error::OutOfMemory`],
    /// and [`Error::Invalid`] if there is no such sample.
    pub fn unpack(
        &self,
        track: usize,
        number: usize,
        bytes: &[u8],
        to: &mut Vec<u8>,
    ) -> Result<(), Error> {
        if let Source::Packed(own) = &self.source {
            return own.unpack((track, number), bytes, to);
        }
        if let Source::Mxf(own) = &self.source {
            return own.unpack((track, number), bytes, to);
        }
        if let Source::Asf(own) = &self.source {
            return own.unpack((track, number), bytes, to);
        }
        if let Source::Real(own) = &self.source {
            return own.unpack((track, number), bytes, to);
        }
        if let Source::Pair(own) = &self.source {
            return own.unpack((track, number), bytes, to);
        }
        if let Source::Ogg(own) = &self.source {
            return own.unpack((track, number), bytes, to);
        }
        if let Source::Music(own) = &self.source
            && track == 0
            && own.is_packed()
        {
            return own.unpack(number, bytes, to);
        }
        let own = self.sample(track, number).ok_or(Error::Invalid("no such sample"))?;
        let size = usize::try_from(own.size).unwrap_or(usize::MAX);
        let own = bytes.get(..size).unwrap_or(bytes);
        if let Source::Plain(film) = &self.source
            && film.is_packed()
        {
            film.unpack(own, to)?;
            return if own.len() < size { Err(Error::Truncated) } else { Ok(()) };
        }
        if let Source::Mkv(film) = &self.source
            && let Some((number, woven)) = film.woven(track)
        {
            return woven.unpack(number, own, to);
        }
        if let Source::Mkv(film) = &self.source
            && film.is_zlib(track)
        {
            if own.len() < size {
                return Err(Error::Truncated);
            }
            // (What is broken keeps what was read before.)
            let all = paranoid_inflate::zlib(own, INFLATED).data;
            to.try_reserve(all.len()).map_err(|_unavailable| Error::OutOfMemory)?;
            to.extend_from_slice(&all);
            return Ok(());
        }
        let lead = if let Source::Mkv(own) = &self.source { own.lead(track) } else { &[] };
        to.try_reserve(own.len().saturating_add(lead.len()))
            .map_err(|_unavailable| Error::OutOfMemory)?;
        to.extend_from_slice(lead);
        to.extend_from_slice(own);
        if own.len() < size { Err(Error::Truncated) } else { Ok(()) }
    }

    /// The sample that is shown at this time: the last one that begins by then. (Past the end, that is the last.) Samples
    /// that a table puts further out of order than a thousand may be missed for another that is near.
    #[must_use]
    pub fn at(&self, track: usize, time: i64) -> Shown {
        match &self.source {
            _ if self.tracks.is_empty() && !self.whole => Shown::NotYet,
            Source::Ivf(own) if track == 0 => own.at(time, self.whole),
            Source::Mp4(own) => own.at(track, time, self.whole),
            Source::Packed(own) => own.at(track, time, self.whole),
            Source::Mkv(own) => own.at(track, time, self.whole),
            Source::Ogg(own) => own.at(track, time, self.whole),
            Source::Avi(own) => own.at(track, time, self.whole),
            Source::Mxf(own) => own.at(track, time, self.whole),
            Source::Asf(own) => own.at(track, time, self.whole),
            Source::Flv(own) => own.at(track, time, self.whole),
            Source::Real(own) => own.at(track, time, self.whole),
            Source::Pair(own) => own.at(track, time),
            Source::Dv(own) if track < 2 => own.at(time),
            Source::Plain(own) if track == 0 => own.at(time, self.whole),
            Source::Bare(own) if track == 0 => own.at(time, self.whole),
            Source::Music(own) if track == 0 => own.at(time, self.whole),
            Source::None
            | Source::Ivf(_)
            | Source::Plain(_)
            | Source::Bare(_)
            | Source::Music(_)
            | Source::Dv(_) => Shown::Nothing,
        }
    }
}

/// The most bytes of a sample that is stored as a stream of zlib: more than the largest picture of a subtitle has, 1920 by 1080 with a byte for each.
const INFLATED: usize = 1 << 22;

/// So many times in a row a reader can want the same bytes: once or twice happens where it learns what they are, and what is read in several goes moves on.
const MOST_SAME: u8 = 16;

/// Reads a film's index, from bytes that it is given.
#[derive(Debug)]
pub struct Reader {
    length: u64,
    limits: Limits,
    film: Film,
    wants: Range<u64>,
    /// So many times in a row it wanted the same bytes again.
    same: u8,
    /// The kind of file is not told by its first few bytes.
    is_odd: bool,
    /// The way to the place that it is to begin at.
    near: Option<near::Near>,
}

impl Reader {
    /// Of a file so many bytes long.
    #[must_use]
    pub fn new(length: u64, limits: Limits) -> Self {
        let film = Film { whole: length == 0, ..Film::default() };
        let mut reader =
            Self { length, limits, film, wants: 0..0, same: 0, is_odd: false, near: None };
        reader.want(0, LEAST_RANGE);
        reader
    }

    /// Of a DVD's subtitles that lie beside a film, in two files: `index` is all of the `.idx`, and the film is the `.sub`, so many bytes long. All is known at
    /// once, and no bytes are wanted: only those of its samples have to be read. Each language is a track, and its times are those of the film
    /// beside it.
    ///
    /// (A `.sub` alone is read by [`Self::new`], which goes through all of it, and does not say which languages there are.)
    ///
    /// # Errors
    /// [`Error::Unknown`] if this is no such index, [`Error::TooLarge`] and [`Error::OutOfMemory`]. Lines that make no sense are left out.
    pub fn beside(index: &[u8], length: u64, limits: Limits) -> Result<Self, Error> {
        let mut tracks = Vec::new();
        let source = Source::Pair(pair::Pair::read(index, length, limits.index, &mut tracks)?);
        let film = Film { tracks, whole: true, source };
        Ok(Self { length, limits, film, wants: 0..0, same: 0, is_odd: false, near: None })
    }

    /// Another reader of the same film, that begins near this time of a track: for a film in packets, or a Matroska, whose index is made by
    /// going through all of it, so that a player need not wait for that. It goes where the file says, or tries some places of it, and reads on
    /// from the one that is right. Until that is found, [`Film::at`] says [`Shown::NotYet`].
    ///
    /// Its tracks are those of this one, and its times too, but its samples have numbers of their own: the first of a track of pictures
    /// is one to begin with, and all after it can be decoded from there. A time past the film's end finds its end.
    ///
    /// Where a file's times jump, this can only go by what they say, and only the index of all of it knows better.
    ///
    /// `None` if the film needs no such thing, has no times to go by or nothing after its head, if none is known yet, and if there is no memory for it.
    #[must_use]
    pub fn near(&self, track: usize, time: i64) -> Option<Self> {
        let (length, most) = (self.length, self.limits.index);
        let mut tracks = Vec::new();
        tracks.try_reserve(self.film.tracks.len()).ok()?;
        tracks.extend_from_slice(&self.film.tracks);
        let mut near = None;
        let (source, next) = match &self.film.source {
            Source::Packed(own) => {
                let (mut way, next) = near::Near::new(own, (track, time), length)?;
                let mut packed = own.again(own.first, true).ok()?;
                let next = way.start(&mut packed, &mut tracks, next).ok()?;
                near = Some(way);
                (Source::Packed(packed), next)
            }
            Source::Mkv(own) => {
                let (own, next) = own.near(track, time, length)?;
                (Source::Mkv(own), next)
            }
            Source::Ogg(own) => {
                let (own, next) = own.near(track, time, length, &tracks)?;
                (Source::Ogg(own), next)
            }
            Source::Asf(own) => {
                let (own, next) = own.near((track, time), most)?;
                (Source::Asf(own), next)
            }
            Source::Flv(own) => {
                let (own, next) = own.near((track, time), length, most)?;
                (Source::Flv(own), next)
            }
            Source::Real(own) => {
                let (own, next) = own.near((track, time), length, most)?;
                (Source::Real(own), next)
            }
            Source::Bare(own) if track == 0 => {
                let (own, next) = own.near(time, length)?;
                (Source::Bare(own), next)
            }
            Source::Music(own) if track == 0 => {
                let (own, next) = own.near(time, length)?;
                (Source::Music(own), next)
            }
            Source::None
            | Source::Ivf(_)
            | Source::Mp4(_)
            | Source::Avi(_)
            | Source::Mxf(_)
            | Source::Dv(_)
            | Source::Plain(_)
            | Source::Music(_)
            | Source::Bare(_)
            | Source::Pair(_) => return None,
        };
        let film = Film { tracks, whole: false, source };
        let (limits, is_odd) = (self.limits, near.is_some());
        let mut reader = Self { length, limits, film, wants: 0..0, same: 0, is_odd, near };
        reader.want(next.0, next.1);
        // (A film may end where its samples were to begin: then there is nothing to look through.)
        (!reader.wants.is_empty()).then_some(reader)
    }

    /// Which bytes of the file it wants next: never none, and none past the file's end. `None` if it is done.
    #[must_use]
    pub fn wants(&self) -> Option<Range<u64>> {
        (!self.film.whole).then_some(self.wants.clone())
    }

    /// What is known so far.
    #[must_use]
    pub fn film(&self) -> &Film {
        &self.film
    }

    /// Goes on with the bytes from where it wanted them. There may be more than it wanted, which saves asking for what
    /// lies next; if there are fewer, the file ends there.
    ///
    /// # Errors
    /// Why the index ends here. The film is as whole as it will be then, with what was read before, and nothing more is
    /// wanted.
    pub fn give(&mut self, bytes: &[u8]) -> Result<(), Error> {
        if self.film.whole {
            return Ok(());
        }
        let result = self.read(bytes);
        // (No file is known with which this happens, and none should: but if there is one, whoever plays it does not wait for ever.)
        let result = if self.same > MOST_SAME {
            result.and(Err(Error::Invalid("a film that leads in a circle")))
        } else {
            result
        };
        self.film.whole |= result.is_err();
        if let (true, Source::Packed(own)) = (self.film.whole, &mut self.film.source) {
            // (Of a film that is cut off, the last samples are as long as they are.)
            let ended = own.finish(&mut self.film.tracks);
            return result.and(ended);
        }
        result
    }

    fn read(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let (mut from, mut bytes) = (self.wants.start, bytes);
        if matches!(self.film.source, Source::None) {
            self.film.source = if mp4::is_one(bytes) {
                Source::Mp4(mp4::Mp4::default())
            } else if mkv::is_one(bytes) {
                Source::Mkv(mkv::Mkv::new(self.limits.index))
            } else if ogg::is_one(bytes) {
                Source::Ogg(ogg::Ogg::new(self.limits.index))
            } else if avi::is_one(bytes) {
                Source::Avi(avi::Avi::new(self.limits.index))
            } else if mxf::begins(bytes) == Some(0) {
                Source::Mxf(mxf::Mxf::new(0, self.limits.index))
            } else if asf::is_one(bytes) {
                Source::Asf(asf::Asf::new(self.limits.index))
            } else if flv::is_one(bytes) {
                Source::Flv(flv::Flv::new(self.limits.index))
            } else if real::is_one(bytes) {
                Source::Real(real::Real::new(self.limits.index))
            } else if let Some(own) = plain::Plain::new(bytes, self.limits.index) {
                Source::Plain(own)
            } else if [&b"fLaC"[..], b"ID3", b"#!AMR"].iter().any(|own| bytes.starts_with(own)) {
                Source::Bare(bare::Bare::new(0, None, self.limits.index))
            } else if music::is_one(bytes) {
                Source::Music(music::Music::new(0, note::Notes::default(), self.limits.index))
            } else if bytes.starts_with(b"DKIF") {
                Source::Ivf(ivf::Frames::default())
            } else if !self.is_odd && bytes.len() < PACKETS {
                // (Packets can only be told by several of them.)
                self.is_odd = true;
                self.want(0, usize::MAX);
                return Ok(());
            } else {
                // (By so many, whatever was given: or what a file is would depend on that.)
                let own = bytes.get(..PACKETS).unwrap_or(bytes);
                self.is_odd = true;
                if let Some(own) = plain::Plain::new(own, self.limits.index) {
                    Source::Plain(own)
                } else if let Some(base) = mxf::begins(own) {
                    Source::Mxf(mxf::Mxf::new(base, self.limits.index))
                } else if dv::is_one(own) {
                    Source::Dv(dv::Dv::default())
                } else if let Some((form, at)) = packets::form(own) {
                    from = at;
                    bytes = bytes.get(usize::try_from(at).unwrap_or(0)..).unwrap_or_default();
                    Source::Packed(packed::Packed::new((form, at), self.length, self.limits.index))
                } else {
                    // (Frames of sound, or nothing that is known.)
                    Source::Bare(bare::Bare::new(0, None, self.limits.index))
                }
            };
        }
        let next = match &mut self.film.source {
            Source::Packed(own) => match &mut self.near {
                Some(near) => near.read(own, bytes, self.length, &mut self.film.tracks)?,
                None => own.read(bytes, self.length, &mut self.film.tracks)?,
            },
            // (All of the last is known from the beginning.)
            Source::None | Source::Pair(_) => None,
            Source::Mkv(own) => {
                let range = self.limits.range.max(LEAST_RANGE);
                own.read((from, bytes), self.length, range, &mut self.film.tracks)?
            }
            Source::Ogg(own) => {
                let range = self.limits.range.max(ogg::PAGE);
                own.read((from, bytes), self.length, range, &mut self.film.tracks)?
            }
            Source::Plain(own) => own.read((from, bytes), self.length, &mut self.film.tracks)?,
            Source::Bare(own) => {
                let next = own.read((from, bytes), self.length, &mut self.film.tracks)?;
                // (After a tag there may be another kind of file than those.)
                if let Some((at, notes)) = own.other() {
                    let own = music::Music::new(at, notes, self.limits.index);
                    self.film.source = Source::Music(own);
                }
                next
            }
            Source::Music(own) => own.read((from, bytes), self.length, &mut self.film.tracks)?,
            Source::Avi(own) => own.read((from, bytes), self.length, &mut self.film.tracks)?,
            Source::Mxf(own) => own.read((from, bytes), self.length, &mut self.film.tracks)?,
            Source::Asf(own) => own.read((from, bytes), self.length, &mut self.film.tracks)?,
            Source::Flv(own) => own.read((from, bytes), self.length, &mut self.film.tracks)?,
            Source::Real(own) => own.read((from, bytes), self.length, &mut self.film.tracks)?,
            Source::Dv(own) => {
                own.read(bytes, self.length, &mut self.film.tracks)?;
                None
            }
            Source::Ivf(own) => {
                own.read((from, bytes), self.length, self.limits.index, &mut self.film.tracks)?
            }
            Source::Mp4(own) => {
                own.read((from, bytes), self.length, self.limits, &mut self.film.tracks)?
            }
        };
        let Some((at, size)) = next else {
            self.film.whole = true;
            return Ok(());
        };
        // Fewer than were wanted: there are no more, whatever length was told.
        if distance(bytes, &[]) < self.wants.end.saturating_sub(from) {
            return Err(Error::Truncated);
        }
        self.want(at, size);
        Ok(())
    }

    fn want(&mut self, from: u64, size: usize) {
        let least = match &self.film.source {
            Source::Ogg(_) => ogg::PAGE,
            Source::Plain(_) | Source::Bare(_) | Source::Music(_) => bare::PIECE,
            Source::Avi(_) | Source::Asf(_) | Source::Flv(_) => avi::PIECE,
            Source::Mxf(_) => mxf::SET,
            Source::Real(_) => real::MOST,
            Source::None
            | Source::Ivf(_)
            | Source::Mp4(_)
            | Source::Packed(_)
            | Source::Dv(_)
            | Source::Pair(_)
            | Source::Mkv(_) => {
                if self.is_odd {
                    PACKETS
                } else {
                    LEAST_RANGE
                }
            }
        };
        let size = size.min(self.limits.range.max(least));
        let end = from.saturating_add(u64::try_from(size).unwrap_or(u64::MAX)).min(self.length);
        let wants = from..end;
        self.same = if wants == self.wants { self.same.saturating_add(1) } else { 0 };
        self.wants = wants;
    }
}

fn wide(own: usize) -> u64 {
    u64::try_from(own).unwrap_or(u64::MAX)
}

/// How far `rest`, which `bytes` ends in, is from their beginning.
fn distance(bytes: &[u8], rest: &[u8]) -> u64 {
    u64::try_from(bytes.len().saturating_sub(rest.len())).unwrap_or(u64::MAX)
}
