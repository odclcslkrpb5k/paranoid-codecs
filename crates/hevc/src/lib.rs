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
//! A decoder of HEVC video, and of single pictures, as those of HEIC, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics,
//! every limit enforced and all work paid for before it is done.
//!
//! A [`Run`] is given the samples of a film and gives any of its pictures, decoding only what that one is made of. For a picture that is made
//! of no other, [`probe`] says what a picture is, and [`decode`] gives its planes: how light it is, and two colours, as they are stored.
//! What of it is damaged or not there is grey, and [`Picture::complete`] says so.
//!
//! What is stored are units, each without what tells where it begins; [`units`] finds them in a stream. Sections (§) and
//! tables are those of ITU-T H.265 (08/2021).

mod bits;
mod blend;
mod cabac;
mod coded;
mod crew;
mod edges;
mod frame;
mod grid;
mod heads;
#[cfg(test)]
mod made;
mod make;
mod offsets;
mod parallel;
mod picture;
mod predict;
mod residual;
mod rows;
mod run;
mod sets;
mod slice;
mod transform;
mod tree;
mod vectors;
mod weights;
mod works;

pub use coded::{Coded, CodedSlice, Kept, Kind, Reference, SliceHeader};
pub use heads::{Head, Heads, Unit};
pub use run::{Needs, Run, Said, cut};
pub use sets::{
    ColourSteps, MadeOf, Others, Profile, Range, Scaling, Screen, Sequence, Settings, Stored,
    Strengths, Tiles,
};
pub use weights::{Weight, Weights};

use bits::{Bits, plain};
use frame::{Frame, Planes};
use picture::{By, Reading, Spare};
use rows::Makers;
use slice::kind;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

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
    /// It was told to stop.
    Stopped,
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
            Self::Stopped => f.write_str("the HEVC picture was not wanted any longer"),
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
    /// Whether samples of one can be put in the place of those of another.
    fn is_like(&self, other: &Self) -> bool {
        let of = |own: &Self| (own.depth, own.colour_depth, own.grey, own.halved);
        of(self) == of(other)
    }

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
    /// How wide a pixel is, and how high, if that is said.
    pub pixel: Option<(u32, u32)>,
    /// Pictures a second, as a fraction, if that is said.
    pub rate: Option<(u32, u32)>,
}

/// The samples of a plane, a row after the other.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Samples {
    /// Of 8 bits.
    Narrow(Vec<u8>),
    /// Of as many as [`Format`] says, if light or colours have more than 8.
    Wide(Vec<u16>),
}

impl Samples {
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Narrow(own) => own.len(),
            Self::Wide(own) => own.len(),
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// One plane of a picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub width: usize,
    pub height: usize,
    pub samples: Samples,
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

/// A picture where it was decoded: no sample is copied. As long as it is there, a [`Run`] can make no other in its place, and it takes room
/// that [`Limits::max_pixels`] does not count once the run has let go of it: so it should go before the next picture is asked for, or soon after.
#[derive(Clone)]
pub struct Still {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    /// Whether all of it was there.
    pub complete: bool,
    frame: Arc<Frame>,
    parts: [Part; 3],
}

impl std::fmt::Debug for Still {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut own = f.debug_struct("Still");
        own.field("width", &self.width).field("height", &self.height).finish_non_exhaustive()
    }
}

/// Samples in a line, of 8 bits or of more, as [`Samples`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Row<'a> {
    Narrow(&'a [u8]),
    Wide(&'a [u16]),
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
    renew(&mut v, len, one)?;
    Ok(v)
}

/// The same, in the memory of another list.
fn renew<T: Clone>(own: &mut Vec<T>, len: usize, one: T) -> Result<(), Error> {
    own.clear();
    own.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    own.resize(len, one);
    Ok(())
}

/// One that several have. Std ends the program where there is no memory for that: so as much is tried first, and given back. Another thread may
/// take it meanwhile, which makes such an end unlikely, and not impossible.
fn shared<T>(own: T) -> Result<Arc<T>, Error> {
    let mut trial = Vec::<T>::new();
    // (Itself, and besides it two counts, which are less than any that is shared here.)
    trial.try_reserve_exact(2).map_err(|_e| Error::OutOfMemory)?;
    // Seen from outside, or the compiler may leave out an allocation nothing uses.
    std::hint::black_box(&mut trial);
    drop(trial);
    Ok(Arc::new(own))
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

/// What a unit is and what is in it, unless it is of a layer that others need not have (§7.3.1.2), or of a kind that nothing is said of yet: those
/// are to be passed over (Table 7-1).
fn open<'a>(unit: &&'a [u8]) -> Option<(u8, &'a [u8])> {
    let (&[first, second], rest) = unit.split_first_chunk::<2>()?;
    let layer = first & 1 != 0 || second >= 8;
    let kind = first.wrapping_shr(1) & 63;
    (!layer && !matches!(kind, 10..=15 | 22..=31)).then_some((kind, rest))
}

/// What is said before the first slice.
struct Begin {
    sequence: Sequence,
    settings: Settings,
    /// The number of these, and how many units there were before the slice.
    number: usize,
    before: usize,
}

/// Reads all up to the first slice.
fn begin(all: &[&[u8]], limits: Limits) -> Result<Begin, Error> {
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
                    sequences.fill(None);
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
                    settings.fill(None);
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
                return Ok(Begin { sequence, settings: own, number, before });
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
    let sets::Screen { pixel, rate, .. } = sequence.screen;
    Info { width, height, format: sequence.format, pixel, rate }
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
    metered(units, limits, work, 1)
}

/// [`decode_metered`] on up to `threads` threads (the `threads` feature), which are gone when it returns. The picture, the error and the
/// work are the same. Only making the samples of what was read is shared.
///
/// # Errors
/// As [`decode`].
#[cfg(feature = "threads")]
pub fn decode_metered_threads(
    units: &[&[u8]],
    limits: Limits,
    work: &mut u64,
    threads: std::num::NonZeroUsize,
) -> Result<Picture, Error> {
    metered(units, limits, work, threads.get())
}

fn metered(
    units: &[&[u8]],
    limits: Limits,
    work: &mut u64,
    threads: usize,
) -> Result<Picture, Error> {
    *work = 0;
    spend(work, limits, bytes(units))?;
    let Begin { sequence, settings, number, before } = begin(units, limits)?;
    let samples = u64::from(sequence.size.0).saturating_mul(sequence.size.1.into());
    spend(work, limits, samples.saturating_mul(SAMPLE_WORK))?;
    let frame = Frame::new(&sequence, 0, None)?;
    let by = By { sequence: &sequence, settings: &settings, number, others: None, old: &frame.old };
    let mut reading = Reading::new(&by, Spare::default())?;
    for (kind, data) in units.iter().skip(before).filter_map(open) {
        if !reading.whole_unit(&by, kind, data)? {
            break;
        }
    }
    let told = reading.end(&by)?;
    let rows = told.rows();
    let mut jobs = Vec::new();
    let threads = threads.min(size(rows)).max(1);
    jobs.try_reserve_exact(threads).map_err(|_e| Error::OutOfMemory)?;
    jobs.resize_with(threads, || (Makers::default(), Ok(())));
    let next = AtomicU32::new(0);
    parallel::run(&mut jobs, |(makers, done)| {
        loop {
            let row = next.fetch_add(1, Ordering::Relaxed);
            if row >= rows {
                return;
            }
            *done = done.and(told.make(&by, &frame, row, makers));
        }
    });
    for (_, done) in jobs {
        done?;
    }
    let _it_is_empty = frame.is_whole.set(told.is_whole);
    shown(shared(frame)?, &sequence)
}

/// Copies what is to be seen of a frame.
fn shown(frame: Arc<Frame>, sequence: &Sequence) -> Result<Picture, Error> {
    let is_whole = frame.is_whole.get() == Some(&true);
    Still::of(frame, sequence, is_whole).picture()
}

impl Still {
    fn of(frame: Arc<Frame>, sequence: &Sequence, complete: bool) -> Self {
        let parts = [0, 1, 2].map(|plane| Part::of(sequence, frame.shape.format.shifts(plane)));
        let Info { width, height, format, .. } = info(sequence);
        Self { width, height, format, complete, frame, parts }
    }

    /// How many planes there are: how light it is, and then the two colours, unless there are none.
    #[must_use]
    pub fn planes(&self) -> usize {
        self.frame.shape.count()
    }

    /// How many samples a plane has across and down; none if there is no such plane.
    #[must_use]
    pub fn size(&self, plane: usize) -> (usize, usize) {
        if plane >= self.planes() {
            return (0, 0);
        }
        self.parts.get(plane).map_or((0, 0), |own| (own.width, own.height))
    }

    /// The samples of a row of a plane; none if there is no such row.
    /// (Several threads may ask at once.)
    #[must_use]
    pub fn row(&self, plane: usize, y: usize) -> Row<'_> {
        let is_there = y < self.size(plane).1;
        let own = self.parts.get(plane).filter(|_| is_there).copied().unwrap_or_default();
        let (y, to) = (y.saturating_add(own.above), own.left.saturating_add(own.width));
        match &self.frame.planes {
            Planes::Narrow(bands) => {
                Row::Narrow(bands.line(plane, y).get(own.left..to).unwrap_or_default())
            }
            Planes::Wide(bands) => {
                Row::Wide(bands.line(plane, y).get(own.left..to).unwrap_or_default())
            }
        }
    }

    /// A copy of it, that takes no part in what a [`Run`] holds.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn picture(&self) -> Result<Picture, Error> {
        let mut planes: Vec<Layer> = Vec::new();
        planes.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
        for number in 0..self.planes() {
            let (width, height) = self.size(number);
            let count = width.checked_mul(height).ok_or(Error::OutOfMemory)?;
            let samples = if self.frame.shape.is_wide() {
                let mut all = Vec::new();
                all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
                for y in 0..height {
                    if let Row::Wide(own) = self.row(number, y) {
                        all.extend_from_slice(own);
                    }
                }
                Samples::Wide(all)
            } else {
                let mut all = Vec::new();
                all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
                for y in 0..height {
                    if let Row::Narrow(own) = self.row(number, y) {
                        all.extend_from_slice(own);
                    }
                }
                Samples::Narrow(all)
            };
            planes.push(Layer { width, height, samples });
        }
        let Self { width, height, format, complete, .. } = *self;
        Ok(Picture { width, height, format, planes, complete })
    }
}

/// What of a plane is shown.
#[derive(Clone, Copy, Default)]
struct Part {
    left: usize,
    above: usize,
    width: usize,
    height: usize,
}

impl Part {
    fn of(sequence: &Sequence, (x_by, y_by): (u32, u32)) -> Self {
        let [left, _, above, _] = sequence.hidden;
        let shown = sequence.shown();
        let side = |v: u32, by: u32| size(v.wrapping_add(by).wrapping_shr(by));
        let (width, height) = (side(shown.0, x_by), side(shown.1, y_by));
        let (left, above) = (size(left.wrapping_shr(x_by)), size(above.wrapping_shr(y_by)));
        Self { left, above, width, height }
    }
}

#[cfg(test)]
mod tests {
    use super::{Error, Limits, Row, Samples, Still, bytes, check, open};
    use crate::bits::Bits;
    use crate::frame::{Frame, LATE, Planes};
    use crate::sets::Sequence;
    use crate::sets::tests::sequence;
    use std::sync::Arc;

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

    /// Each sample says where it is stored: what is shown begins behind what is hidden at the left and above, and ends before the rest.
    #[test]
    fn what_is_hidden_is_not_in_a_picture() {
        let (left, right, above, below) = (3u8, 5, 9, 2);
        let data = sequence((128, 64), [left, right, above, below].map(u32::from), "u0 0");
        let own = Sequence::read(&mut Bits::new(&data)).unwrap().1;
        let frame = Frame::new(&own, 0, None).unwrap();
        let Planes::Narrow(bands) = &frame.planes else { panic!("8 bits") };
        let mut line = 0u8.wrapping_sub(u8::try_from(LATE).unwrap());
        for band in 0..64usize.div_ceil(1 << own.blocks.1) {
            let mut room = bands.room(band);
            for row in room[0].chunks_mut(128) {
                for (x, slot) in (0u8..).zip(row) {
                    *slot = line.wrapping_mul(16).wrapping_add(x);
                }
                line = line.wrapping_add(1);
            }
            bands.put(band, room);
        }
        let still = Still::of(Arc::new(frame), &own, true);
        assert_eq!((still.width, still.height, still.size(0)), (120, 53, (120, 53)));
        let row = |y: u8| -> Vec<u8> {
            let first = y.wrapping_add(above).wrapping_mul(16).wrapping_add(left);
            (0..120).map(|x| first.wrapping_add(x)).collect()
        };
        let mut all = Vec::new();
        for y in 0..53 {
            assert_eq!(still.row(0, y.into()), Row::Narrow(&row(y)), "{y}");
            all.extend(row(y));
        }
        assert_eq!(still.row(0, 53), Row::Narrow(&[]));
        assert_eq!(still.picture().unwrap().planes[0].samples, Samples::Narrow(all));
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
