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
//! A decoder of MPEG-1 and MPEG-2 video, as of DVDs, broadcasts and many old files, held to the Paranoid standard
//! (docs/plan.md): no `unsafe`, no panics, every limit enforced and all work paid for before it is done.
//!
//! A [`Run`] is given the samples of a film and gives any of its pictures, decoding only what that one is made of: the planes
//! of how light it is and of two colours, as they are stored. What of it is damaged or not there is filled up from others, and
//! [`Picture::complete`] says so.
//!
//! Sections (§) and tables are those of ITU-T H.262 (02/2000), which also says what is different in MPEG-1 (D.9).

mod bits;
mod frame;
mod header;
mod motion;
mod parallel;
mod run;
mod slice;
mod tables;
mod transform;

pub use run::{Needs, Run, Said};
use std::fmt;

/// Units of work a macroblock, whatever is in it.
const BLOCK_WORK: u64 = 600;
/// And a byte of what is stored.
const BYTE_WORK: u64 = 12;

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
            Self::Truncated => f.write_str("the MPEG picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported MPEG film: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt MPEG film: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} MPEG picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the MPEG picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the MPEG picture"),
            Self::Stopped => f.write_str("the MPEG picture is wanted no more"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded. `max_pixels` is for all frames that are held at once: a picture needs up
/// to two others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond, for each sample and each picture.
    pub max_work: u64,
}

impl Default for Limits {
    /// The largest side there is, 200 MP, and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 14, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// How many samples of colour there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chroma {
    /// One for each square of four pixels (4:2:0).
    Quarter,
    /// One for each two in a row (4:2:2).
    Half,
    /// One for each (4:4:4).
    Full,
}

/// How samples are to be understood, as numbers of ITU-T H.273.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

/// What a film says of its pictures. Samples are of 8 bits, brightness from 16 to 235.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub chroma: Chroma,
    /// How wide a pixel is, and how high, if it says so.
    pub pixel: Option<(u32, u32)>,
    /// Frames a second, as a fraction.
    pub rate: Option<(u32, u32)>,
    pub colour: Option<Colour>,
    /// Samples of colour are above the first pixel of two in a row, where in MPEG-1 they are in the middle between them.
    pub is_mpeg2: bool,
    /// No picture has fields of two times.
    pub is_progressive: bool,
}

/// When the lines of a picture were taken, and are to be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    /// All at one time; or every other line half a frame later.
    pub is_progressive: bool,
    /// The first line is among those that come first.
    pub top_first: bool,
    /// The field that comes first is shown once more after the other (or, where [`Info::is_progressive`], all of the frame).
    pub repeats: bool,
}

/// One plane of a picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub width: usize,
    pub height: usize,
    /// A row after the other.
    pub samples: Vec<u8>,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub info: Info,
    pub motion: Motion,
    /// How light it is, and then the two colours.
    pub planes: [Layer; 3],
    /// Whether all of it was there, and all it was made of.
    pub complete: bool,
}

fn many<T: Clone>(len: usize, one: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, one);
    Ok(v)
}

fn spend(work: &mut u64, limits: Limits, units: u64) -> Result<(), Error> {
    let spent = work.saturating_add(units);
    if spent > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = spent;
    Ok(())
}
