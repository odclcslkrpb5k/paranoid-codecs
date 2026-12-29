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
//! VP9 video: a [`Run`] reads the headers of a film's samples, and gives any picture of it, in any order.
//!
//! A frame is first read (what its blocks are made of, and the numbers of how they differ from that) and then made. Later frames need what was
//! read of those before them (the probabilities that they learned) much more often than their samples: so a frame of which nobody needs those
//! is only read.
//!
//! Sections (§) are those of the VP9 Bitstream & Decoding Process Specification, version 0.7.

mod bands;
mod bits;
mod bools;
mod codes;
mod craft;
mod edges;
mod frame;
mod header;
mod inter;
mod intra;
mod make;
mod map;
mod parallel;
mod read;
mod rows;
mod run;
mod tables;
mod tile;
mod transform;
mod vectors;

pub use header::{Header, Segment, Told};
pub use run::{Needs, Run, Said};
use std::fmt;

/// Units of work a pixel of a frame whose samples are made. Of films it takes 6 nanoseconds in some, and in ones of noise 25 (2026-12-27).
const SAMPLE_WORK: u64 = 20;
/// The same of a frame that is read, whatever is in it: what its blocks are made of.
const READ_WORK: u64 = 4;
/// Of a frame however small: its probabilities, and what is learned of them, take some 30 microseconds.
const FRAME_WORK: u64 = 20_000;
/// Of a byte of what is stored: some 10 numbers may be in it.
const BYTE_WORK: u64 = 64;

/// Why a VP9 frame could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid VP9 frame this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid VP9 frame.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The work would pass [`Limits::max_work`]; what would is not begun.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
    /// It was told to stop.
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the VP9 data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported VP9 frame: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt VP9 frame: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} VP9 frame is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the VP9 frame needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the VP9 frame"),
            Self::Stopped => f.write_str("the VP9 frame was not wanted any longer"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    /// For all frames that are held at once: a picture needs up to four with itself.
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

impl Default for Limits {
    /// 2^16 a side (all that a header can say), 200 MP (Cartouche's default), and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 16, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// What a picture's planes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    /// Bits a sample: 8, 10 or 12.
    pub depth: u8,
    /// Colours have half the columns, and half the rows.
    pub halved: (bool, bool),
    /// The number for how colours are mixed, as ITU-T H.273 has them; 2 where nothing is said. Nothing else is said of colours here.
    pub matrix: u8,
    /// All numbers are used, and not only those in the middle.
    pub full: bool,
}

impl Format {
    /// Whether samples of one can be put in the place of those of another.
    fn is_like(self, other: Self) -> bool {
        (self.depth, self.halved) == (other.depth, other.halved)
    }

    /// How often columns and rows of a plane are halved.
    fn shifts(self, plane: usize) -> (u32, u32) {
        if plane > 0 { (self.halved.0.into(), self.halved.1.into()) } else { (0, 0) }
    }
}

/// The samples of a plane, a row after the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Samples {
    /// Of 8 bits.
    Narrow(Vec<u8>),
    /// Of as many as [`Format`] says, if they have more.
    Wide(Vec<u16>),
}

impl Samples {
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Narrow(own) => own.len(),
            Self::Wide(own) => own.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One plane of a picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub width: usize,
    pub height: usize,
    pub samples: Samples,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// How large it is to be shown, as the frame says; a file around it may say it better.
    pub render: (u32, u32),
    pub format: Format,
    /// How light it is, and then the two colours.
    pub planes: Vec<Layer>,
    /// Whether all of it was there, and all it was made of.
    pub complete: bool,
}

fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// One of a list, or nothing of its kind where there is none.
#[inline]
fn at<T: Copy + Default>(list: &[T], i: usize) -> T {
    list.get(i).copied().unwrap_or_default()
}

fn many<T: Clone>(len: usize, one: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    renew(&mut v, len, one)?;
    Ok(v)
}

/// The same in memory that is there.
fn renew<T: Clone>(v: &mut Vec<T>, len: usize, one: T) -> Result<(), Error> {
    v.clear();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, one);
    Ok(())
}

fn spend(work: &mut u64, limits: Limits, units: u64) -> Result<(), Error> {
    let spent = work.saturating_add(units);
    if spent > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = spent;
    Ok(())
}

fn bytes(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK)
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the VP9 data is truncated"),
            (Error::Unsupported("x"), "unsupported VP9 frame: x"),
            (Error::Corrupt("x"), "corrupt VP9 frame: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 VP9 frame is larger than the limits allow",
            ),
            (Error::WorkLimit, "the VP9 frame needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the VP9 frame"),
            (Error::Stopped, "the VP9 frame was not wanted any longer"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
