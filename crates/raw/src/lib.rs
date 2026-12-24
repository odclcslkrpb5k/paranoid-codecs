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
//! The pictures in camera raw files, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics,
//! every limit enforced and all work paid for before it is done.
//!
//! A raw file is what the sensor saw, which takes a developer to turn into a picture; but cameras put one of
//! their own in beside it, as JPEG, often as large. [`probe`] finds those; [`decode`] gives the one that
//! suits a size, and [`Preview::jpeg`] its bytes, for who has a use for them as they are.
//!
//! Files that are TIFF by their form are taken for raw only when they say that they are: [`Error::NotRaw`]
//! otherwise.

mod boxes;
mod ifd;

pub use paranoid_pixels::{Channels, Raster, Size};
use std::fmt;

/// Units of work a step through a file's structure, and a pixel of a header read.
const STEP_WORK: u64 = 16;
/// The most previews kept, more than any camera writes.
const MAX_PREVIEWS: usize = 32;
/// The most segments of a JPEG gone through to its size.
const MAX_SEGMENTS: usize = 64;
/// Where the structure gives nothing as long as this, the file is searched: some makers have the large one
/// in places of their own, which are in no document.
const ENOUGH: u32 = 1000;

/// Why a raw file could not be shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// Not a raw file that is known, or a TIFF that does not say it is one.
    NotRaw,
    /// A raw file without a picture in it that can be read.
    NoPreview,
    /// The preview is not a JPEG that can be read.
    Preview(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// More work than [`Limits::max_work`]; refused before it was done.
    WorkLimit,
    /// Memory could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRaw => f.write_str("not a raw file that is known"),
            Self::NoPreview => f.write_str("a raw file without a preview"),
            Self::Preview(what) => write!(f, "the preview in a raw file: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} preview is over the limits")
            }
            Self::WorkLimit => f.write_str("the raw file needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("out of memory"),
        }
    }
}

impl std::error::Error for Error {}

/// The most a decode may do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// In units of about a nanosecond: looking for the previews, and decoding one.
    pub max_work: u64,
}

impl Default for Limits {
    /// 65535 pixels a side, 2^28 pixels (a gigabyte of RGBA), 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 65_535, max_pixels: 1 << 28, max_work: 1 << 34 }
    }
}

/// A picture in a raw file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Preview {
    pub width: u32,
    pub height: u32,
    from: usize,
    to: usize,
}

impl Preview {
    /// Its bytes in the file it was found in: a JPEG.
    #[must_use]
    pub fn jpeg<'d>(&self, data: &'d [u8]) -> &'d [u8] {
        data.get(self.from..self.to).unwrap_or_default()
    }

    fn area(&self) -> u64 {
        u64::from(self.width).saturating_mul(u64::from(self.height))
    }
}

/// What is in a raw file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Info {
    /// Its pictures, the largest first; one at least.
    pub previews: Vec<Preview>,
    /// How the picture is to be turned, as EXIF has it: 1 for not at all, up to 8.
    pub orientation: u8,
}

impl Info {
    /// The preview for a place of this size: the smallest that covers it, or the largest. Without a size the
    /// largest.
    #[must_use]
    pub fn best(&self, wanted: Option<(u32, u32)>) -> Option<&Preview> {
        let covers = |one: &&Preview| {
            wanted.is_some_and(|(width, height)| one.width >= width && one.height >= height)
        };
        self.previews.iter().rev().find(covers).or_else(|| self.previews.first())
    }
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Whether all of it was there and right.
    pub complete: bool,
    /// How it is to be turned ([`Info::orientation`]); it is given as it is stored.
    pub orientation: u8,
}

/// What is found so far, and the work it took.
struct Search<'d> {
    data: &'d [u8],
    found: Vec<Preview>,
    orientation: Option<u8>,
    /// The file has said that it is raw.
    raw: bool,
    spent: u64,
    max: u64,
}

impl Search<'_> {
    fn spend(&mut self, units: u64) -> Result<(), Error> {
        let spent = self.spent.saturating_add(units);
        if spent > self.max {
            return Err(Error::WorkLimit);
        }
        self.spent = spent;
        Ok(())
    }

    fn step(&mut self) -> Result<(), Error> {
        self.spend(STEP_WORK)
    }

    /// Takes what lies in the file from `from` on, `len` bytes, for a preview if it is a JPEG; as much of it as is
    /// there, and all there is if its length is not known.
    fn preview(&mut self, from: usize, len: Option<usize>) -> Result<bool, Error> {
        let to = len.map_or(usize::MAX, |len| from.saturating_add(len)).min(self.data.len());
        let own = self.data.get(from..to).unwrap_or_default();
        let Some((width, height)) = self.size_of(own)? else { return Ok(false) };
        let one = Preview { width, height, from, to };
        let known = self.found.iter().any(|other| other.from == from);
        if !known && self.found.len() < MAX_PREVIEWS {
            self.found.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
            self.found.push(one);
        }
        Ok(true)
    }

    /// The size of a JPEG that can be decoded, by its frame's header; none for any other thing, and for the
    /// lossless ones that sensors' data is packed in.
    fn size_of(&mut self, jpeg: &[u8]) -> Result<Option<(u32, u32)>, Error> {
        self.step()?;
        let Some(mut rest) = jpeg.strip_prefix(&[0xFF, 0xD8]) else { return Ok(None) };
        for _ in 0..MAX_SEGMENTS {
            self.step()?;
            let Some((&[0xFF, mark, high, low], after)) = rest.split_first_chunk::<4>() else {
                return Ok(None);
            };
            match mark {
                0xC0..=0xC2 => {
                    let Some(&[8, h0, h1, w0, w1, 1 | 3]) = after.first_chunk::<6>() else {
                        return Ok(None);
                    };
                    let (width, height) = ([w0, w1], [h0, h1]);
                    let size =
                        (u16::from_be_bytes(width).into(), u16::from_be_bytes(height).into());
                    return Ok(Some(size).filter(|size| size.0 > 0 && size.1 > 0));
                }
                // Tables, what programs say, remarks: passed.
                0xC4 | 0xDB | 0xDD | 0xE0..=0xEF | 0xFE => {
                    let len = usize::from(u16::from_be_bytes([high, low]));
                    let Some(next) = len.checked_sub(2).and_then(|len| after.get(len..)) else {
                        return Ok(None);
                    };
                    rest = next;
                }
                _ => return Ok(None),
            }
        }
        Ok(None)
    }

    /// Looks for JPEGs from the file's beginning to its end.
    fn everywhere(&mut self) -> Result<(), Error> {
        self.spend(u64::try_from(self.data.len()).unwrap_or(u64::MAX))?;
        let data = self.data;
        for (at, three) in (0usize..).zip(data.array_windows::<3>()) {
            if *three == [0xFF, 0xD8, 0xFF] {
                self.preview(at, None)?;
            }
        }
        Ok(())
    }
}

fn search(data: &[u8], limits: Limits, work: &mut u64) -> Result<Info, Error> {
    let mut search = Search {
        data,
        found: Vec::new(),
        orientation: None,
        raw: false,
        spent: 0,
        max: limits.max_work,
    };
    let result = find(&mut search);
    *work = work.saturating_add(search.spent);
    result?;
    let mut previews = search.found;
    let after = |a: &Preview, b: &Preview| {
        a.area() > b.area() || (a.area() == b.area() && a.from <= b.from)
    };
    // (A few of them: each to its place.)
    for i in 1..previews.len() {
        for at in (1..=i).rev() {
            let Some(pair) =
                previews.get_mut(at.saturating_sub(1)..).and_then(<[_]>::first_chunk_mut)
            else {
                break;
            };
            let [a, b]: &mut [Preview; 2] = pair;
            if after(a, b) {
                break;
            }
            std::mem::swap(a, b);
        }
    }
    let Some(first) = previews.first() else { return Err(Error::NoPreview) };
    let mut orientation = search.orientation;
    if orientation.is_none() {
        // What the file does not say its preview may.
        let limits = paranoid_jpeg::Limits { max_work: limits.max_work, ..Default::default() };
        let info = paranoid_jpeg::probe(first.jpeg(data), limits).ok();
        orientation = info.and_then(|info| ifd::orientation(&info.exif?));
    }
    Ok(Info { previews, orientation: orientation.unwrap_or(1) })
}

/// Goes through a file by what it is.
fn find(search: &mut Search<'_>) -> Result<(), Error> {
    let data = search.data;
    if data.starts_with(b"FUJIFILMCCD-RAW ") {
        search.raw = true;
        let long = |at: usize| {
            let four = data.get(at..).and_then(|rest| rest.first_chunk::<4>());
            four.and_then(|four| usize::try_from(u32::from_be_bytes(*four)).ok())
        };
        if let (Some(from), Some(len)) = (long(84), long(88)) {
            search.preview(from, Some(len))?;
        }
    } else if data.get(4..12) == Some(b"ftypcrx ") {
        search.raw = true;
        boxes::walk(search)?;
    } else if data.get(6..14) == Some(b"HEAPCCDR") || data.starts_with(b"\0MRM") {
        // Canon's first and Minolta's: searched.
        search.raw = true;
    } else {
        ifd::walk(search)?;
    }
    if !search.raw {
        return Err(Error::NotRaw);
    }
    if !search.found.iter().any(|one| one.width.max(one.height) >= ENOUGH) {
        search.everywhere()?;
    }
    Ok(())
}

/// The previews in a raw file.
///
/// # Errors
/// As [`Error`] says. (How large a preview may be is asked when it is decoded.)
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    search(data, limits, &mut 0)
}

/// The preview for a place of the size `wanted` ([`Info::best`]), as it is stored.
///
/// # Errors
/// As [`Error`] says.
pub fn decode(data: &[u8], wanted: Option<(u32, u32)>, limits: Limits) -> Result<Image, Error> {
    decode_metered(data, wanted, limits, &mut 0)
}

/// [`decode`], which also says how much work it was, or as much as was asked for.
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
    let info = search(data, limits, work)?;
    let Some(preview) = info.best(wanted) else { return Err(Error::NoPreview) };
    let (width, height) = (preview.width, preview.height);
    if width.max(height) > limits.max_side || preview.area() > limits.max_pixels {
        return Err(Error::TooLarge { width, height });
    }
    let own = paranoid_jpeg::Limits {
        max_pixels: limits.max_pixels,
        max_work: limits.max_work.saturating_sub(*work),
        ..Default::default()
    };
    let (scale, transform) = (paranoid_jpeg::Scale::Full, paranoid_jpeg::Transform::Auto);
    let mut spent = 0;
    let jpeg = preview.jpeg(data);
    let image = paranoid_jpeg::decode_metered(jpeg, scale, transform, false, own, &mut spent);
    *work = work.saturating_add(spent).min(limits.max_work);
    let image = image.map_err(|error| match error {
        paranoid_jpeg::Error::Truncated => Error::Preview("it is cut short before any picture"),
        paranoid_jpeg::Error::Unsupported(what) | paranoid_jpeg::Error::Corrupt(what) => {
            Error::Preview(what)
        }
        paranoid_jpeg::Error::TooLarge { width, height } => Error::TooLarge { width, height },
        paranoid_jpeg::Error::WorkLimit => Error::WorkLimit,
        paranoid_jpeg::Error::OutOfMemory => Error::OutOfMemory,
    })?;
    let (raster, complete, orientation) = (image.raster, image.complete, info.orientation);
    Ok(Image { raster, complete, orientation })
}
