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
//! A decoder of HEVC pictures that are made of no others, as those of HEIC, held to the Paranoid standard (docs/plan.md):
//! no `unsafe`, no panics, every limit enforced and all work paid for before it is done.
//!
//! [`probe`] says what a picture is, and [`decode`] gives its planes: how light it is, and two colours, as they are stored.
//! What of it is damaged or not there is grey, and [`Picture::complete`] says so.
//!
//! What is stored are units, each without what tells where it begins; [`units`] finds them in a stream. Sections (§) and
//! tables are those of ITU-T H.265 (08/2021).

mod bits;
mod cabac;
mod edges;
mod grid;
#[cfg(test)]
mod made;
mod offsets;
mod predict;
mod residual;
mod sets;
mod slice;
mod transform;
mod tree;

use bits::{Bits, plain};
use cabac::Cabac;
use grid::Map;
use residual::Numbers;
use sets::{Sequence, Settings};
use slice::kind;
use std::fmt;

/// Units of work a sample, whatever it is of; and a byte of what is stored.
const SAMPLE_WORK: u64 = 50;
/// A byte of what is stored.
const BYTE_WORK: u64 = 64;

/// Why a picture could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside a header, or before the picture.
    Truncated,
    /// A valid HEVC picture this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid HEVC picture.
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
            Self::Truncated => f.write_str("the HEVC data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported HEVC picture: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt HEVC picture: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} HEVC picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the HEVC picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the HEVC picture"),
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

/// What a picture's planes are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    /// Bits a sample of how light it is, and of colours: 8 to 12.
    pub depth: u8,
    pub colour_depth: u8,
    /// There is only how light it is, and no colour.
    pub grey: bool,
    /// Colours have half the columns, and half the rows.
    pub halved: (bool, bool),
    /// Numbers for colours, for how light is stored, and for how colours are mixed, as ITU-T H.273 has them; 2 where
    /// nothing is said.
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
    /// All numbers are used, and not only those in the middle.
    pub full: bool,
    /// Where the samples of colours are (`chroma_sample_loc_type`); 0, at the left, where nothing is said.
    pub place: u8,
}

impl Format {
    /// How often columns and rows of a plane are halved.
    fn shifts(&self, number: usize) -> (u32, u32) {
        if number > 0 { (self.halved.0.into(), self.halved.1.into()) } else { (0, 0) }
    }
}

/// What a picture says of itself.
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
}

/// The samples of a plane, up to whole squares.
struct Plane {
    samples: Vec<u16>,
    stride: usize,
}

impl Plane {
    fn row(&mut self, x: usize, y: usize, count: usize) -> &mut [u16] {
        let from = y.saturating_mul(self.stride).saturating_add(x);
        self.samples.get_mut(from..from.saturating_add(count)).unwrap_or_default()
    }

    fn put(&mut self, x: usize, y: usize, v: u16) {
        if let Some(slot) = self.samples.get_mut(y.wrapping_mul(self.stride).wrapping_add(x)) {
            *slot = v;
        }
    }
}

fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// One of a list, or nothing of its kind where there is none.
#[inline]
fn at<T: Copy + Default>(list: &[T], i: usize) -> T {
    list.get(i).copied().unwrap_or_default()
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

/// The units of a stream in which each begins after two zeros and a one (Annex B).
pub fn units(stream: &[u8]) -> impl Iterator<Item = &[u8]> {
    /// What each unit comes after.
    const BEGINS: [u8; 3] = [0, 0, 1];
    let next = |data: &[u8]| data.windows(3).position(|own| own == BEGINS);
    let mut rest = next(stream).and_then(|at| stream.get(at.saturating_add(3)..));
    std::iter::from_fn(move || {
        let data = rest?;
        let end = next(data);
        rest = end.and_then(|at| data.get(at.saturating_add(3)..));
        let mut unit = data.get(..end.unwrap_or(data.len())).unwrap_or_default();
        // (Zeros after a unit are not of it: it ends with a bit that is set.)
        while let Some((0, less)) = unit.split_last() {
            unit = less;
        }
        Some(unit)
    })
}

/// Units of work a byte, that whoever calls [`probe`] is to count for it.
pub const PROBE_WORK: u64 = BYTE_WORK;

/// What a unit is and what is in it, unless it is of a layer that others need not have (§7.3.1.2).
fn open<'a>(unit: &&'a [u8]) -> Option<(u8, &'a [u8])> {
    let (&[first, second], rest) = unit.split_first_chunk::<2>()?;
    let layer = first & 1 != 0 || second >= 8;
    (!layer).then_some((first.wrapping_shr(1) & 63, rest))
}

/// What is said before the first slice.
struct Said {
    sequence: Sequence,
    settings: Settings,
    /// The number of these, and how many units there were before the slice.
    number: usize,
    before: usize,
}

/// Reads all up to the first slice.
fn begin(all: &[&[u8]], limits: Limits) -> Result<Said, Error> {
    let mut sequences: Vec<Option<Sequence>> = Vec::new();
    sequences.try_reserve_exact(16).map_err(|_e| Error::OutOfMemory)?;
    sequences.resize_with(16, || None);
    let mut settings: Vec<Option<Settings>> = Vec::new();
    settings.try_reserve_exact(64).map_err(|_e| Error::OutOfMemory)?;
    settings.resize_with(64, || None);
    // Why something that was said could not be read: of use only where it is missed.
    let mut wrong = None;
    for (unit, before) in all.iter().zip(0..usize::MAX) {
        let Some((kind, data)) = open(unit) else { continue };
        match kind {
            // (One that cannot be read may be in the place of any before it, so that none of those is certain any more.)
            kind::SEQUENCE => match Sequence::read(&mut Bits::new(&plain(data)?)) {
                Ok((number, own)) => {
                    if let Some(slot) = sequences.get_mut(number) {
                        *slot = Some(own);
                    }
                }
                Err(why) => {
                    for slot in &mut sequences {
                        *slot = None;
                    }
                    wrong = Some(why);
                }
            },
            kind::SETTINGS => match Settings::read(&mut Bits::new(&plain(data)?)) {
                Ok((number, own)) => {
                    if let Some(slot) = settings.get_mut(number) {
                        *slot = Some(own);
                    }
                }
                Err(why) => {
                    for slot in &mut settings {
                        *slot = None;
                    }
                    wrong = Some(why);
                }
            },
            _ if kind < kind::NO_SLICE => {
                // (A header is not long, and no more of it is needed.)
                let head = plain(data.get(..data.len().min(16)).unwrap_or_default())?;
                let (_, number) = slice::begin(&mut Bits::new(&head), kind)?;
                let missed = wrong.unwrap_or(Error::Corrupt("a slice of which nothing is said"));
                let own = settings.get_mut(number).and_then(Option::take).ok_or(missed)?;
                let sequence =
                    sequences.get_mut(own.sequence).and_then(Option::take).ok_or(missed)?;
                check(&sequence, limits)?;
                return Ok(Said { sequence, settings: own, number, before });
            }
            _ => {}
        }
    }
    Err(wrong.unwrap_or(Error::Truncated))
}

/// Whether a picture is within the limits: as it is shown, or as it is stored if much of it is not shown.
fn check(sequence: &Sequence, limits: Limits) -> Result<(), Error> {
    /// What is not shown of a side is this at most where it only makes it whole squares.
    const LITTLE: u32 = 64;
    let (shown, stored) = (sequence.shown(), sequence.size);
    let little = |shown: u32, stored: u32| stored.wrapping_sub(shown) < LITTLE;
    let (width, height) =
        if little(shown.0, stored.0) && little(shown.1, stored.1) { shown } else { stored };
    let pixels = u64::from(width).saturating_mul(height.into());
    if width.max(height) > limits.max_side || pixels > limits.max_pixels {
        return Err(Error::TooLarge { width, height });
    }
    Ok(())
}

fn info(sequence: &Sequence) -> Info {
    let (width, height) = sequence.shown();
    Info { width, height, format: sequence.format }
}

fn bytes(units: &[&[u8]]) -> u64 {
    let len = units.iter().fold(0usize, |sum, own| sum.saturating_add(own.len()).saturating_add(4));
    u64::try_from(len).unwrap_or(u64::MAX).saturating_mul(BYTE_WORK)
}

/// What the first picture is, by its headers.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(units: &[&[u8]], limits: Limits) -> Result<Info, Error> {
    spend(&mut 0, limits, bytes(units))?;
    Ok(info(&begin(units, limits)?.sequence))
}

/// The first picture.
///
/// # Errors
/// As [`Error`] says. What of a picture is damaged or not there is grey, and [`Picture::complete`] says so.
pub fn decode(units: &[&[u8]], limits: Limits) -> Result<Picture, Error> {
    decode_metered(units, limits, &mut 0)
}

/// [`decode`]; it also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(units: &[&[u8]], limits: Limits, work: &mut u64) -> Result<Picture, Error> {
    *work = 0;
    spend(work, limits, bytes(units))?;
    let Said { sequence, settings, number, before } = begin(units, limits)?;
    let format = sequence.format;
    let samples = u64::from(sequence.size.0).saturating_mul(sequence.size.1.into());
    spend(work, limits, samples.saturating_mul(SAMPLE_WORK))?;
    let mut map = Map::new(&sequence, &settings)?;
    let mut planes = blank(format, &map)?;
    let mut numbers = Numbers::new()?;
    let mut carried = tree::Carried::default();
    let (mut some, mut wrong) = (false, None);
    let mut damaged = false;
    for (kind, data) in units.iter().skip(before).filter_map(open) {
        if kind >= kind::NO_SLICE {
            continue;
        }
        let data = plain(data)?;
        let mut bits = Bits::new(&data);
        let own = slice::begin(&mut bits, kind).and_then(|(first, own)| {
            // (What begins now is another picture.)
            if first && (some || damaged) {
                return Ok(None);
            }
            if own != number {
                return Err(Error::Corrupt("a slice with other settings"));
            }
            slice::read(&mut bits, (kind, first), (&sequence, &settings, &map.grid), carried.slice)
                .map(Some)
        });
        let done = match own {
            Ok(None) => break,
            Ok(Some((from, dependent, slice))) => {
                carried.slice = Some(slice);
                some = true;
                let rest = data.get(bits.next_byte()..).unwrap_or_default();
                tree::slice(
                    (&sequence, &settings),
                    (slice, from, dependent),
                    Cabac::new(rest),
                    (&mut map, &mut planes, &mut numbers),
                    &mut carried,
                )
            }
            Err(why) => Err(why),
        };
        match done {
            Ok(()) => {}
            Err(Error::OutOfMemory) => return Err(Error::OutOfMemory),
            Err(why) => {
                damaged = true;
                // (Those that depend on it have nothing to go on from.)
                carried = tree::Carried::default();
                wrong = wrong.or(Some(why));
            }
        }
    }
    if !some {
        return Err(wrong.unwrap_or(Error::Truncated));
    }
    let depths = (format.depth, format.colour_depth);
    edges::filter(&map, &mut planes, depths, format.halved, settings.colour_steps);
    offsets::add(&map, &mut planes, depths, format.halved)?;
    let complete = !damaged && map.squares.iter().all(|own| own.slice.is_some());
    let mut out: Vec<Layer> = Vec::new();
    out.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for (number, plane) in (0..3usize).zip(planes.iter()).filter(|(_, own)| !own.samples.is_empty())
    {
        out.push(cut(plane, &sequence, format.shifts(number))?);
    }
    let Info { width, height, format } = info(&sequence);
    Ok(Picture { width, height, format, planes: out, complete })
}

/// Planes of nothing yet: the middle of all levels.
fn blank(format: Format, map: &Map) -> Result<[Plane; 3], Error> {
    let one = |number: usize| {
        if number > 0 && format.grey {
            return Ok(Plane { samples: Vec::new(), stride: 0 });
        }
        let depth = if number == 0 { format.depth } else { format.colour_depth };
        let (x_by, y_by) = format.shifts(number);
        let side = |count: u32, by: u32| size(count.wrapping_shl(map.grid.side).wrapping_shr(by));
        let (stride, rows) = (side(map.grid.across, x_by), side(map.grid.down, y_by));
        let middle = 1u16.wrapping_shl(u32::from(depth).wrapping_sub(1));
        let samples = many(stride.checked_mul(rows).ok_or(Error::OutOfMemory)?, middle)?;
        Ok(Plane { samples, stride })
    };
    Ok([one(0)?, one(1)?, one(2)?])
}

/// What of a plane is shown.
fn cut(plane: &Plane, sequence: &Sequence, (x_by, y_by): (u32, u32)) -> Result<Layer, Error> {
    let [left, _, above, _] = sequence.hidden;
    let shown = sequence.shown();
    let side = |v: u32, by: u32| size(v.wrapping_add(by).wrapping_shr(by));
    let (width, height) = (side(shown.0, x_by), side(shown.1, y_by));
    let mut samples: Vec<u16> = Vec::new();
    samples
        .try_reserve_exact(width.checked_mul(height).ok_or(Error::OutOfMemory)?)
        .map_err(|_e| Error::OutOfMemory)?;
    let (left, above) = (size(left.wrapping_shr(x_by)), size(above.wrapping_shr(y_by)));
    for row in plane.samples.chunks_exact(plane.stride.max(1)).skip(above).take(height) {
        samples.extend_from_slice(row.get(left..left.saturating_add(width)).unwrap_or_default());
    }
    Ok(Layer { width, height, samples })
}

#[cfg(test)]
mod tests {
    use super::{Error, Limits, bytes, check, open};
    use crate::bits::Bits;
    use crate::sets::Sequence;
    use crate::sets::tests::sequence;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the HEVC data is truncated"),
            (Error::Unsupported("x"), "unsupported HEVC picture: x"),
            (Error::Corrupt("x"), "corrupt HEVC picture: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 HEVC picture is larger than the limits allow",
            ),
            (Error::WorkLimit, "the HEVC picture needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the HEVC picture"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }

    #[test]
    fn units_are_paid_for() {
        assert_eq!(bytes(&[]), 0);
        // (Each has a start of up to four bytes.)
        assert_eq!(bytes(&[&[0; 3], &[]]), (3 + 4 + 4) * 64);
    }

    #[test]
    fn units_of_other_layers_are_passed_over() {
        // The kind, and the layer: a bit of the first byte, and five of the second.
        assert_eq!(open(&&[0x42, 0x01, 7][..]), Some((33, &[7][..])));
        for other in [[0x43, 0x01, 7], [0x42, 0x09, 7], [0x43, 0x09, 7]] {
            assert_eq!(open(&&other[..]), None, "{other:?}");
        }
        assert_eq!(open(&&[0x42][..]), None);
    }

    #[test]
    fn what_is_not_shown_counts_where_it_is_much() {
        let checked = |size, hidden, max_side| {
            let data = sequence(size, hidden, "u0 0");
            let own = Sequence::read(&mut Bits::new(&data)).unwrap().1;
            check(&own, Limits { max_side, ..Limits::default() })
        };
        let too_large = |width, height| Err(Error::TooLarge { width, height });
        // 63 of a side are little, and 64 are not; and if it is much of one side, both are as they are stored.
        for (hidden, most, wanted) in [
            ([0, 63, 0, 0], 193, Ok(())),
            ([0, 63, 0, 0], 192, too_large(193, 128)),
            ([0, 64, 0, 0], 255, too_large(256, 128)),
            ([0, 64, 0, 0], 256, Ok(())),
            ([0, 63, 0, 64], 255, too_large(256, 128)),
            ([0, 64, 0, 63], 255, too_large(256, 128)),
        ] {
            assert_eq!(checked((256, 128), hidden, most), wanted, "{hidden:?} {most}");
        }
    }
}
