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
//! Apple `ProRes` (SMPTE RDD 36), the video that cameras record and editors work with: all kinds of it, 4:2:2 and 4:4:4, with alpha, of whole
//! pictures and of fields. Held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and all work is known before it is done.
//! Each picture stands for itself, so any can be had at once.

mod frame;
mod header;
mod parallel;
mod slice;

use header::Header;
use std::fmt;
use std::sync::atomic::AtomicBool;

/// Units of work a macroblock, whatever is in it.
const BLOCK_WORK: u64 = 1000;
/// And a byte of what is stored.
const BYTE_WORK: u64 = 20;

/// Why a picture could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside a header.
    Truncated,
    /// A valid film this decoder does not handle.
    Unsupported(&'static str),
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
            Self::Truncated => f.write_str("the ProRes picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported ProRes film: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt ProRes film: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} ProRes picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the ProRes picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the ProRes picture"),
            Self::Stopped => f.write_str("the ProRes picture is wanted no more"),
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

/// How samples are to be understood, as numbers of ITU-T H.273; 0 and 2 for what is not said. Brightness goes from 16 to 235, times 4 or 16.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

/// What a picture says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// There is a sample of each colour for each pixel (4:4:4), and not one for two that are side by side (4:2:2).
    pub is_full: bool,
    /// Bits of a sample: 10, or 12 if [`Self::is_full`].
    pub depth: u32,
    /// Bits of a sample of alpha, 8 or 16, if there is any.
    pub alpha_depth: Option<u32>,
    /// All lines are of one time; or every other line is of half a picture later.
    pub is_progressive: bool,
    /// The first line is among those that come first.
    pub top_first: bool,
    /// How wide a pixel is, and how high, if it says so.
    pub pixel: Option<(u32, u32)>,
    /// Pictures a second, as a fraction, if it says so.
    pub rate: Option<(u32, u32)>,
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
    /// Brightness, blue less that, and red less that.
    pub planes: [Plane; 3],
    /// How opaque each pixel is, of [`Info::alpha_depth`] bits.
    pub alpha: Option<Plane>,
    /// All of it was there and could be read.
    pub complete: bool,
}

fn cost(header: &Header, sample: &[u8]) -> u64 {
    let side = |own: u16| u64::from(own.div_ceil(16));
    let bytes = u64::try_from(sample.len()).unwrap_or(u64::MAX);
    let blocks = side(header.size.0).saturating_mul(side(header.size.1).saturating_add(1));
    blocks.saturating_mul(BLOCK_WORK).saturating_add(bytes.saturating_mul(BYTE_WORK))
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

    /// What a sample of a film says of its picture: read out of its first bytes, 160 at the most.
    ///
    /// # Errors
    /// Why it cannot be decoded.
    pub fn info(&self, sample: &[u8]) -> Result<Info, Error> {
        let (header, _) = Header::read(sample)?;
        header.check(self.limits)?;
        Ok(header.info())
    }

    /// The work that the picture of a sample is, as [`Limits::max_work`] counts it: known from its size and the length of its data.
    ///
    /// # Errors
    /// Why it cannot be decoded, for what its header says.
    pub fn work(&self, sample: &[u8]) -> Result<u64, Error> {
        let (header, _) = Header::read(sample)?;
        header.check(self.limits)?;
        Ok(cost(&header, sample))
    }

    /// The picture of a sample. `stop` may be set by another thread: it is heard within a row of macroblocks.
    ///
    /// # Errors
    /// Why there is none. What of it is damaged is left out, and [`Picture::complete`] is false.
    pub fn picture(&self, sample: &[u8], stop: &AtomicBool) -> Result<Picture, Error> {
        self.picture_in(sample, stop, None)
    }

    /// [`Self::picture`], in the memory of one that is wanted no more. What was in it makes no difference; that memory need not be asked of the
    /// system for each picture saves some milliseconds of a large one.
    ///
    /// # Errors
    /// As [`Self::picture`]; the memory is given back then.
    pub fn picture_in(
        &self,
        sample: &[u8],
        stop: &AtomicBool,
        room: Option<Picture>,
    ) -> Result<Picture, Error> {
        let (header, data) = Header::read(sample)?;
        header.check(self.limits)?;
        let work = cost(&header, sample);
        if work > self.limits.max_work {
            return Err(Error::WorkLimit);
        }
        let room = room.map_or_else(frame::Room::default, |own| frame::Room {
            planes: own.planes,
            alpha: own.alpha,
        });
        let made = frame::make(&header, (data, room), self.threads, stop)?;
        Ok(Picture {
            info: header.info(),
            planes: made.planes,
            alpha: made.alpha,
            complete: made.is_whole,
        })
    }
}
