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
//! Sorenson Video 1, which films of `QuickTime` had from 1998 on; held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and all
//! work is known before it is done. [`Run`] gives any picture of a film, and decodes for it only what it is made of.

mod bits;
mod codes;
mod frame;
mod head;
#[cfg(test)]
mod made;
mod moved;
mod run;
mod tables;
#[cfg(test)]
mod tests;

pub use run::{Needs, Run, Said};
use std::fmt;

/// Units of work a picture, however small: the room for it.
const PICTURE_WORK: u64 = 5000;
/// Units of work for 16 by 16 samples of a plane, whatever is in them.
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
            Self::Truncated => f.write_str("the Sorenson picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported Sorenson film: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt Sorenson film: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} Sorenson picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the Sorenson picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the Sorenson picture"),
            Self::Stopped => f.write_str("the Sorenson picture is wanted no more"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded. `max_pixels` is for all frames that are held at once: a picture needs one
/// other.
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

/// The size of a picture. Samples are of 8 bits, and there is one of each colour for each square of 16 pixels (4:1:0, with half a sample too many at the
/// right and at the bottom where it does not come out even). They use all 256 values, as far as films show, with the colours of ITU-R BT.601.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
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
