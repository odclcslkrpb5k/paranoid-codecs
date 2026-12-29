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
//! A decoder of AV1 frames, as those of AVIF's still pictures and films, held to the Paranoid
//! standard (docs/plan.md): no `unsafe`, no panics, every limit enforced and all work paid for before it is done.
//!
//! [`probe`] says what a frame is, and [`decode`] gives the planes of the first picture: how light it is, and two colours,
//! as they are stored. A [`Decoder`] gives the pictures of a film, one after the other. What of it is damaged or not there is grey, and [`Picture::complete`] says so.
//!
//! Names are those of the AV1 specification where it has any that say something; sections (§) are its own.

mod apart;
mod bands;
mod between;
mod bits;
mod codes;
mod copy;
mod craft;
mod edges;
mod field;
mod frame;
mod grain;
mod inter;
mod lines;
mod make;
mod mend;
mod obu;
mod parallel;
mod predict;
mod record;
mod refs;
mod run;
mod seen;
mod sequence;
mod symbols;
mod tables;
mod tile;
mod transform;
mod vectors;

use frame::{Frame, Mending};
use grain::Grained;
use mend::Kept;
pub use obu::Decoder;
use predict::Plane;
use refs::Known;
pub use run::{Needs, Run, Said};
pub use sequence::Format;
use sequence::Sequence;
use std::fmt;
use tile::Map;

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
    /// Whoever asked for the picture said that it is wanted no more.
    Stopped,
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
            Self::Stopped => f.write_str("the AV1 frame is wanted no more"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded. `max_pixels` is for all frames that are held at once: those of a film
/// need up to eight others.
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

/// Which of its layers a picture is, of one that has more than one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Choice {
    /// Of the choices the frames offer (`operating_point_idc`); of one there is none of it is the first.
    pub point: u8,
    /// The last layer that is read, by its number in space; or all are.
    pub layer: Option<u8>,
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
    /// Whether all of it was there, and all it was made of.
    pub complete: bool,
    /// Why the frame that comes after it, of the same time, was not read, if it was not: it is the same picture,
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

/// Units of work a byte, that whoever calls [`probe`] is to count for it.
pub const PROBE_WORK: u64 = BYTE_WORK;

/// What the first picture is, by its headers.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    probe_choice(data, Choice::default(), limits)
}

/// [`probe`], for a choice of layers. It is as large as the last of them, which [`decode_choice`] gives unless it cannot be read.
///
/// # Errors
/// As [`probe`].
pub fn probe_choice(data: &[u8], choice: Choice, limits: Limits) -> Result<Info, Error> {
    spend(&mut 0, limits, bytes(data))?;
    let (sequence, size) = obu::last(data, choice, limits)?;
    Ok(Info { width: size.0, height: size.1, format: sequence.format })
}

/// The first picture.
///
/// # Errors
/// As [`Error`] says. What of a frame is damaged or not there is grey, and [`Picture::complete`] says so.
pub fn decode(data: &[u8], limits: Limits) -> Result<Picture, Error> {
    decode_metered(data, limits, &mut 0)
}

/// [`decode`]; it also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(data: &[u8], limits: Limits, work: &mut u64) -> Result<Picture, Error> {
    decode_choice(data, Choice::default(), limits, work)
}

/// [`decode_metered`], for a choice of layers.
///
/// # Errors
/// As [`decode`].
pub fn decode_choice(
    data: &[u8],
    choice: Choice,
    limits: Limits,
    work: &mut u64,
) -> Result<Picture, Error> {
    decode_on(data, choice, limits, work, 1)
}

/// [`decode_choice`] on up to `threads` threads (the `threads` feature): they read the tiles of a frame, and filter along edges.
/// The picture, the error and the work are what one thread gives; so they are if there is no room for threads. With them up to
/// twice the memory is needed.
///
/// # Errors
/// As [`decode`].
#[cfg(feature = "threads")]
pub fn decode_choice_threads(
    data: &[u8],
    choice: Choice,
    limits: Limits,
    work: &mut u64,
    threads: std::num::NonZeroUsize,
) -> Result<Picture, Error> {
    decode_on(data, choice, limits, work, threads.get())
}

fn decode_on(
    data: &[u8],
    choice: Choice,
    limits: Limits,
    work: &mut u64,
    threads: usize,
) -> Result<Picture, Error> {
    *work = 0;
    let mut decoder = Decoder::new(limits).choose(choice);
    decoder.threads = threads;
    let picture = decoder.unit(data, true);
    *work = decoder.work;
    picture?.ok_or(Error::Truncated)
}

/// How large a plane is.
fn shown((width, height): (u32, u32), format: Format, number: usize) -> (usize, usize) {
    let (x, y) = if number > 0 { format.halved } else { (false, false) };
    let side = |v: u32, halved: bool| tile::size(if halved { v.div_ceil(2) } else { v });
    (side(width, x), side(height, y))
}

/// How many samples of a plane so many fours of the frame's are.
fn part(fours: u32, halved: bool) -> usize {
    tile::size(fours).saturating_mul(if halved { 2 } else { 4 })
}

/// Planes of nothing yet, for all of the frame that the map has: the middle of all levels.
fn blank(format: Format, map: &Map) -> Result<[Plane; 3], Error> {
    let middle = 1u16.wrapping_shl(u32::from(format.depth).wrapping_sub(1));
    let one = |number: usize| -> Result<Plane, Error> {
        if number > 0 && format.grey {
            return Ok(Plane { samples: Vec::new(), stride: 0, before: 0, wide: 0, high: 0 });
        }
        let (x, y) = if number > 0 { format.halved } else { (false, false) };
        // What goes past the frame's edge does so within a square of 128.
        let room = |fours: u32, halved: bool| part(fours.div_ceil(32).saturating_mul(32), halved);
        let (top, left, wide) = map.part;
        let (stride, rows) = (room(wide, x), room(map.high(), y));
        let before = part(top, y).saturating_mul(stride).saturating_add(part(left, x));
        let samples = many(stride.checked_mul(rows).ok_or(Error::OutOfMemory)?, middle)?;
        Ok(Plane { samples, stride, before, wide: part(map.across, x), high: part(map.down, y) })
    };
    Ok([one(0)?, one(1)?, one(2)?])
}

/// All that is done to a frame once its blocks are there (§7.4); it is then as others use it.
fn finish(frame: &Frame, format: Format, map: &Map, planes: &mut [Plane; 3]) -> Result<(), Error> {
    let (halved, depth) = (format.halved, format.depth);
    edges::filter(frame, map, planes, (halved, depth));
    let mut kept = [None, None, None];
    for (number, (slot, plane)) in (0..3).zip(kept.iter_mut().zip(planes.iter())) {
        if frame.mending.get(number).is_some_and(|own| *own != Mending::None) {
            let high = shown(frame.size, format, number).1;
            *slot = Some(Kept::new(plane, (plane.wide, high), u32::from(number > 0 && halved.1))?);
        }
    }
    lines::filter(frame, map, planes, (halved, depth))?;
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
            *plane = Plane { samples, stride: wide, before: 0, wide, high };
        }
    }
    if kept.iter().all(Option::is_none) {
        return Ok(());
    }
    let mut part = mend::Part::new()?;
    for (number, (plane, kept)) in (0..3).zip(planes.iter_mut().zip(&kept)) {
        let Some(kept) = kept else { continue };
        let size = shown((frame.full_width, frame.size.1), format, number);
        let whole = mend::Whole { number, kept, size, halved: u32::from(number > 0 && halved.1) };
        mend::mend((frame, map), plane, &whole, (&mut part, depth));
    }
    Ok(())
}

/// What is done to a frame only where it is shown (§7.18.3).
fn show(frame: &Known, sequence: &Sequence, planes: &mut [Plane; 3]) -> Result<(), Error> {
    let format = sequence.format;
    let (halved, depth) = (format.halved, format.depth);
    if let Some(grain) = &frame.grain {
        let size = shown((frame.full_width, frame.size.1), format, 0);
        grain::add(grain, planes, Grained { size, halved, depth, plain: format.matrix == 0 })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the AV1 frame data is truncated"),
            (Error::Unsupported("x"), "unsupported AV1 frame: x"),
            (Error::Corrupt("x"), "corrupt AV1 frame: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 AV1 frame is larger than the limits allow",
            ),
            (Error::WorkLimit, "the AV1 frame needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the AV1 frame"),
            (Error::Stopped, "the AV1 frame is wanted no more"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
