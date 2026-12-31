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
//! Motion JPEG: films of which each picture is a JPEG, or two, one for every other line. Digital cameras recorded so for years, and so did the
//! cards that brought television into computers. Held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and work is counted before it
//! is done. Each picture stands for itself, so any can be had at once, and several by several threads.

mod stored;

use paranoid_jpeg::{ColorSpace, Planes};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use stored::Stored;

/// Why a picture could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before there was a picture.
    Truncated,
    /// A valid film this decoder does not handle.
    Unsupported(&'static str),
    /// Not valid.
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
            Self::Truncated => f.write_str("the Motion JPEG picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported Motion JPEG film: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt Motion JPEG film: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} Motion JPEG picture is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the Motion JPEG picture needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the Motion JPEG picture"),
            Self::Stopped => f.write_str("the Motion JPEG picture is wanted no more"),
        }
    }
}

impl std::error::Error for Error {}

impl From<paranoid_jpeg::Error> for Error {
    fn from(own: paranoid_jpeg::Error) -> Self {
        match own {
            paranoid_jpeg::Error::Truncated => Self::Truncated,
            paranoid_jpeg::Error::Unsupported(what) => Self::Unsupported(what),
            paranoid_jpeg::Error::Corrupt(what) => Self::Corrupt(what),
            paranoid_jpeg::Error::TooLarge { width, height } => Self::TooLarge { width, height },
            paranoid_jpeg::Error::WorkLimit => Self::WorkLimit,
            paranoid_jpeg::Error::OutOfMemory => Self::OutOfMemory,
        }
    }
}

/// Caps applied before anything is allocated or decoded, for each picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// In units of about a nanosecond.
    pub max_work: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_side: 16384, max_pixels: 1 << 27, max_work: 20_000_000_000 }
    }
}

/// Which lines of a picture are stored first, if it is stored as two fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    /// The first of all, and then every other one.
    Top,
    /// The second, and then every other one.
    Bottom,
}

/// What the planes of a picture are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colours {
    /// One plane, of brightness.
    Grey,
    /// Brightness, blue less that, and red less that, by the numbers of ITU-R BT.601.
    YCbCr,
    /// Red, green and blue.
    Rgb,
}

/// What a picture is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub colours: Colours,
    /// For how many pixels side by side, and for how many above each other, there is one sample in the second plane and the third: 1, 2 or 4.
    /// It stands for the middle of them.
    pub each: (u32, u32),
    /// Samples use all of their range, 0 to 255; or else black is 16 and white 235, as television has it.
    pub is_full: bool,
    /// Which lines are of the first field, and so of an earlier time; `None` if all are of one time.
    pub first: Option<First>,
    /// There is a plane that says how opaque each pixel is.
    pub has_alpha: bool,
}

/// One plane of a picture.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plane {
    width: usize,
    height: usize,
    stride: usize,
    /// Where the first line begins.
    from: usize,
    samples: Vec<u8>,
}

impl Plane {
    #[must_use]
    pub fn width(&self) -> usize {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> usize {
        self.height
    }

    /// How many samples it is from the beginning of a line to that of the next.
    #[must_use]
    pub fn stride(&self) -> usize {
        self.stride
    }

    /// All samples, from the first of the first line on: what is past the width of each line, and past the last, means nothing.
    #[must_use]
    pub fn samples(&self) -> &[u8] {
        self.samples.get(self.from..).unwrap_or_default()
    }

    /// The samples of a line; none if there is no such line.
    #[must_use]
    pub fn line(&self, number: usize) -> &[u8] {
        if number >= self.height {
            return &[];
        }
        let from = self.from.saturating_add(number.saturating_mul(self.stride));
        self.samples.get(from..from.saturating_add(self.width)).unwrap_or_default()
    }
}

/// A picture, as it is stored: nothing is turned into other colours, and planes keep their size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub info: Info,
    /// One for [`Colours::Grey`], or else three.
    pub planes: Vec<Plane>,
    /// How opaque each pixel is, up to 255.
    pub alpha: Option<Plane>,
    /// All of it was there and could be read.
    pub complete: bool,
    /// What it took of [`Limits::max_work`].
    pub work: u64,
}

/// How one JPEG, or each of two fields, has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Shape {
    width: u32,
    height: u32,
    colours: Colours,
    each: (u32, u32),
}

impl Shape {
    fn of(info: &paranoid_jpeg::Info) -> Result<Self, Error> {
        let colours = match info.color_space() {
            ColorSpace::Grey => Colours::Grey,
            ColorSpace::YCbCr => Colours::YCbCr,
            ColorSpace::Rgb => Colours::Rgb,
            ColorSpace::Cmyk | ColorSpace::Ycck => {
                return Err(Error::Unsupported("colours of ink"));
            }
        };
        let odd = Error::Unsupported("planes of odd sizes");
        let mut each = (1, 1);
        if let [bright, blue, red] = info.components.as_slice() {
            let ratio = |all: u8, one: u8| {
                let is_even = all.checked_rem(one) == Some(0);
                all.checked_div(one).filter(|own| is_even && matches!(own, 1 | 2 | 4)).ok_or(odd)
            };
            each = (ratio(bright.h, blue.h)?.into(), ratio(bright.v, blue.v)?.into());
            if (red.h, red.v) != (blue.h, blue.v) {
                return Err(odd);
            }
        }
        Ok(Self { width: info.width, height: info.height, colours, each })
    }

    /// Whether another is a second one of the same kind: a field or, of Avid's, alpha.
    fn is_like(self, other: &Self) -> bool {
        (self.width, self.height) == (other.width, other.height)
    }
}

/// What a sample holds.
struct Found<'a> {
    info: Info,
    /// The JPEGs of the picture, one or two; and as many of its alpha, or none.
    colour: Vec<Stored<'a>>,
    alpha: Vec<Stored<'a>>,
    /// The second field is not there, and the lines of the first stand for it.
    is_lone: bool,
    /// How many lines are left out above the picture.
    above: u32,
}

/// The parts of a sample one after the other.
struct Parts<'a> {
    sample: &'a [u8],
    at: Option<usize>,
    is_apple: bool,
    limits: paranoid_jpeg::Limits,
}

impl<'a> Parts<'a> {
    fn next(&mut self) -> Result<Option<(Stored<'a>, Shape)>, Error> {
        let Some(at) = self.at.take() else { return Ok(None) };
        let own = if self.is_apple {
            let (own, next) = stored::apple(self.sample, at)?;
            self.at = next.filter(|next| *next > at);
            own
        } else {
            let Some((own, next)) = stored::next(self.sample, at)? else { return Ok(None) };
            self.at = Some(next);
            own
        };
        let shape = Shape::of(&paranoid_jpeg::probe(&own.data, self.limits)?)?;
        Ok(Some((own, shape)))
    }

    /// The next one, if it is like another. What is damaged is taken for one that is not there.
    fn like(&mut self, other: Shape) -> Result<Option<Stored<'a>>, Error> {
        match self.next() {
            Ok(own) => {
                Ok(own.filter(|(_, own)| own.is_like(&other) && *own == other).map(|own| own.0))
            }
            Err(Error::OutOfMemory) => Err(Error::OutOfMemory),
            Err(_) => Ok(None),
        }
    }
}

/// `own`, at the end of `all`.
fn push<T>(all: &mut Vec<T>, own: T) -> Result<(), Error> {
    all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    all.push(own);
    Ok(())
}

/// The most lines that Avid's programs store above a picture, and some more: they were 10 and 16 in the films that were looked at.
const MOST_ABOVE: u32 = 32;

/// Whether a height is at least three quarters of that of the film. (Films say 480 where 486 lines are stored, and the other way round; half of them is
/// a field.)
fn is_about(height: u32, film: u32) -> bool {
    height.saturating_mul(4) >= film.saturating_mul(3)
}

/// Decodes pictures.
#[derive(Clone, Copy, Debug)]
pub struct Decoder {
    limits: Limits,
    size: Option<(u32, u32)>,
    first: Option<First>,
}

impl Decoder {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self { limits, size: None, first: None }
    }

    /// The width and height of pictures as the film has them. It tells fields from whole pictures, and which lines of Avid's films are no part of
    /// the picture: a player should always say it.
    #[must_use]
    pub fn in_film(self, width: u32, height: u32) -> Self {
        let size = (width > 0 && height > 0).then_some((width, height));
        Self { size, ..self }
    }

    /// Which lines are stored first, where the film says so, whatever a sample says itself.
    #[must_use]
    pub fn with_first(self, first: First) -> Self {
        Self { first: Some(first), ..self }
    }

    fn jpeg_limits(&self) -> paranoid_jpeg::Limits {
        let Limits { max_side, max_pixels, max_work } = self.limits;
        paranoid_jpeg::Limits { max_side, max_pixels, max_work }
    }

    /// What a sample of a film says of its picture. Its markers are read, and nothing is decoded.
    ///
    /// # Errors
    /// Why it cannot be decoded.
    pub fn info(&self, sample: &[u8]) -> Result<Info, Error> {
        Ok(self.find(sample)?.info)
    }

    fn find<'a>(&self, sample: &'a [u8]) -> Result<Found<'a>, Error> {
        let is_apple = stored::is_apple(sample);
        let limits = self.jpeg_limits();
        let mut parts = Parts { sample, at: Some(0), is_apple, limits };
        let Some((own, shape)) = parts.next()? else {
            return Err(Error::Corrupt("a sample without a picture"));
        };
        let (field, avid, is_narrow) = (own.field, own.avid, own.is_narrow);
        let woven = shape.height.saturating_mul(2);
        // Half as high as the film is: a field, though the other may be missing. Without the film's word, two of a kind are fields.
        let is_field = self.size.map(|(wide, high)| {
            !is_about(shape.height, high) && is_about(woven, high) && is_about(shape.width, wide)
        });
        let (mut colour, mut alpha) = (Vec::new(), Vec::new());
        push(&mut colour, own)?;
        if is_field != Some(false)
            && let Some(second) = parts.like(shape)?
        {
            push(&mut colour, second)?;
        }
        let is_whole = colour.len() == 1;
        let is_lone = is_whole && is_field == Some(true);
        if avid.is_some() && !is_lone {
            for _ in 0..colour.len() {
                if let Some(own) = parts.like(shape)? {
                    push(&mut alpha, own)?;
                }
            }
        }
        if alpha.len() != colour.len() {
            alpha.clear();
        }
        let height = if is_whole && !is_lone { shape.height } else { woven };
        if height > self.limits.max_side
            || u64::from(height).saturating_mul(shape.width.into()) > self.limits.max_pixels
        {
            return Err(Error::TooLarge { width: shape.width, height });
        }
        // Avid stores some lines that come before the picture, with what television sends there; the film's height is without them.
        let above = self.size.map_or(0, |(_, film)| height.saturating_sub(film));
        // (Only as many as leave the other planes whole, and fields where they are.)
        let above = above & !shape.each.1.saturating_mul(2).saturating_sub(1);
        let above = if avid.is_some() && above <= MOST_ABOVE { above } else { 0 };

        let first = self.first.or(match (field, avid) {
            (Some(1), _) => Some(First::Top),
            (Some(_), _) | (None, Some(1)) => Some(First::Bottom),
            _ => None,
        });
        let first = first.unwrap_or(First::Top);
        let info = Info {
            width: shape.width,
            height: height.saturating_sub(above),
            colours: shape.colours,
            each: shape.each,
            is_full: !is_narrow,
            first: (!is_whole).then_some(first),
            has_alpha: !alpha.is_empty(),
        };
        Ok(Found { info, colour, alpha, is_lone, above })
    }

    /// The picture of a sample. `stop` may be set by another thread: it is heard within a row of blocks.
    ///
    /// # Errors
    /// Why there is none. Of what is damaged there is what could be read, and [`Picture::complete`] is false.
    pub fn picture(&self, sample: &[u8], stop: &AtomicBool) -> Result<Picture, Error> {
        self.picture_in(sample, stop, None)
    }

    /// [`Self::picture`], in the memory of one that is wanted no more. What was in it makes no difference.
    ///
    /// # Errors
    /// As [`Self::picture`]; the memory is given back then.
    pub fn picture_in(
        &self,
        sample: &[u8],
        stop: &AtomicBool,
        room: Option<Picture>,
    ) -> Result<Picture, Error> {
        // (Markers are looked for in all of it, and then read again.)
        let mut work = u64::try_from(sample.len()).unwrap_or(u64::MAX).saturating_mul(LOOK_WORK);
        if work > self.limits.max_work {
            return Err(Error::WorkLimit);
        }
        let found = self.find(sample)?;
        let mut room = Room::of(room)?;
        let (planes, mut complete) =
            self.make(&found, &found.colour, stop, (&mut room, &mut work))?;
        let mut alpha = None;
        if found.info.has_alpha {
            let (own, is_whole) = self.make(&found, &found.alpha, stop, (&mut room, &mut work))?;
            complete &= is_whole;
            alpha = own.into_iter().next();
            // It is stored the other way round: how much is seen of what is behind.
            for own in alpha.iter_mut().flat_map(|own| &mut own.samples) {
                *own = !*own;
            }
        }
        Ok(Picture { info: found.info, planes, alpha, complete, work })
    }

    /// The planes of a picture, or of its alpha, out of one JPEG or two; and whether nothing was missing.
    fn make(
        &self,
        found: &Found<'_>,
        stored: &[Stored<'_>],
        stop: &AtomicBool,
        (room, work): (&mut Room, &mut u64),
    ) -> Result<(Vec<Plane>, bool), Error> {
        let mut one = |own: &Stored<'_>, room: &mut Room| -> Result<Planes, Error> {
            let mut limits = self.jpeg_limits();
            limits.max_work = limits.max_work.saturating_sub(*work);
            let room = room.take();
            paranoid_jpeg::planes(&own.data, limits, work, stop, room)?.ok_or(Error::Stopped)
        };
        let [first, others @ ..] = stored else { return Err(Error::Truncated) };
        let own = one(first, room)?;
        let is_woven = !others.is_empty() || found.is_lone;
        let mut complete = own.complete;
        let mut planes = Vec::new();
        if !is_woven {
            for (number, own) in (0..usize::MAX).zip(own.planes) {
                let plane = Plane {
                    width: own.width,
                    height: own.height,
                    stride: own.stride,
                    from: 0,
                    samples: own.samples,
                };
                push(&mut planes, found.cut(plane, number))?;
            }
            return Ok((planes, complete));
        }
        // (A second field that cannot be read at all is as good as one that is not there.)
        let mut second = None;
        if let [other, ..] = others {
            match one(other, room) {
                Ok(own) => second = Some(own),
                Err(
                    ended @ (Error::Stopped
                    | Error::OutOfMemory
                    | Error::WorkLimit
                    | Error::TooLarge { .. }),
                ) => return Err(ended),
                Err(Error::Truncated | Error::Corrupt(_) | Error::Unsupported(_)) => {}
            }
        }
        complete &= second.as_ref().is_some_and(|own| own.complete);
        let mut others = second.iter().flat_map(|own| &own.planes);
        for (number, own) in (0..usize::MAX).zip(&own.planes) {
            if stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            let other = others.next().unwrap_or(own);
            let is_top = found.info.first != Some(First::Bottom);
            let (top, bottom) = if is_top { (own, other) } else { (other, own) };
            let samples = room.woven.pop().unwrap_or_default();
            push(&mut planes, found.cut(woven(top, bottom, samples, work)?, number))?;
        }
        // (The fields' own memory is for those of the next picture.)
        for own in own.planes.into_iter().chain(second.into_iter().flat_map(|own| own.planes)) {
            push(&mut room.fields, own.samples)?;
        }
        Ok((planes, complete))
    }
}

/// Work for each byte of a sample before anything is decoded.
const LOOK_WORK: u64 = 2;
/// How many samples are copied for a unit of work.
const COPIED: usize = 8;

/// Two fields, line by line.
fn woven(
    top: &paranoid_jpeg::Plane,
    bottom: &paranoid_jpeg::Plane,
    mut samples: Vec<u8>,
    work: &mut u64,
) -> Result<Plane, Error> {
    let (width, height) = (top.width, top.height.saturating_mul(2));
    let long = width.saturating_mul(height);
    samples.clear();
    samples.try_reserve_exact(long).map_err(|_e| Error::OutOfMemory)?;
    *work = work.saturating_add(u64::try_from(long / COPIED).unwrap_or(u64::MAX));
    let lines = |own: &paranoid_jpeg::Plane| own.stride.max(1);
    let both = top.samples.chunks(lines(top)).zip(bottom.samples.chunks(lines(bottom)));
    for (upper, lower) in both.take(top.height) {
        samples.extend_from_slice(upper.get(..width).unwrap_or_default());
        samples.extend_from_slice(lower.get(..width).unwrap_or_default());
    }
    Ok(Plane { width, height, stride: width, from: 0, samples })
}

impl Found<'_> {
    /// A plane without the lines above the picture, and as high as it.
    fn cut(&self, own: Plane, number: usize) -> Plane {
        let each = if number > 0 { self.info.each.1 } else { 1 };
        let lines = |own: u32| usize::try_from(own.div_ceil(each.max(1))).unwrap_or(0);
        let from = lines(self.above).saturating_mul(own.stride);
        Plane { height: lines(self.info.height).min(own.height), from, ..own }
    }
}

/// Memory that is wanted no more.
#[derive(Default)]
struct Room {
    /// Of planes that were put together out of fields, the last first.
    woven: Vec<Vec<u8>>,
    /// Of what JPEGs are decoded into.
    fields: Vec<Vec<u8>>,
}

impl Room {
    fn of(own: Option<Picture>) -> Result<Self, Error> {
        let mut room = Self::default();
        let Some(own) = own else { return Ok(room) };
        let is_woven = own.info.first.is_some();
        for own in own.planes.into_iter().chain(own.alpha) {
            let to = if is_woven { &mut room.woven } else { &mut room.fields };
            push(to, own.samples)?;
        }
        room.woven.reverse();
        Ok(room)
    }

    /// What there is for a JPEG.
    fn take(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.fields)
    }
}
