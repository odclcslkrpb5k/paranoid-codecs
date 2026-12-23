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
//! A QOI ("Quite OK Image") decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics,
//! every limit enforced and all work paid for before it is done.
//!
//! [`probe`] reads the header; [`decode`] gives the picture, RGB or RGBA as the file has it. The pixels
//! are the reference decoder's, checked in the gate. A file cut short is given as far as it goes:
//! what is missing is 0, and [`Image::complete`] says so.

pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;

/// Units of work a pixel.
const PIXEL_WORK: u64 = 6;
/// The bytes a whole file ends with, which are no pixels.
const END: &[u8] = &[0, 0, 0, 0, 0, 0, 0, 1];

/// Why a QOI could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// Not a valid QOI.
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
            Self::Truncated => f.write_str("the QOI data is truncated"),
            Self::Corrupt(what) => write!(f, "corrupt QOI: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} QOI is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the QOI needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the QOI"),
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

/// What the header says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub alpha: bool,
    /// Whether all channels are linear light; else they are sRGB with linear alpha. (It changes nothing
    /// here.)
    pub linear: bool,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there.
    pub complete: bool,
}

/// What the header says.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    read(data, limits).map(|(info, ..)| info)
}

fn read(data: &[u8], limits: Limits) -> Result<(Info, Size, &[u8]), Error> {
    if !data.starts_with(b"qoif") {
        let short = b"qoif".starts_with(data);
        return Err(if short {
            Error::Truncated
        } else {
            Error::Corrupt("it does not begin as one")
        });
    }
    let (head, rest) = data.split_first_chunk::<14>().ok_or(Error::Truncated)?;
    let [_, _, _, _, w0, w1, w2, w3, h0, h1, h2, h3, channels, space] = *head;
    let width = u32::from_be_bytes([w0, w1, w2, w3]);
    let height = u32::from_be_bytes([h0, h1, h2, h3]);
    if !matches!(channels, 3 | 4) || space > 1 {
        return Err(Error::Corrupt("channels or a colour space there are not"));
    }
    let size = Size::new(width, height).ok_or(Error::Corrupt("a picture of no pixels"))?;
    if width > limits.max_side || height > limits.max_side || size.pixels() > limits.max_pixels {
        return Err(Error::TooLarge { width, height });
    }
    let info = Info { width, height, alpha: channels == 4, linear: space == 1 };
    Ok((info, size, rest))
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
    let (info, size, rest) = read(data, limits)?;
    let cost = size.pixels().saturating_mul(PIXEL_WORK);
    if cost > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = cost;
    let channels = if info.alpha { Channels::RGBA } else { Channels::RGB };
    let len = paranoid_pixels::sample_len(size, channels).map_err(|_e| Error::OutOfMemory)?;
    let mut samples = Vec::new();
    samples.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    samples.resize(len, 0u8);
    let rest = rest.strip_suffix(END).unwrap_or(rest);
    let complete = if info.alpha {
        pixels::<4>(rest, samples.as_chunks_mut().0)
    } else {
        pixels::<3>(rest, samples.as_chunks_mut().0)
    };
    let raster = Raster::new(size, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok(Image { raster, complete })
}

/// Decodes into pixels of `N` bytes; whether there was enough for all.
fn pixels<const N: usize>(data: &[u8], out: &mut [[u8; N]]) -> bool {
    // Colours seen, each at a place of its own making.
    let mut seen = [[0u8; 4]; 64];
    let mut pixel = [0, 0, 0, 255];
    let mut data = data.iter();
    let mut out = out.iter_mut();
    let put = |slot: &mut [u8; N], pixel: &[u8; 4]| {
        for (slot, &v) in slot.iter_mut().zip(pixel) {
            *slot = v;
        }
    };
    while let Some(slot) = out.next() {
        let Some(&first) = data.next() else { return false };
        let low = first & 63;
        let mut more = 0;
        match first {
            0xFE | 0xFF => {
                let count = if first == 0xFF { 4 } else { 3 };
                let Some((own, rest)) = data.as_slice().split_at_checked(count) else {
                    return false;
                };
                for (slot, &v) in pixel.iter_mut().zip(own) {
                    *slot = v;
                }
                data = rest.iter();
            }
            0x00..=0x3F => pixel = seen.get(usize::from(low)).copied().unwrap_or_default(),
            0x40..=0x7F => {
                let by = |up: u32| (low.wrapping_shr(up) & 3).wrapping_sub(2);
                pixel[0] = pixel[0].wrapping_add(by(4));
                pixel[1] = pixel[1].wrapping_add(by(2));
                pixel[2] = pixel[2].wrapping_add(by(0));
            }
            0x80..=0xBF => {
                let Some(&second) = data.next() else { return false };
                let green = low.wrapping_sub(32);
                let beside = green.wrapping_sub(8);
                pixel[0] = pixel[0].wrapping_add(beside).wrapping_add(second.wrapping_shr(4));
                pixel[1] = pixel[1].wrapping_add(green);
                pixel[2] = pixel[2].wrapping_add(beside).wrapping_add(second & 15);
            }
            0xC0..=0xFD => more = usize::from(low),
        }
        let [r, g, b, a] = pixel;
        let place = r
            .wrapping_mul(3)
            .wrapping_add(g.wrapping_mul(5))
            .wrapping_add(b.wrapping_mul(7))
            .wrapping_add(a.wrapping_mul(11));
        if let Some(slot) = seen.get_mut(usize::from(place & 63)) {
            *slot = pixel;
        }
        put(slot, &pixel);
        for _ in 0..more {
            let Some(slot) = out.next() else { break };
            put(slot, &pixel);
        }
    }
    true
}
