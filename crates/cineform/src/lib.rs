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
//! `CineForm` (`CFHD`, near SMPTE ST 2073, VC-5), the video of `GoPro`'s programs and of many who edit films: light and two colours of 8 and 10 bits; red,
//! green and blue, with and without alpha, and what a camera's sensor sees, of 12 bits; pictures alone and in pairs, of whole lines and of fields. Held
//! to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and all work is known before it is done. Any picture can be had at once.

mod codes;
mod frame;
mod header;
#[cfg(test)]
mod made;
mod parallel;
mod tables;
mod unfold;

use header::Header;
use std::fmt;
use std::sync::atomic::AtomicBool;

/// Units of work a pixel of each channel, whatever is in it.
const PIXEL_WORK: u64 = 12;
/// And a byte of what is stored.
const BYTE_WORK: u64 = 20;

/// Why a picture could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside a header.
    Truncated,
    /// A valid film this decoder does not handle.
    Unsupported(&'static str),
    /// This sample has no picture of its own: it is the second of two that came together in the one before, whose second is
    /// to be shown for it ([`Info::pictures`]).
    Second,
    /// Not valid.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The work would pass [`Limits::max_work`]; what would is not begun.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
    /// Whoever asked for the picture said that it is wanted no more.
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the CineForm picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported CineForm film: {what}"),
            Self::Second => f.write_str("the CineForm picture came with the one before it"),
            Self::Corrupt(what) => write!(f, "corrupt CineForm film: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} CineForm picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the CineForm picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the CineForm picture"),
            Self::Stopped => f.write_str("the CineForm picture is wanted no more"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded, for each picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// In units of about a nanosecond.
    pub max_work: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_side: 16384, max_pixels: 1 << 27, max_work: 20_000_000_000 }
    }
}

/// How samples are to be understood, as numbers of ITU-T H.273.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    pub matrix: u8,
    /// Black is 0 and white all ones, and not 16 and 235 of 255.
    pub is_full: bool,
}

/// What the planes of a picture are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Light, blue less that, and red less that, of which colours have half as many samples in a line (4:2:2).
    Half,
    /// Red, green and blue.
    Rgb,
    /// Red, green, blue, and how opaque it is.
    Rgba,
    /// What a camera's sensor saw: of each four pixels the red one, the green one beside it, the green one below it, and the blue one, each a plane of
    /// half the width and height. Which pixel is where differs from camera to camera.
    Sensor,
}

/// What a sample says of its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub kind: Kind,
    /// Bits of a sample: 10 or 12. (Films of 8 bits have 10 here: there are two more that the transform back can tell.)
    pub depth: u32,
    /// How many pictures are in the sample: 1, or 2, of which the second is for the sample after it, which has none ([`Error::Second`]).
    pub pictures: u32,
    /// All lines are of one time; or every other line is of half a picture later, or earlier: a film does not say which.
    pub is_progressive: bool,
    pub colour: Colour,
}

/// One plane of a picture, line after line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub samples: Vec<u16>,
}

impl Plane {
    /// The same memory for a plane of this size, if it is enough; what is in it means nothing.
    fn again(self, width: usize, height: usize) -> Result<Self, Error> {
        let Self { mut samples, .. } = self;
        let count = width.saturating_mul(height);
        if samples.capacity() < count {
            // (Not a copy of what was there.)
            samples = Vec::new();
            samples.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        }
        samples.resize(count, 0);
        Ok(Self { width, height, samples })
    }
}

/// A picture, as it is stored: nothing is turned into other colours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub info: Info,
    /// As many as [`Info::kind`] has; what is left is empty.
    pub planes: [Plane; 4],
    /// All of it was there and could be read.
    pub complete: bool,
}

/// Memory that is used again for the next picture.
#[derive(Clone, Debug, Default)]
pub struct Room {
    bands: Vec<i16>,
    levels: Vec<i16>,
    planes: [Plane; 4],
}

impl Room {
    /// Takes the memory of a picture that is wanted no more.
    pub fn take(&mut self, picture: Picture) {
        self.planes = picture.planes;
    }
}

/// How much work a picture is.
fn cost(header: &Header<'_>, sample: &[u8]) -> u64 {
    let wide = |own: usize| u64::try_from(own).unwrap_or(u64::MAX);
    let pixels = header.channels.iter().fold(0u64, |all, own| {
        all.saturating_add(wide(own.width).saturating_mul(wide(own.height)).saturating_mul(64))
    });
    pixels.saturating_mul(PIXEL_WORK).saturating_add(wide(sample.len()).saturating_mul(BYTE_WORK))
}

/// Decodes pictures.
#[derive(Clone, Copy, Debug)]
pub struct Decoder {
    limits: Limits,
    threads: usize,
}

impl Decoder {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self { limits, threads: 1 }
    }

    /// On up to `threads` threads, that of the caller among them.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self { threads: threads.get(), ..self }
    }

    /// What a sample of a film says of its picture.
    ///
    /// # Errors
    /// Why it cannot be decoded.
    pub fn info(&self, sample: &[u8]) -> Result<Info, Error> {
        let header = Header::read(sample)?;
        header.check(self.limits)?;
        Ok(header.info)
    }

    /// The work that a picture of a sample is, as [`Limits::max_work`] counts it: known from its size and the length of its data.
    ///
    /// # Errors
    /// Why it cannot be decoded, for what its header says.
    pub fn work(&self, sample: &[u8]) -> Result<u64, Error> {
        let header = Header::read(sample)?;
        header.check(self.limits)?;
        Ok(cost(&header, sample))
    }

    /// A picture of a sample: of two that are together the first if `which` is 0, and else the second. `stop` may be set by another thread: it is heard
    /// within a band, or a few lines.
    ///
    /// # Errors
    /// Why there is none. Of what is damaged as much is read as there is, and [`Picture::complete`] is false.
    pub fn picture(
        &self,
        sample: &[u8],
        which: usize,
        stop: &AtomicBool,
    ) -> Result<Picture, Error> {
        self.picture_in(sample, which, stop, &mut Room::default())
    }

    /// [`Self::picture`], in memory that was used before. What was in it makes no difference.
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn picture_in(
        &self,
        sample: &[u8],
        which: usize,
        stop: &AtomicBool,
        room: &mut Room,
    ) -> Result<Picture, Error> {
        let header = Header::read(sample)?;
        header.check(self.limits)?;
        if cost(&header, sample) > self.limits.max_work {
            return Err(Error::WorkLimit);
        }
        let (planes, complete) = frame::make(&header, which, (self.threads, stop), room)?;
        Ok(Picture { info: header.info, planes, complete })
    }
}
