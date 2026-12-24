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
//! A decoder of AV1 frames that need no other frame, as those of AVIF's still pictures, held to the Paranoid
//! standard (docs/plan.md): no `unsafe`, no panics, every limit enforced and all work paid for before it is done.
//!
//! [`probe`] says what a frame is, and [`decode`] gives its planes: how light it is, and two colours, as they are
//! stored. What of it is damaged or not there is grey, and [`Picture::complete`] says so.
//!
//! Names are those of the AV1 specification where it has any that say something; sections (§) are its own.

mod bits;
mod codes;
mod copy;
mod edges;
mod frame;
mod grain;
mod lines;
mod mend;
mod obu;
mod predict;
mod sequence;
mod symbols;
mod tables;
mod tile;
mod transform;

use frame::Mending;
use grain::Grained;
use mend::Kept;
use obu::Stored;
use predict::Plane;
pub use sequence::Format;
use std::fmt;
use tile::{Map, Tile};

/// Units of work a sample, whatever it is of; and a byte of what is stored.
const SAMPLE_WORK: u64 = 50;
const BYTE_WORK: u64 = 64;
/// And a tile, however small, for its tables.
const TILE_WORK: u64 = 30_000;

/// Why an AV1 frame could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
    Truncated,
    /// A valid AV1 frame this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid AV1 frame.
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
            Self::Truncated => f.write_str("the AV1 frame data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported AV1 frame: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt AV1 frame: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} AV1 frame is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the AV1 frame needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the AV1 frame"),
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

/// What a frame says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub format: Format,
}

/// One plane of a picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub width: usize,
    pub height: usize,
    /// A row after the other, of as many bits as the format says.
    pub samples: Vec<u16>,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    /// How light it is, and then the two colours, unless there are none.
    pub planes: Vec<Layer>,
    /// Whether all of it was there.
    pub complete: bool,
    /// Why the frame that comes after it, of the same time, was not read, if there is one: it is the same picture,
    /// sharper or larger.
    pub more: Option<Error>,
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

fn bytes(data: &[u8]) -> u64 {
    u64::try_from(data.len()).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK)
}

/// What the first frame says of itself.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    spend(&mut 0, limits, bytes(data))?;
    let stored = Stored::find(data, limits)?;
    let format = stored.sequence.format;
    Ok(Info { width: stored.frame.full_width, height: stored.frame.size.1, format })
}

/// The first frame's picture.
///
/// # Errors
/// As [`Error`] says.
pub fn decode(data: &[u8], limits: Limits) -> Result<Picture, Error> {
    decode_metered(data, limits, &mut 0)
}

/// [`decode`], which also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Picture, Error> {
    *work = 0;
    spend(work, limits, bytes(data))?;
    let stored = Stored::find(data, limits)?;
    let (frame, sequence) = (&stored.frame, &stored.sequence);
    // (Blocks are read whole, however little of them is in the picture.)
    let side = |v: u32| u64::from(v.div_ceil(8)).saturating_mul(8);
    let pixels = side(frame.full_width).saturating_mul(side(frame.size.1));
    // In halves of as many as there are pixels.
    let halves = match (sequence.format.grey, sequence.format.halved) {
        (true, _) => 2u64,
        (_, (true, true)) => 3,
        (_, (true, false)) => 4,
        _ => 6,
    };
    let samples = pixels.saturating_mul(halves) / 2;
    let tiles = u64::try_from(stored.tiles.len()).unwrap_or(u64::MAX);
    let each = samples.saturating_mul(SAMPLE_WORK);
    spend(work, limits, tiles.saturating_mul(TILE_WORK).saturating_add(each))?;
    let mut map = Map::new(frame, sequence)?;
    let mut planes = blank(&stored, &map)?;
    let mut complete = stored.whole;
    for (number, data) in (0..usize::MAX).zip(&stored.tiles).filter(|(_, data)| !data.is_empty()) {
        let mut tile = Tile::new((frame, sequence), (&mut map, &mut planes), (data, number))?;
        complete &= tile.decode();
    }
    finish(&stored, &map, &mut planes)?;
    let format = sequence.format;
    let (width, height) = (frame.full_width, frame.size.1);
    let mut layers = Vec::new();
    layers.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for (number, plane) in (0..if format.grey { 1 } else { 3 }).zip(planes) {
        let (wide, high) = shown((width, height), format, number);
        layers.push(Layer { width: wide, height: high, samples: plane.cut(wide, high) });
    }
    Ok(Picture { width, height, format, planes: layers, complete, more: stored.more })
}

/// How large a plane is.
fn shown((width, height): (u32, u32), format: Format, number: usize) -> (usize, usize) {
    let (x, y) = if number > 0 { format.halved } else { (false, false) };
    let side = |v: u32, halved: bool| tile::size(if halved { v.div_ceil(2) } else { v });
    (side(width, x), side(height, y))
}

/// Planes of nothing yet: the middle of all levels.
fn blank(stored: &Stored<'_>, map: &Map) -> Result<[Plane; 3], Error> {
    let format = stored.sequence.format;
    let middle = 1u16.wrapping_shl(u32::from(format.depth).wrapping_sub(1));
    let one = |number: usize| {
        if number > 0 && format.grey {
            return Ok(Plane { samples: Vec::new(), stride: 0, wide: 0, high: 0 });
        }
        let (x, y) = if number > 0 { format.halved } else { (false, false) };
        let part =
            |fours: u32, halved: bool| tile::size(fours).saturating_mul(if halved { 2 } else { 4 });
        // What goes past the frame's edge does so within a square of 128.
        let room = |fours: u32, halved: bool| part(fours.div_ceil(32).saturating_mul(32), halved);
        let (stride, rows) = (room(map.across, x), room(map.down, y));
        let samples = many(stride.checked_mul(rows).ok_or(Error::OutOfMemory)?, middle)?;
        Ok(Plane { samples, stride, wide: part(map.across, x), high: part(map.down, y) })
    };
    Ok([one(0)?, one(1)?, one(2)?])
}

/// All that is done to a frame once its blocks are there (§7.4, §7.18.3).
fn finish(stored: &Stored<'_>, map: &Map, planes: &mut [Plane; 3]) -> Result<(), Error> {
    let (frame, format) = (&stored.frame, stored.sequence.format);
    let (halved, depth) = (format.halved, format.depth);
    edges::filter(frame, map, planes, halved, depth);
    let mut kept = [None, None, None];
    for (number, (slot, plane)) in (0..3).zip(kept.iter_mut().zip(planes.iter())) {
        if frame.mending.get(number).is_some_and(|own| *own != Mending::None) {
            let high = shown(frame.size, format, number).1;
            *slot = Some(Kept::new(plane, (plane.wide, high), u32::from(number > 0 && halved.1))?);
        }
    }
    lines::filter(frame, map, planes, halved, depth)?;
    for (number, (plane, kept)) in (0..3).zip(planes.iter_mut().zip(&mut kept)) {
        if plane.samples.is_empty() {
            continue;
        }
        let (from, high) = shown(frame.size, format, number);
        let wide = shown((frame.full_width, frame.size.1), format, number).0;
        if frame.stretch != 8 {
            let last = plane.wide.saturating_sub(1);
            if let Some(kept) = kept {
                kept.stretch((from, last), wide, depth)?;
            }
            let samples =
                mend::stretched((&plane.samples, plane.stride), high, (from, last, wide), depth)?;
            *plane = Plane { samples, stride: wide, wide, high };
        }
        if let Some(kept) = kept {
            let halved = u32::from(number > 0 && halved.1);
            mend::mend(frame, map, (plane, number), kept, ((wide, high), halved), depth)?;
        }
    }
    if let Some(grain) = &frame.grain {
        let size = shown((frame.full_width, frame.size.1), format, 0);
        grain::add(grain, planes, Grained { size, halved, depth, plain: format.matrix == 0 })?;
    }
    Ok(())
}
