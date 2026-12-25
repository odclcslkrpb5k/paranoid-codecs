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
//! A decoder of GIMP's files (XCF) held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every
//! limit enforced and all work paid for before it is done.
//!
//! Such a file has no picture of its layers together, so they are put together here as GIMP does it: groups,
//! masks, opacity, and its modes, the old ones too, each in the space it is meant for. [`probe`] says what a file
//! is, [`decode`] gives the picture, RGBA, 8 bits. What of it cannot be read is left out, and
//! [`Image::missing`] says so; as it does, by another name, when a layer has an effect on it, which is not done here.

mod blend;
mod curve;
mod file;
mod missing;
mod paint;
mod parallel;
mod profile;
mod tiles;

use file::Document;
pub use missing::Missing;
pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;

/// Units of work a pixel of the picture, whatever is on it.
const PIXEL_WORK: u64 = 6;

/// Why an XCF could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid XCF this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid XCF.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The work would pass [`Limits::max_work`]; what would is not begun.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the XCF data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported XCF: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt XCF: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} XCF is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the XCF needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the XCF"),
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
    /// 2^24 a side, 200 MP (Cartouche's default), and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 24, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// What a file says of itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// Groups and those that are hidden among them.
    pub layers: usize,
    /// Bits a sample: 8, 16, 32 or 64.
    pub depth: u8,
    /// The profile that goes with what [`decode`] gives: the file's own; if the file stores light, with sRGB's curve in
    /// place of its own, as the picture has.
    pub icc: Option<Vec<u8>>,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// What of it is not as GIMP shows it, and why; nothing if all is.
    pub missing: Missing,
}

/// Work done, and the most there may be.
#[derive(Clone, Copy)]
pub(crate) struct Meter {
    pub(crate) spent: u64,
    pub(crate) max: u64,
}

impl Meter {
    pub(crate) fn spend(&mut self, units: u64) -> Result<(), Error> {
        let spent = self.spent.saturating_add(units);
        if spent > self.max {
            return Err(Error::WorkLimit);
        }
        self.spent = spent;
        Ok(())
    }

    pub(crate) fn each(&mut self, count: usize, units: u64) -> Result<(), Error> {
        self.spend(u64::try_from(count).unwrap_or(u64::MAX).saturating_mul(units))
    }
}

pub(crate) fn push<T>(v: &mut Vec<T>, item: T) -> Result<(), Error> {
    v.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    v.push(item);
    Ok(())
}

/// So many of one thing.
pub(crate) fn many<T: Copy>(len: usize, one: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, one);
    Ok(v)
}

fn allow(limits: Limits, (width, height): (u32, u32)) -> Result<Size, Error> {
    let size = Size::new(width, height).ok_or(Error::Corrupt("a picture of no pixels"))?;
    if width.max(height) > limits.max_side || size.pixels() > limits.max_pixels {
        return Err(Error::TooLarge { width, height });
    }
    Ok(size)
}

/// What the file says of itself.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let document = Document::read(data, &mut meter)?;
    allow(limits, document.size)?;
    let mut icc = None;
    if let Some(own) = document.icc {
        icc = Some(if document.seen {
            let mut profile = Vec::new();
            profile.try_reserve_exact(own.len()).map_err(|_e| Error::OutOfMemory)?;
            profile.extend_from_slice(own);
            profile
        } else {
            profile::curved(own)?
        });
    }
    let (width, height) = document.size;
    let depth = u8::try_from(document.number.bytes().saturating_mul(8)).unwrap_or(0);
    Ok(Info { width, height, layers: document.layers.len(), depth, icc })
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
    metered(data, limits, work, 1)
}

/// [`decode_metered`] on up to `threads` threads (the `threads` feature), each of which makes bands of the picture. The
/// picture, what is missing, the error and the work are what one thread gives; so they are if there is no room for threads.
///
/// `max_work` is of all threads together, as on one; a file over the limit may have cost up to `threads` times as much
/// before that is known.
///
/// # Errors
/// As [`decode`].
#[cfg(feature = "threads")]
pub fn decode_metered_threads(
    data: &[u8],
    limits: Limits,
    work: &mut u64,
    threads: std::num::NonZeroUsize,
) -> Result<Image, Error> {
    metered(data, limits, work, threads.get())
}

fn metered(data: &[u8], limits: Limits, work: &mut u64, threads: usize) -> Result<Image, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let result = picture(data, limits, &mut meter, threads);
    *work = meter.spent;
    result
}

fn picture(data: &[u8], limits: Limits, meter: &mut Meter, threads: usize) -> Result<Image, Error> {
    let document = Document::read(data, meter)?;
    let size = allow(limits, document.size)?;
    meter.spend(size.pixels().saturating_mul(PIXEL_WORK))?;
    let (samples, missing) = paint::picture(&document, meter, threads)?;
    let raster = Raster::new(size, Channels::RGBA, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, missing })
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the XCF data is truncated"),
            (Error::Unsupported("x"), "unsupported XCF: x"),
            (Error::Corrupt("x"), "corrupt XCF: x"),
            (Error::TooLarge { width: 7, height: 8 }, "a 7×8 XCF is larger than the limits allow"),
            (Error::WorkLimit, "the XCF needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the XCF"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
