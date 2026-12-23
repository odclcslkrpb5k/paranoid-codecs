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
//! A decoder of Windows' icons and cursors held to the Paranoid standard (docs/plan.md): no `unsafe`, no
//! panics, every limit enforced and all work paid for before it is done.
//!
//! An icon is several pictures of one thing, each of its own size, a bitmap or a PNG. [`probe`] lists them;
//! [`decode`] gives the one that suits a size best, and another when that one is damaged beyond showing;
//! [`decode_entry`] gives any. All are RGBA. One cut short is given as far as it goes, and
//! [`Image::complete`] says so.

pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;

/// Units of work a picture listed; and a pixel brought to four channels.
const ENTRY_WORK: u64 = 64;
const PIXEL_WORK: u64 = 4;
/// How many pictures are tried when those before them cannot be shown. (A file may list 65535.)
const TRIES: usize = 8;

/// Why an icon could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid icon this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid icon.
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
            Self::Truncated => f.write_str("the icon data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported icon: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt icon: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} icon is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the icon needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the icon"),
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

/// One of an icon's pictures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Its own size, not what the list says of it.
    pub width: u32,
    pub height: u32,
    /// Bits a pixel in the file: of a PNG, 32.
    pub bits: u8,
    /// Where a cursor points.
    pub hot: Option<(u16, u16)>,
    from: usize,
    to: usize,
    png: bool,
}

/// What is in an icon.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// Whether it is a cursor.
    pub cursor: bool,
    /// Its pictures, in the file's order; those that are none are left out.
    pub entries: Vec<Entry>,
}

impl Info {
    /// The picture for a place of this size: the smallest that covers it, or the largest; of two alike the one of
    /// more bits. Without a size the largest.
    #[must_use]
    pub fn best(&self, wanted: Option<(u32, u32)>) -> Option<&Entry> {
        best(&self.entries, wanted, &[])
    }
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there and right.
    pub complete: bool,
}

fn best<'e>(entries: &'e [Entry], wanted: Option<(u32, u32)>, but: &[Entry]) -> Option<&'e Entry> {
    let area = |entry: &Entry| u64::from(entry.width).saturating_mul(u64::from(entry.height));
    let left = || entries.iter().filter(|entry| !but.contains(entry));
    let covering = wanted.and_then(|(width, height)| {
        let covers = |entry: &&Entry| entry.width >= width && entry.height >= height;
        left().filter(covers).min_by_key(|entry| (area(entry), u8::MAX.wrapping_sub(entry.bits)))
    });
    // (Of those that are the same in all the first.)
    covering.or_else(|| left().rev().max_by_key(|entry| (area(entry), entry.bits)))
}

/// Lists the pictures, and says how much work that is before it is done.
fn list(data: &[u8], limits: Limits, work: &mut u64) -> Result<Info, Error> {
    // What is said of a file that is something else.
    const NONE: Error = Error::Corrupt("it does not begin as one");
    let Some((&[a, b, kind, c, low, high], rest)) = data.split_first_chunk::<6>() else {
        let good = data.iter().zip([0, 0, 1, 0]).all(|(&v, own)| v == own || (v == 2 && own == 1));
        return Err(if good { Error::Truncated } else { NONE });
    };
    if [a, b, c] != [0; 3] || !matches!(kind, 1 | 2) {
        return Err(NONE);
    }
    let count = usize::from(u16::from_le_bytes([low, high]));
    let cost = u64::from(u16::from_le_bytes([low, high])).saturating_mul(ENTRY_WORK);
    if cost > limits.max_work {
        return Err(Error::WorkLimit);
    }
    *work = cost;
    let cursor = kind == 2;
    let mut entries = Vec::new();
    entries.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    for one in rest.as_chunks::<16>().0.iter().take(count) {
        let [_, _, _, _, x0, x1, y0, y1, len @ .., f0, f1, f2, f3] = *one;
        let place = |v| usize::try_from(u32::from_le_bytes(v)).unwrap_or(usize::MAX);
        let (from, len) = (place([f0, f1, f2, f3]), place(len));
        let to = from.saturating_add(len).min(data.len());
        let Some(own) = data.get(from..to) else { continue };
        let Some((width, height, bits, png)) = size_of(own) else { continue };
        if width == 0 || height == 0 {
            continue;
        }
        let hot = cursor.then(|| (u16::from_le_bytes([x0, x1]), u16::from_le_bytes([y0, y1])));
        entries.push(Entry { width, height, bits, hot, from, to, png });
    }
    if entries.is_empty() {
        let whole = rest.len() >= count.saturating_mul(16);
        return Err(if whole { Error::Corrupt("no picture in it") } else { Error::Truncated });
    }
    Ok(Info { cursor, entries })
}

/// A picture's size and bits by its own header, and whether it is a PNG.
fn size_of(own: &[u8]) -> Option<(u32, u32, u8, bool)> {
    if own.starts_with(b"\x89PNG") {
        // (Its first chunk, which says so, is right after its mark.)
        let head = own.get(12..24)?;
        let (name, sides) = head.split_first_chunk::<4>()?;
        let &[w0, w1, w2, w3, h0, h1, h2, h3] = sides.first_chunk::<8>()?;
        let sides = (u32::from_be_bytes([w0, w1, w2, w3]), u32::from_be_bytes([h0, h1, h2, h3]));
        return (name == b"IHDR").then_some((sides.0, sides.1, 32, true));
    }
    let (width, height, bits) = paranoid_bmp::probe_icon(own).ok()?;
    Some((width, height, bits, false))
}

/// The pictures in an icon or a cursor.
///
/// # Errors
/// As [`Error`] says, when it is none or has none. (How large its pictures may be is asked when one is decoded.)
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    list(data, limits, &mut 0)
}

/// The picture for a place of the size `wanted` ([`Info::best`]); if it cannot be shown the next best.
///
/// # Errors
/// As [`Error`] says of the first, when none can be shown.
pub fn decode(data: &[u8], wanted: Option<(u32, u32)>, limits: Limits) -> Result<Image, Error> {
    decode_metered(data, wanted, limits, &mut 0)
}

/// [`decode`], which also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(
    data: &[u8],
    wanted: Option<(u32, u32)>,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    *work = 0;
    let info = list(data, limits, work)?;
    let listed = *work;
    let mut tried: Vec<Entry> = Vec::new();
    tried.try_reserve_exact(TRIES).map_err(|_e| Error::OutOfMemory)?;
    let mut first = None;
    for _ in 0..TRIES {
        // (Each look through the list is as much work as reading it.)
        if work.saturating_add(listed) > limits.max_work {
            break;
        }
        *work = work.saturating_add(listed);
        let Some(entry) = best(&info.entries, wanted, &tried) else { break };
        let mut own = 0;
        let left = Limits { max_work: limits.max_work.saturating_sub(*work), ..limits };
        let result = decode_entry(data, entry, left, &mut own);
        *work = work.saturating_add(own);
        match result {
            Ok(image) => return Ok(image),
            Err(Error::OutOfMemory) => return Err(Error::OutOfMemory),
            Err(error) => first = first.or(Some(error)),
        }
        tried.push(*entry);
    }
    Err(first.unwrap_or(Error::WorkLimit))
}

/// One of the pictures that [`probe`] lists of this very file.
///
/// # Errors
/// As [`Error`] says, when there is nothing of it to show.
pub fn decode_entry(
    data: &[u8],
    entry: &Entry,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    *work = 0;
    let own = data.get(entry.from..entry.to).ok_or(Error::Truncated)?;
    let Limits { max_side, max_pixels, max_work } = limits;
    if !entry.png {
        let limits = paranoid_bmp::Limits { max_side, max_pixels, max_work };
        let image = paranoid_bmp::decode_icon(own, limits, work).map_err(|error| match error {
            paranoid_bmp::Error::Truncated => Error::Truncated,
            paranoid_bmp::Error::Unsupported(what) => Error::Unsupported(what),
            paranoid_bmp::Error::Corrupt(what) => Error::Corrupt(what),
            paranoid_bmp::Error::TooLarge { width, height } => Error::TooLarge { width, height },
            paranoid_bmp::Error::WorkLimit => Error::WorkLimit,
            paranoid_bmp::Error::OutOfMemory => Error::OutOfMemory,
        })?;
        return Ok(Image { raster: image.raster, complete: image.complete });
    }
    let limits = paranoid_png::Limits { max_side, max_pixels, max_work };
    let image = paranoid_png::decode_metered(own, limits, work).map_err(|error| match error {
        paranoid_png::Error::Truncated => Error::Truncated,
        paranoid_png::Error::Unsupported(what) => Error::Unsupported(what),
        paranoid_png::Error::Corrupt(what) => Error::Corrupt(what),
        paranoid_png::Error::TooLarge { width, height } => Error::TooLarge { width, height },
        paranoid_png::Error::WorkLimit => Error::WorkLimit,
        paranoid_png::Error::OutOfMemory => Error::OutOfMemory,
    })?;
    let size = image.raster.size();
    let total = work.saturating_add(size.pixels().saturating_mul(PIXEL_WORK));
    if total > max_work {
        return Err(Error::WorkLimit);
    }
    *work = total;
    let raster = four(image.raster)?;
    Ok(Image { raster, complete: image.complete })
}

/// The same picture in red, green, blue and alpha.
fn four(raster: Raster) -> Result<Raster, Error> {
    let (size, channels) = (raster.size(), raster.channels());
    if channels == Channels::RGBA {
        return Ok(raster);
    }
    let len = paranoid_pixels::sample_len(size, Channels::RGBA).map_err(|_e| Error::OutOfMemory)?;
    let mut samples = Vec::new();
    samples.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    samples.resize(len, 0u8);
    let own = raster.samples().chunks(channels.count().max(1));
    for (slot, pixel) in samples.as_chunks_mut::<4>().0.iter_mut().zip(own) {
        *slot = match *pixel {
            [v] => [v, v, v, 255],
            [v, a] => [v, v, v, a],
            [r, g, b, ..] => [r, g, b, 255],
            [] => [0; 4],
        };
    }
    Raster::new(size, Channels::RGBA, samples).map_err(|_e| Error::OutOfMemory)
}
