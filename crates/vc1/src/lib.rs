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
//! VC-1 video (SMPTE ST 421), as WMV films and early Blu-ray discs have it; held to the Paranoid standard (docs/plan.md): no
//! `unsafe`, no panics, and all work is known before it is done. [`Run`] gives any picture of a film, and decodes for it only what it
//! is made of. [`older`] has the formats that Microsoft had before it.

mod bits;
mod blocks;
mod fields;
mod frame;
mod header;
mod lines;
#[cfg(test)]
mod made;
mod mixed;
mod motion;
pub mod older;
mod planes;
mod run;
mod tables;
mod turn;

pub use run::{Needs, Run, Said};
use std::fmt;

/// Units of work a macroblock, whatever is in it: measured (`tests/meter.rs`), so that a unit is at most some 3 ns.
const BLOCK_WORK: u64 = 800;
/// And one of a picture of two fields: each is made on its own, or a macroblock can have four motions of 8 lines each way, whose lines lie
/// apart. Measured too.
const FIELDS_WORK: u64 = 1500;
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
            Self::Truncated => f.write_str("the VC-1 picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported VC-1 film: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt VC-1 film: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} VC-1 picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the VC-1 picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the VC-1 picture"),
            Self::Stopped => f.write_str("the VC-1 picture is wanted no more"),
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

/// How samples are to be understood, as numbers of ITU-T H.273.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
    /// Brightness goes from 0 to 255, and not from 16 to 235.
    pub is_full: bool,
}

/// What a film says of its pictures. Samples are of 8 bits, and there is one of each colour for each square of four pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// How wide a pixel is, and how high, if it says so.
    pub pixel: Option<(u32, u32)>,
    /// Pictures a second, as a fraction, if it says so.
    pub rate: Option<(u32, u32)>,
    pub colour: Option<Colour>,
    /// No picture has fields of two times.
    pub is_progressive: bool,
}

/// When the lines of a picture were taken, and are to be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Motion {
    /// All at one time; or every other line half a picture later.
    pub is_progressive: bool,
    /// The first line is among those that come first.
    pub top_first: bool,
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
    /// How light it is, and then the two colours. A film of the main profile can store some pictures half as wide as it is, or half as high, or
    /// both: these are to be stretched to the size of [`Info`].
    pub planes: [Layer; 3],
    /// Whether all of it was there, and all it was made of.
    pub complete: bool,
}

/// Whether pictures are as the standard has them also where `FFmpeg` differs from it: always, but in tests that compare with that.
#[cfg(not(test))]
const fn is_strict() -> bool {
    true
}
#[cfg(test)]
fn is_strict() -> bool {
    made::IS_STRICT.get()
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
