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
//! VP8 video: a [`Run`] reads the headers of a film's samples, and gives any picture of it, in any order.
//!
//! Each square of 16 by 16 samples is guessed from those around it or from another frame, and what is left after the guess is added. Then the
//! edges between blocks are smoothed. All that one frame is read with is said in the headers of it and of those before it: so no frame is
//! touched that a picture is not made of.
//!
//! Numbers in parentheses are sections of RFC 6386.

mod bools;
mod frame;
mod header;
mod inter;
mod intra;
mod left;
mod make;
mod run;
mod smooth;
mod squares;
mod tables;

pub use header::{Header, Segments};
pub use run::{Needs, Run, Said};
use std::fmt;

/// Units of work a pixel of a frame whose samples are made.
const SAMPLE_WORK: u64 = 12;
/// The same of a frame of which only is read what part each square is of.
const READ_WORK: u64 = 1;
/// Of a frame however small.
const FRAME_WORK: u64 = 4_000;
/// Of a byte of what is stored: some 10 numbers may be in it.
const BYTE_WORK: u64 = 16;

/// Why a VP8 frame could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid VP8 frame this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid VP8 frame.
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
            Self::Truncated => f.write_str("the VP8 data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported VP8 frame: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt VP8 frame: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} VP8 frame is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the VP8 frame needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the VP8 frame"),
            Self::Stopped => f.write_str("the VP8 frame was not wanted any longer"),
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
    /// 2^14 a side (all that a header can say is less), 200 MP (Cartouche's default), and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 14, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// One plane of a picture: its samples of 8 bits, a row after the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub width: usize,
    pub height: usize,
    pub samples: Vec<u8>,
}

/// A decoded picture. (Colours always have half the columns and half the rows; and by RFC 6386 they are mixed as in ITU-R BT.601, with
/// numbers from 16 on.)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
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

fn bytes(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK)
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the VP8 data is truncated"),
            (Error::Unsupported("x"), "unsupported VP8 frame: x"),
            (Error::Corrupt("x"), "corrupt VP8 frame: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 VP8 frame is larger than the limits allow",
            ),
            (Error::WorkLimit, "the VP8 frame needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the VP8 frame"),
            (Error::Stopped, "the VP8 frame was not wanted any longer"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
