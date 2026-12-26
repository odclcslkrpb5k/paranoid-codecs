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

mod ivf;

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

/// What a film may cost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes wanted at once; at least [`LEAST_RANGE`], whatever is said here.
    pub range: usize,
    /// The most bytes of memory that the index takes.
    pub index: usize,
}

/// The least that is wanted at once where there is so much: what the kind of file is told by.
pub const LEAST_RANGE: usize = 64;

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
#[non_exhaustive]
pub struct Track {
    pub kind: Kind,
    /// The codec as the file names it (`AV01`), known here or not.
    pub codec: [u8; 4],
    /// The width and height of pictures as the file has them, which a codec's own headers may contradict.
    pub size: (u32, u32),
    /// A second is so many units of time, over so many: `(24000, 1001)` for 24000 / 1001 a second. Neither is 0.
    pub second: (u32, u32),
}

/// What is decoded at once: a picture, or some sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Sample {
    /// Where it begins in the file, and its bytes: all lie within the length that [`Reader::new`] was told.
    pub at: u64,
    pub size: u32,
    /// When it is shown, in the track's units.
    pub shown: i64,
    /// Until when: `None` where that is not known, as of the last one that was read.
    pub until: Option<i64>,
    /// Whether decoding can begin with it: `None` where the file does not say.
    pub begins: Option<bool>,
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
    frames: ivf::Frames,
}

impl Film {
    /// Its tracks: none until they are known.
    #[must_use]
    pub fn tracks(&self) -> &[Track] {
        &self.tracks
    }

    /// Whether all is read that will be: no more samples come. (After an error too: there are none past it.)
    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.whole
    }

    /// How many samples of a track are known.
    #[must_use]
    pub fn count(&self, track: usize) -> usize {
        if track < self.tracks.len() { self.frames.count() } else { 0 }
    }

    /// The sample of this number, in the order of decoding.
    #[must_use]
    pub fn sample(&self, track: usize, number: usize) -> Option<Sample> {
        self.tracks.get(track).and_then(|_| self.frames.sample(number))
    }

    /// The sample that is shown at this time: the last one that begins by then. (Past the end, that is the last.)
    #[must_use]
    pub fn at(&self, track: usize, time: i64) -> Shown {
        if track < self.tracks.len() {
            self.frames.at(time, self.whole)
        } else if self.tracks.is_empty() && !self.whole {
            Shown::NotYet
        } else {
            Shown::Nothing
        }
    }
}

/// Reads a film's index, from bytes that it is given.
#[derive(Debug)]
pub struct Reader {
    length: u64,
    limits: Limits,
    film: Film,
    wants: Range<u64>,
}

impl Reader {
    /// Of a file so many bytes long.
    #[must_use]
    pub fn new(length: u64, limits: Limits) -> Self {
        let film = Film { whole: length == 0, ..Film::default() };
        let mut reader = Self { length, limits, film, wants: 0..0 };
        reader.want(0, LEAST_RANGE);
        reader
    }

    /// Which bytes of the file it wants next: never none, and none past the file's end. `None` if it is done.
    #[must_use]
    pub fn wants(&self) -> Option<Range<u64>> {
        (!self.film.whole).then(|| self.wants.clone())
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
        self.film.whole |= result.is_err();
        result
    }

    fn read(&mut self, bytes: &[u8]) -> Result<(), Error> {
        let from = self.wants.start;
        let mut rest = bytes;
        if self.film.tracks.is_empty() {
            let (track, after) = ivf::header(bytes)?;
            self.film.tracks.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
            self.film.tracks.push(track);
            rest = after;
        }
        let begins = from.saturating_add(distance(bytes, rest));
        let next = self.film.frames.read((begins, rest), self.length, self.limits.index)?;
        if next >= self.length {
            self.film.whole = true;
            return Ok(());
        }
        // Fewer than were wanted: there are no more, whatever length was told.
        if next == from {
            return Err(Error::Truncated);
        }
        self.want(next, ivf::FRAME);
        Ok(())
    }

    fn want(&mut self, from: u64, size: usize) {
        let size = size.min(self.limits.range.max(LEAST_RANGE));
        let end = from.saturating_add(u64::try_from(size).unwrap_or(u64::MAX)).min(self.length);
        self.wants = from..end;
    }
}

/// How far `rest`, which `bytes` ends in, is from their beginning.
fn distance(bytes: &[u8], rest: &[u8]) -> u64 {
    u64::try_from(bytes.len().saturating_sub(rest.len())).unwrap_or(u64::MAX)
}
