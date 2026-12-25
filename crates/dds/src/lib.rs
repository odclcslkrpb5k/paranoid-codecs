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
//! A decoder of `DirectDraw` surfaces (.dds: pictures for games) held to the Paranoid standard (docs/plan.md): no
//! `unsafe`, no panics, every limit enforced and all work paid for before it is done.
//!
//! Such a file has a picture in several sizes, each half the one before; and may have six, for the sides of a
//! cube, or more. The first is read, in any of its sizes: [`decode`] gives the largest, [`decode_metered`] any.
//! What was light, which may be brighter than white, is made a picture to show; [`decode_light`] gives it as it is.

mod blocks;
mod kinds;
mod rows;

use kinds::Kind;
use paranoid_pixels::Shade;
pub use paranoid_pixels::{Channels, Light, Look, Raster, Size};
use std::fmt;

/// Units of work a pixel, whatever it is stored as; and more for one in a square of BC6H or BC7.
const PIXEL_WORK: u64 = 16;
const HARD_WORK: u64 = 24;

/// Why a DDS file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid DDS file this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid DDS file.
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
            Self::Truncated => f.write_str("the DDS file data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported DDS file: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt DDS file: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} DDS file is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the DDS file needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the DDS file"),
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
    /// Of the largest picture.
    pub width: u32,
    pub height: u32,
    /// In how many sizes it is.
    pub levels: u32,
    pub alpha: bool,
    /// Whether it holds light, which may be brighter than white.
    pub light: bool,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there. What was not is clear, or black.
    pub complete: bool,
}

/// What comes before the pixels.
struct Head {
    size: (u32, u32),
    /// How deep the largest picture is, and in how many sizes it is.
    depth: u32,
    levels: u32,
    kind: Kind,
    alpha: bool,
    /// Colours are as much as is seen of them.
    mixed: bool,
    /// Where the pixels begin.
    pixels: usize,
}

fn long(data: &[u8], at: usize) -> Option<u32> {
    data.get(at..)?.first_chunk().map(|four| u32::from_le_bytes(*four))
}

fn half(v: u32, times: u32) -> u32 {
    v.checked_shr(times).unwrap_or(0).max(1)
}

impl Head {
    fn read(data: &[u8]) -> Result<Self, Error> {
        /// What each begins with.
        const MARK: &[u8] = b"DDS ";
        let get = |at| long(data, at).ok_or(Error::Truncated);
        if !data.starts_with(MARK) {
            let short = MARK.starts_with(data);
            return Err(if short {
                Error::Truncated
            } else {
                Error::Corrupt("it does not begin as one")
            });
        }
        // (All 124 bytes after the mark, or it is cut short.)
        get(124)?;
        let (flags, code) = (get(80)?, get(84)?);
        let mut pixels = 128usize;
        // Only a volume is deep, and only what is for smaller sizes has them.
        let volume = get(112)? & 0x20_0000 != 0;
        let (mut mixed, mut solid) = (false, false);
        let found = if flags & kinds::NAMED != 0 && code.to_le_bytes() == *b"DX10" {
            let (number, mode) = (get(128)?, get(144)? & 7);
            pixels = 148;
            (mixed, solid) = (mode == 2, mode == 3);
            Kind::numbered(number)
        } else if flags & kinds::NAMED != 0 {
            // (DXT2 and DXT4 are DXT3 and DXT5 but for this.)
            mixed = matches!(&code.to_le_bytes(), b"DXT2" | b"DXT4");
            Kind::named(code)
        } else {
            let masks = [get(92)?, get(96)?, get(100)?, get(104)?];
            Kind::plain(flags, get(88)?, masks)
        };
        let (kind, mut alpha) =
            found.ok_or(Error::Unsupported("pixels of a kind that is not known"))?;
        if matches!(kind, Kind::Palette) {
            pixels = pixels.saturating_add(1024);
            // (Nothing says whether its fourth bytes are alpha: they are, if there are some of both.)
            let palette = data.get(128..1152).unwrap_or_default().as_chunks::<4>().0;
            alpha = palette.iter().any(|own| own[3] > 0) && palette.iter().any(|own| own[3] < 255);
        }
        let size = (get(16)?, get(12)?);
        // Down to one pixel, and no further.
        let most = 32u32.saturating_sub(size.0.max(size.1).leading_zeros()).max(1);
        Ok(Self {
            size,
            depth: if volume { get(24)?.max(1) } else { 1 },
            levels: get(28)?.min(most).max(1),
            kind,
            alpha: alpha && !solid,
            mixed,
            pixels,
        })
    }

    /// How large it is in one of its sizes, within the limits.
    fn level(&self, level: u32, limits: Limits) -> Result<Size, Error> {
        if self.size.0 == 0 || self.size.1 == 0 {
            return Err(Error::Corrupt("a picture of no pixels"));
        }
        let level = level.min(self.levels.saturating_sub(1));
        let (width, height) = (half(self.size.0, level), half(self.size.1, level));
        let size = Size::new(width, height).ok_or(Error::Corrupt("a picture of no pixels"))?;
        if width.max(height) > limits.max_side || size.pixels() > limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(size)
    }

    /// Where one of its sizes begins.
    fn start(&self, level: u32) -> usize {
        (0..level.min(self.levels.saturating_sub(1))).fold(self.pixels, |at, i| {
            let own = self.kind.len(half(self.size.0, i), half(self.size.1, i));
            let deep = usize::try_from(half(self.depth, i)).unwrap_or(usize::MAX);
            at.saturating_add(own.saturating_mul(deep))
        })
    }
}

fn many<T: Copy>(len: usize, one: T) -> Result<Vec<T>, Error> {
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
    let head = Head::read(data)?;
    let size = head.level(0, limits)?;
    let (width, height) = (size.width(), size.height());
    Ok(Info { width, height, levels: head.levels, alpha: head.alpha, light: head.kind.is_light() })
}

/// The picture, as large as it is, and what is brighter than white is white.
///
/// # Errors
/// As [`Error`] says.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, 0, Look::default(), limits, &mut 0)
}

/// The picture in one of its sizes (0 is the largest, and there is none smaller than the last), light made
/// brighter, darker or softer; and how much work it was. Limits are for the size that is asked for.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(
    data: &[u8],
    level: u32,
    look: Look,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    let shade = Shade::new(look);
    let seen = |pixel: [u8; 4]| pixel;
    let light = |[r, g, b, a]: [f32; 4]| {
        let [r, g, b] = shade.colour([r, g, b]);
        [r, g, b, Shade::alpha(a)]
    };
    let (size, channels, samples, complete) = read(data, level, limits, work, (seen, light))?;
    let raster = Raster::new(size, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}

/// The light in one of its sizes, and whether all of it was there. What is stored to be seen is made light, too.
///
/// # Errors
/// As [`decode`].
pub fn decode_light(data: &[u8], level: u32, limits: Limits) -> Result<(Light, bool), Error> {
    let mut table = [0.0f32; 256];
    for (slot, v) in table.iter_mut().zip(0u8..=255) {
        *slot = paranoid_pixels::to_light(f32::from(v) / 255.0);
    }
    let seen = |[r, g, b, a]: [u8; 4]| {
        let look = |v: u8| table.get(usize::from(v)).copied().unwrap_or(0.0);
        [look(r), look(g), look(b), f32::from(a) / 255.0]
    };
    let (size, channels, samples, complete) =
        read(data, level, limits, &mut 0, (seen, |light| light))?;
    let light = Light::new(size, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok((light, complete))
}

type Found<T> = (Size, Channels, Vec<T>, bool);

fn read<T: Copy + Default>(
    data: &[u8],
    level: u32,
    limits: Limits,
    work: &mut u64,
    (seen, light): (impl Fn([u8; 4]) -> [T; 4], impl Fn([f32; 4]) -> [T; 4]),
) -> Result<Found<T>, Error> {
    *work = 0;
    let head = Head::read(data)?;
    let size = head.level(level, limits)?;
    let units = if head.kind.is_hard() { HARD_WORK } else { PIXEL_WORK };
    // (Squares are unpacked whole, however few of their pixels are in the picture.)
    let round = |v: u32| u64::from(v.div_ceil(4)).saturating_mul(4);
    let pixels = round(size.width()).saturating_mul(round(size.height()));
    let spent = pixels.saturating_mul(units);
    if spent > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = spent;
    let whole = |v: u32| usize::try_from(v).map_err(|_e| Error::OutOfMemory);
    let (width, height) = (whole(size.width())?, whole(size.height())?);
    let channels = if head.alpha { Channels::RGBA } else { Channels::RGB };
    let row = width.checked_mul(channels.count()).ok_or(Error::OutOfMemory)?;
    let mut out = many(row.checked_mul(height).ok_or(Error::OutOfMemory)?, T::default())?;
    let start = head.start(level);
    let palette = data.get(128..1152).unwrap_or_default();
    let own = data.get(start..).unwrap_or_default();
    let len = head.kind.len(size.width(), size.height());
    let complete = own.len() >= len;
    let own = own.get(..len).unwrap_or(own);
    let sheet = rows::Sheet { data: own, palette, width, alpha: head.alpha, mixed: head.mixed };
    sheet.paint(head.kind, &mut out, (seen, light));
    Ok((size, channels, out, complete))
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the DDS file data is truncated"),
            (Error::Unsupported("x"), "unsupported DDS file: x"),
            (Error::Corrupt("x"), "corrupt DDS file: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 DDS file is larger than the limits allow",
            ),
            (Error::WorkLimit, "the DDS file needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the DDS file"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
