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
//! Theora video: a [`Run`] reads the first bits of a film's samples, and gives any picture of it, in any order.
//!
//! Each block of 8 by 8 samples stays as it was in the frame before, or is guessed from that, from the last frame that began anew, or from
//! nothing, and what is left after the guess is added. Then the edges between blocks are smoothed.
//!
//! Numbers in parentheses are sections of the Theora specification (Xiph.Org, March 2017).

mod bits;
mod frame;
mod layout;
mod make;
mod read;
mod run;
mod setup;
mod turn;

pub use run::{Needs, Run, Said};
pub use setup::Head;
use std::fmt;

/// Units of work a pixel of a frame whose samples are made.
const SAMPLE_WORK: u64 = 8;
/// Of a frame however small.
const FRAME_WORK: u64 = 4_000;
/// Of a byte of what is stored: some 10 numbers may be in it.
const BYTE_WORK: u64 = 16;

/// Why a Theora frame could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid Theora frame this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid Theora frame.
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
            Self::Truncated => f.write_str("the Theora data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported Theora frame: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt Theora frame: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} Theora frame is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the Theora frame needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the Theora frame"),
            Self::Stopped => f.write_str("the Theora frame was not wanted any longer"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    /// For all frames that are held at once: a picture needs up to three with itself.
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

/// A decoded picture: what [`Head`] says is to be shown, the highest row first. (Colours are mixed as in ITU-R BT.601, with numbers from 16 on.)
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

/// The lower 16 bits, as the format has it where a number is too large.
#[inline]
fn low(own: i32) -> i16 {
    let [_, _, high, low] = own.to_be_bytes();
    i16::from_be_bytes([high, low])
}

fn many<T: Clone>(len: usize, one: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, one);
    Ok(v)
}

/// A frame that was planned for is not there: of no film that is read as it should be.
const MISSING: Error = Error::Corrupt("a frame that is not there");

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
            (Error::Truncated, "the Theora data is truncated"),
            (Error::Unsupported("x"), "unsupported Theora frame: x"),
            (Error::Corrupt("x"), "corrupt Theora frame: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 Theora frame is larger than the limits allow",
            ),
            (Error::WorkLimit, "the Theora frame needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the Theora frame"),
            (Error::Stopped, "the Theora frame was not wanted any longer"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
