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
//! A decoder of `OpenEXR` pictures held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every
//! limit enforced and all work paid for before it is done.
//!
//! They hold light, which may be brighter than white, and any number of parts and channels. [`decode`] gives a
//! picture to show, 8 bits, and [`decode_light`] the light itself; alpha is not mixed with it, as it is in
//! files. [`probe`] says how large it is. What is damaged or not there is clear, or black, and the rest is shown.

mod b44;
mod dwa;
mod half;
mod head;
mod paint;
mod piz;
mod unpack;

use head::Document;
use paint::Picture;
use paranoid_pixels::Shade;
pub use paranoid_pixels::{Channels, Light, Look, Raster, Size};
use std::fmt;

/// Why an `OpenEXR` picture could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid `OpenEXR` picture this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid `OpenEXR` picture.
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
            Self::Truncated => f.write_str("the OpenEXR picture data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported OpenEXR picture: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt OpenEXR picture: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} OpenEXR picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the OpenEXR picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the OpenEXR picture"),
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// How large the picture shown is.
    pub width: u32,
    pub height: u32,
    pub alpha: bool,
    /// How many parts the file has.
    pub parts: usize,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there.
    pub complete: bool,
}

/// Work done, and the most there may be.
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

/// What the file says of itself.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let document = Document::read(data, &mut meter)?;
    let picture = Picture::choose(&document, limits, &mut meter)?;
    let (width, height) = (picture.size.width(), picture.size.height());
    Ok(Info { width, height, alpha: picture.alpha(), parts: document.parts.len() })
}

/// The picture to show, where what is brighter than white is white.
///
/// # Errors
/// As [`Error`] says.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, Look::default(), limits, &mut 0)
}

/// The picture to show, made brighter, darker or softer; and how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(
    data: &[u8],
    look: Look,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let shade = Shade::new(look);
    let found = read(data, limits, &mut meter, |[r, g, b, a]: [f32; 4]| {
        let [r, g, b] = shade.colour([r, g, b]);
        [r, g, b, Shade::alpha(a)]
    });
    *work = meter.spent;
    let (size, channels, samples, complete) = found?;
    let raster = Raster::new(size, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}

/// The light: red, green and blue, and alpha if there is any; and whether all of it was there.
///
/// # Errors
/// As [`decode`].
pub fn decode_light(data: &[u8], limits: Limits) -> Result<(Light, bool), Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let (size, channels, samples, complete) = read(data, limits, &mut meter, |own| own)?;
    let light = Light::new(size, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok((light, complete))
}

type Found<T> = (Size, Channels, Vec<T>, bool);

fn read<T: Copy + Default>(
    data: &[u8],
    limits: Limits,
    meter: &mut Meter,
    make: impl Fn([f32; 4]) -> [T; 4],
) -> Result<Found<T>, Error> {
    let document = Document::read(data, meter)?;
    let picture = Picture::choose(&document, limits, meter)?;
    let (samples, complete) = picture.paint(meter, make)?;
    let channels = if picture.alpha() { Channels::RGBA } else { Channels::RGB };
    Ok((picture.size, channels, samples, complete))
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the OpenEXR picture data is truncated"),
            (Error::Unsupported("x"), "unsupported OpenEXR picture: x"),
            (Error::Corrupt("x"), "corrupt OpenEXR picture: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 OpenEXR picture is larger than the limits allow",
            ),
            (Error::WorkLimit, "the OpenEXR picture needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the OpenEXR picture"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
