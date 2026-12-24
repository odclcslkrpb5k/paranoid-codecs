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
//! A decoder of Photoshop's files (PSD, and PSB for large ones) held to the Paranoid standard (docs/plan.md): no
//! `unsafe`, no panics, every limit enforced and all work paid for before it is done.
//!
//! What it gives is the picture of all layers together, which Photoshop puts at the end of a file for others to
//! show. The layers themselves are not read. [`probe`] says what the file is, [`decode`] gives the picture in grey
//! or RGB, 8 bits, with alpha if it may be seen through. A file cut short is given as far as it goes, and
//! [`Image::complete`] says so.

mod colour;
mod parts;

pub use paranoid_pixels::{Channels, Raster, Size};
use parts::Parts;
use std::fmt;

/// Units of work a sample of a plane, a pixel made of them, a row's length, and a byte of the file read.
const SAMPLE_WORK: u64 = 3;
const PIXEL_WORK: u64 = 12;
const ROW_WORK: u64 = 32;
const BYTE_WORK: u64 = 3;

/// Why a Photoshop file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid Photoshop file this decoder does not handle.
    Unsupported(&'static str),
    /// It was saved without the picture of all its layers together ([`thumbnail`] may have a small one).
    NoPicture,
    /// Not a valid Photoshop file.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The work would pass [`Limits::max_work`]; refused before it began.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the Photoshop file data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported Photoshop file: {what}"),
            Self::NoPicture => {
                f.write_str("the Photoshop file has no picture of its layers together")
            }
            Self::Corrupt(what) => write!(f, "corrupt Photoshop file: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} Photoshop file is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the Photoshop file needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the Photoshop file"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

impl Default for Limits {
    /// 300 000 a side, the most of a PSB; 200 MP (Cartouche's default); and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 300_000, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// How a file has its colours.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Black and white.
    Bitmap,
    Grey,
    /// Numbers of colours in a palette.
    Indexed,
    Rgb,
    Cmyk,
    /// Inks of any kind, each by itself.
    Multichannel,
    /// Grey, to be printed in several inks.
    Duotone,
    Lab,
}

/// What a file says of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub mode: Mode,
    /// Bits a sample: 1, 8, 16 or 32.
    pub depth: u8,
    /// Whether it may be seen through.
    pub alpha: bool,
    /// Whether the picture of all layers is there: [`decode`] gives [`Error::NoPicture`] otherwise.
    pub picture: bool,
    pub icc: Option<Vec<u8>>,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there and right.
    pub complete: bool,
}

impl Limits {
    fn allow(self, (width, height): (u32, u32)) -> Result<Size, Error> {
        let size = Size::new(width, height).ok_or(Error::Corrupt("a picture of no pixels"))?;
        if width.max(height) > self.max_side || size.pixels() > self.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(size)
    }
}

/// What the file says of itself.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let parts = Parts::read(data)?;
    limits.allow(parts.size)?;
    let mut icc = None;
    if let Some(own) = parts.icc {
        let mut profile = Vec::new();
        profile.try_reserve_exact(own.len()).map_err(|_e| Error::OutOfMemory)?;
        profile.extend_from_slice(own);
        icc = Some(profile);
    }
    let (width, height) = parts.size;
    let (mode, depth, picture) = (parts.mode, parts.depth, parts.picture);
    Ok(Info { width, height, mode, depth, alpha: parts.sees_through(), picture, icc })
}

/// The small picture for lists of files, a JPEG, if there is one.
#[must_use]
pub fn thumbnail(data: &[u8]) -> Option<&[u8]> {
    Parts::read(data).ok()?.thumbnail
}

/// The picture.
///
/// # Errors
/// As [`Error`] says.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, limits, &mut 0)
}

/// [`decode`], which also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Image, Error> {
    *work = 0;
    let parts = Parts::read(data)?;
    let size = limits.allow(parts.size)?;
    if !parts.picture {
        return Err(Error::NoPicture);
    }
    let colours = parts.colours();
    let planes = colours.saturating_add(usize::from(parts.sees_through()));
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    let each = count(planes).saturating_mul(SAMPLE_WORK).saturating_add(PIXEL_WORK);
    let rows =
        u64::from(size.height()).saturating_mul(count(parts.channels)).saturating_mul(ROW_WORK);
    let cost = size.pixels().saturating_mul(each).saturating_add(rows);
    let cost = cost.saturating_add(count(parts.data.len()).saturating_mul(BYTE_WORK));
    // (Done by now; they are some thousands at most.)
    let cost = cost.saturating_add(parts.steps.saturating_mul(ROW_WORK));
    if cost > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = cost;
    let (samples, complete) = parts.planes(planes, colours)?;
    let (channels, samples) = colour::picture(&parts, samples, planes)?;
    let raster = Raster::new(size, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}
