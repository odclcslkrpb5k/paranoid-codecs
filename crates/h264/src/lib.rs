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
//! A decoder of H.264 video, as of most films on discs, from cameras and the net, held to the Paranoid standard (docs/plan.md): no
//! `unsafe`, no panics, every limit enforced and all work paid for before it is done.
//!
//! A [`Run`] is given the samples of a film and gives any of its pictures, decoding only what that one is made of. Sections (§) and
//! tables are those of ITU-T H.264 (08/2021).

mod between;
mod bits;
mod bytes;
mod cabac;
mod coded;
mod codes;
mod crew;
mod direct;
mod edges;
mod frame;
mod grid;
mod groups;
mod header;
mod heads;
mod inside;
mod make;
mod order;
mod parallel;
mod picture;
mod rows;
mod run;
mod sets;
mod slice;
mod still;
mod tables;
#[cfg(test)]
mod tests;
mod transform;
mod vectors;

pub use coded::{Coded, CodedSlice, Kept, Reference};
pub use header::{Balance, Kind, Lines, Slice, Smoothing, Weight};
pub use heads::{Head, Heads, Unit, cut};
pub use run::{Needs, Run, Said};
pub use sets::{Order, Parameters, Sequence, Weights};
use std::fmt;
pub use still::{Row, Still};

/// Units of work a macroblock, whatever is in it; and a byte of what is stored. Both were measured (`tests/meter.rs`): so that films
/// that are as dense as can be come to less than 4 nanoseconds a unit.
const BLOCK_WORK: u64 = 1250;
/// See [`BLOCK_WORK`].
const BYTE_WORK: u64 = 25;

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
            Self::Truncated => f.write_str("the H.264 picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported H.264 film: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt H.264 film: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} H.264 picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the H.264 picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the H.264 picture"),
            Self::Stopped => f.write_str("the H.264 picture is wanted no more"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded. `max_pixels` is for all frames that are held at once: a picture can
/// need up to 16 others.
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

/// What is known of a picture before it is decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// Of the part that is to be seen.
    pub width: u32,
    pub height: u32,
    /// How samples of colour are stored: 0 none, 1 for each four pixels, 2 for each two, 3 for each.
    pub chroma: u8,
    /// Bits of a sample, of brightness and colour.
    pub depths: [u8; 2],
    /// How wide a pixel is, and how high, if it says so.
    pub pixel: Option<(u32, u32)>,
    /// Frames a second, as a fraction, if it says so.
    pub rate: Option<(u32, u32)>,
    pub colour: Option<Colour>,
    pub is_full_range: bool,
    /// See [`Sequence::chroma_place`].
    pub chroma_place: u8,
}

/// The samples of a plane, a row after the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Samples {
    /// Of 8 bits.
    Narrow(Vec<u8>),
    /// Of as many as [`Info::depths`] says, if one of them is more than 8.
    Wide(Vec<u16>),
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
    pub info: Info,
    /// How light it is, and then the two colours, unless there are none.
    pub planes: Vec<Layer>,
    /// Which lines were taken first, if its lines are of two times: `Upper` or `Lower`. `None` if all are of one.
    pub fields: Option<Lines>,
    /// Whether all of it was there, and all it was made of.
    pub complete: bool,
}

/// How samples are to be understood, as numbers of ITU-T H.273.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
}

fn many<T: Clone>(len: usize, one: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, one);
    Ok(v)
}

/// The column and row of a place, in rows of so many.
#[inline]
fn split(at: usize, across: usize) -> (usize, usize) {
    (at.checked_rem(across).unwrap_or(0), at.checked_div(across).unwrap_or(0))
}

fn spend(work: &mut u64, limits: Limits, units: u64) -> Result<(), Error> {
    let spent = work.saturating_add(units);
    if spent > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = spent;
    Ok(())
}
