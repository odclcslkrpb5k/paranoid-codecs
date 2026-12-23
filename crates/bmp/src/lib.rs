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
//! A decoder of Windows' and OS/2's bitmaps held to the Paranoid standard (docs/plan.md): no `unsafe`, no
//! panics, every limit enforced and all work paid for before it is done.
//!
//! [`probe`] reads the headers; [`decode`] gives the picture, RGB or RGBA: of every header there has been, 1,
//! 2, 4 and 8 bits with a palette, 16, 24 and 32 with fields of any width, packed in runs or not, either
//! way up. A file cut short is given as far as it goes: what is missing is 0, and [`Image::complete`]
//! says so. [`decode_icon`] does the bitmaps in icons and cursors, which have no file header and a mask.

mod header;
mod pixels;

use header::Header;
pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;

/// Units of work a pixel, and a byte of the file.
const PIXEL_WORK: u64 = 10;
const BYTE_WORK: u64 = 4;

/// Why a BMP could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid BMP this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid BMP.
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
            Self::Truncated => f.write_str("the BMP data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported BMP: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt BMP: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} BMP is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the BMP needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the BMP"),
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

/// What the headers say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub alpha: bool,
    /// Bits a pixel in the file.
    pub bits: u8,
    /// The colour profile the file has in it.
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
        if width > self.max_side || height > self.max_side || size.pixels() > self.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(size)
    }

    /// The work of a picture of this size from so many bytes, if there may be so much.
    fn pay(self, size: Size, bytes: usize) -> Result<u64, Error> {
        let bytes = u64::try_from(bytes).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK);
        let cost = size.pixels().saturating_mul(PIXEL_WORK).saturating_add(bytes);
        if cost > self.max_work { Err(Error::WorkLimit) } else { Ok(cost) }
    }
}

/// A file's bitmap, and where its pixels begin.
fn file(data: &[u8]) -> Result<(Header<'_>, &[u8]), Error> {
    if !data.starts_with(b"BM") {
        let short = b"BM".starts_with(data);
        return Err(if short {
            Error::Truncated
        } else {
            Error::Corrupt("it does not begin as one")
        });
    }
    let (head, rest) = data.split_first_chunk::<14>().ok_or(Error::Truncated)?;
    let [.., a, b, c, d] = *head;
    let at = usize::try_from(u32::from_le_bytes([a, b, c, d])).unwrap_or(usize::MAX);
    // (Counted from the file's beginning. Nought, or in the header, it is said to be nowhere.)
    let own = at.checked_sub(14).filter(|&at| at >= 12);
    let header = Header::read(rest, own)?;
    let pixels = rest.get(own.unwrap_or(header.end)..).unwrap_or_default();
    Ok((header, pixels))
}

/// What the headers say.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let (header, _) = file(data)?;
    limits.allow(header.size)?;
    let mut icc = None;
    if let Some(own) = header.profile {
        let mut profile = Vec::new();
        profile.try_reserve_exact(own.len()).map_err(|_e| Error::OutOfMemory)?;
        profile.extend_from_slice(own);
        icc = Some(profile);
    }
    let (width, height) = header.size;
    Ok(Info { width, height, alpha: header.has_alpha(), bits: header.bits, icc })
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
    let (header, pixels) = file(data)?;
    let size = limits.allow(header.size)?;
    *work = limits.pay(size, data.len())?;
    let channels = if header.has_alpha() { Channels::RGBA } else { Channels::RGB };
    let (mut samples, complete) = pixels::read(&header, pixels, channels.count())?;
    if channels.alpha() && complete {
        // (Alpha that nobody wrote: a picture all of which is clear is none.)
        let pixels = samples.as_chunks_mut::<4>().0;
        if pixels.iter().all(|pixel| pixel[3] == 0) {
            for pixel in pixels {
                pixel[3] = 255;
            }
        }
    }
    let raster = Raster::new(size, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}

/// The size and the bits a pixel of a bitmap in an icon or a cursor. (Its header says twice the height, for
/// the mask.)
///
/// # Errors
/// As for [`decode_icon`].
pub fn probe_icon(data: &[u8]) -> Result<(u32, u32, u8), Error> {
    let header = Header::read(data, None)?;
    Ok((header.size.0, header.size.1 / 2, header.bits))
}

/// A bitmap in an icon or a cursor, always RGBA: it begins with its second header, its pixels come right
/// after that and the palette, and then a mask, a bit for each pixel that is clear. One whose pixels
/// have alpha of their own needs none.
///
/// # Errors
/// As [`Error`] says; [`Error::Truncated`] when none of its pixels are there.
pub fn decode_icon(data: &[u8], limits: Limits, work: &mut u64) -> Result<Image, Error> {
    *work = 0;
    let mut header = Header::read(data, None)?;
    header.size.1 /= 2;
    let size = limits.allow(header.size)?;
    // One without a single pixel is no picture: the icon may have another.
    let pixels = data.get(header.end..).filter(|pixels| !pixels.is_empty());
    let pixels = pixels.ok_or(Error::Truncated)?;
    *work = limits.pay(size, data.len())?;
    // (Here the fourth byte is alpha, though the header does not say so.)
    header.fourth_is_alpha();
    let (mut samples, complete) = pixels::read(&header, pixels, 4)?;
    let out = samples.as_chunks_mut::<4>().0;
    if !(header.has_alpha() && out.iter().any(|pixel| pixel[3] != 0)) {
        let mask = pixels.get(header.stored()..).unwrap_or_default();
        pixels::mask(&header, mask, out);
    }
    let raster = Raster::new(size, Channels::RGBA, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}
