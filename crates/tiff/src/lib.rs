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
//! A TIFF decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every
//! length checked, every limit enforced and all work metered.
//!
//! [`probe`] reads what the first full-resolution page says of itself; [`decode`] gives its
//! pixels, 8 bits a sample: grey, RGB or CMYK, with alpha last, never premultiplied. Classic TIFF
//! and `BigTIFF`, either byte order; strips and tiles; samples together or in planes of their own;
//! uncompressed, `PackBits`, LZW, deflate, CCITT fax and JPEG.
//!
//! Parsing an image isn't all-or-nothing. Strips and tiles are coded alone: a damaged one keeps the
//! rows before the damage, the next goes on, and [`Image::complete`] is false.

mod convert;
mod exif;
mod ifd;
mod layout;
mod unpack;

use ifd::Fields;
use layout::Layout;
pub use paranoid_pixels::{Channels, Deep, Raster, Size};
use std::fmt;

/// Why a TIFF could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before the page's directory did.
    Truncated,
    /// A valid TIFF this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid TIFF.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The decode would do more work than [`Limits::max_work`] allows.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the TIFF data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported TIFF: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt TIFF: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} TIFF is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the TIFF needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the TIFF"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest width or height, of the image and of a tile.
    pub max_side: u32,
    /// The most pixels, of the image and of a tile.
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond: directories walked, each strip's or tile's
    /// bytes read (every time they are: many may name the same ones) and unpacked, and samples
    /// written. Past it, [`Error::WorkLimit`].
    pub max_work: u64,
}

impl Default for Limits {
    /// As paranoid-png's: a million a side, 200 MP and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1_000_000, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// What the colour samples of [`Image::raster`] are. Alpha, when there is one, comes after them
/// ([`Channels::alpha`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colour {
    Grey,
    Rgb,
    /// Ink: 255 is full cover. Alpha is not among its samples, but in [`Image::alpha`].
    Cmyk,
}

/// How densely the pixels are meant to lie, as the page states it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Resolution {
    /// `XResolution` and `YResolution`, pixels a unit across and down: numerator and denominator, none of them 0.
    pub x: (u32, u32),
    pub y: (u32, u32),
    /// `ResolutionUnit`: 1 for none, so that the two only say how wide a pixel is for its height; 2 for inches, 3 for centimetres. `None` where the
    /// page does not state it: TIFF 6.0 says that it is inches then.
    pub unit: Option<u8>,
}

/// What [`probe`] learns from the page's directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// Bits a sample as stored.
    pub bits: u8,
    pub colour: Colour,
    /// The decoded raster has an alpha channel; of CMYK, that [`Image::alpha`] is there.
    pub alpha: bool,
    /// The orientation tag, 1 to 8, as EXIF has it; 1 without one.
    pub orientation: u8,
    /// `None` when either direction is missing or makes no sense (a 0 above or below), or the unit is one there is not.
    pub resolution: Option<Resolution>,
    /// The ICC profile, as stored.
    pub icc: Option<Vec<u8>>,
    /// The XMP packet, as stored.
    pub xmp: Option<Vec<u8>>,
}

/// A decoded page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// 8-bit samples, those of 16 bits rounded. Pixels no strip or tile gave are 0 (white, where
    /// the file counts white as 0).
    pub raster: Raster,
    pub colour: Colour,
    /// How opaque each pixel is, of CMYK whose page says so (`ExtraSamples` 1 or 2); `None` for all others, whose alpha is in the raster.
    pub alpha: Option<Vec<u8>>,
    /// False when a strip or tile was missing, ended early or was damaged.
    pub complete: bool,
}

/// A decoded page of 16 bits a sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeepImage {
    pub deep: Deep,
    pub colour: Colour,
    /// As [`Image::alpha`].
    pub alpha: Option<Vec<u16>>,
    /// As [`Image::complete`].
    pub complete: bool,
}

/// Work counted against an allowance.
#[derive(Debug)]
pub(crate) struct Meter {
    spent: u64,
    max: u64,
}

impl Meter {
    pub(crate) fn spend(&mut self, units: u64) -> Result<(), Error> {
        self.spent = self.spent.saturating_add(units);
        if self.spent > self.max { Err(Error::WorkLimit) } else { Ok(()) }
    }

    /// What is left of the allowance, for a decoder that counts its own work.
    pub(crate) fn left(&self) -> u64 {
        self.max.saturating_sub(self.spent)
    }
}

/// `len` zeros, failing instead of aborting when memory is short.
pub(crate) fn zeroed<T: Clone + Default>(len: usize) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, T::default());
    Ok(v)
}

/// `parts` joined, failing instead of aborting when memory is short.
pub(crate) fn joined(parts: &[&[u8]]) -> Result<Vec<u8>, Error> {
    let mut v = Vec::new();
    let len = parts.iter().fold(0usize, |sum, part| sum.saturating_add(part.len()));
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    for part in parts {
        v.extend_from_slice(part);
    }
    Ok(v)
}

/// Units of work a byte of metadata copied out.
const COPY_WORK: u64 = 1;

/// Reads the page's directory: its size, layout, orientation and metadata.
///
/// # Errors
/// [`Error::Truncated`] or [`Error::Corrupt`] when there is no directory to read, or it contradicts
/// itself; [`Error::Unsupported`] for what this decoder does not handle; [`Error::TooLarge`] past
/// `limits`; [`Error::WorkLimit`]; [`Error::OutOfMemory`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    probe_metered(data, limits, &mut 0)
}

/// [`probe`], adding the work it did to `work` (units of about a nanosecond, see
/// [`Limits::max_work`]) whether it succeeds or fails.
///
/// # Errors
/// As [`probe`].
pub fn probe_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Info, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let result = info(data, limits, &mut meter);
    *work = work.saturating_add(meter.spent);
    result
}

fn info(data: &[u8], limits: Limits, meter: &mut Meter) -> Result<Info, Error> {
    let (fields, order) = ifd::page(data, meter)?;
    let layout = Layout::new(&fields, order, limits)?;
    let mut metadata = |field: Option<ifd::Field<'_>>| -> Result<Option<Vec<u8>>, Error> {
        let Some(field) = field else { return Ok(None) };
        let len = u64::try_from(field.raw().len()).unwrap_or(u64::MAX);
        meter.spend(len.saturating_mul(COPY_WORK))?;
        joined(&[field.raw()]).map(Some)
    };
    let orientation = fields.orientation.and_then(|f| f.get(0)).and_then(|o| u8::try_from(o).ok());
    let density = |field: Option<ifd::Field<'_>>| {
        field.and_then(|f| f.rational(0)).filter(|own| own.0 > 0 && own.1 > 0)
    };
    let unit = fields.resolution_unit.and_then(|f| f.get(0));
    let resolution = match (density(fields.x_resolution), density(fields.y_resolution), unit) {
        (Some(x), Some(y), None | Some(1..=3)) => {
            Some(Resolution { x, y, unit: unit.and_then(|u| u8::try_from(u).ok()) })
        }
        _ => None,
    };
    Ok(Info {
        width: layout.width,
        height: layout.height,
        bits: layout.bits,
        colour: layout.colour(),
        alpha: layout.alpha.is_some(),
        orientation: orientation.filter(|o| (1..=8).contains(o)).unwrap_or(1),
        resolution,
        icc: metadata(fields.icc)?,
        xmp: metadata(fields.xmp)?,
    })
}

/// Decodes the first full-resolution page.
///
/// # Errors
/// As [`probe`]; and [`Error::Corrupt`] when no strip or tile of it gives anything.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, limits, &mut 0)
}

/// [`decode`], adding the work it did to `work` (units of about a nanosecond, see
/// [`Limits::max_work`]) whether it succeeds or fails.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Image, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let result = page(data, limits, &mut meter, convert::image);
    *work = work.saturating_add(meter.spent);
    result
}

/// [`decode`], with samples of 16 bits: those stored so as they are, and all others made so. It adds the work it did to
/// `work` as [`decode_metered`] does.
///
/// # Errors
/// As [`decode`].
pub fn decode_deep(data: &[u8], limits: Limits, work: &mut u64) -> Result<DeepImage, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    let result = page(data, limits, &mut meter, convert::deep);
    *work = work.saturating_add(meter.spent);
    result
}

fn page<T>(
    data: &[u8],
    limits: Limits,
    meter: &mut Meter,
    make: impl FnOnce(&[u8], &Fields<'_>, &Layout, Limits, &mut Meter) -> Result<T, Error>,
) -> Result<T, Error> {
    let (fields, order) = ifd::page(data, meter)?;
    let layout = Layout::new(&fields, order, limits)?;
    make(data, &fields, &layout, limits, meter)
}

/// What the page says of itself that is not needed to show it, as a small TIFF file with no pixels: what Exif is everywhere
/// else, in JPEG or PNG. It holds who made the picture, when and with what, which way up it is, and the page's directories of Exif and
/// GPS, all in the byte order of the file. `None` if the page has none of these directories. (A `MakerNote` is copied as it is, and
/// those of some makers say where in the old file something was: then that is not found.)
///
/// # Errors
/// As [`probe`], for what comes before the page's layout; and [`Error::WorkLimit`] where copying it is too much work.
pub fn exif(data: &[u8], limits: Limits) -> Result<Option<Vec<u8>>, Error> {
    let mut meter = Meter { spent: 0, max: limits.max_work };
    exif::made(data, &mut meter)
}
