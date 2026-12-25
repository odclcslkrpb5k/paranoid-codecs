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
//! An AVIF decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every limit enforced and all
//! work paid for before it is done.
//!
//! [`probe`] says what a file holds, [`decode`] gives the picture to show and [`decode_light`] the same as light, which
//! may be brighter than white. A file is boxes (ISO/IEC 14496-12) that say which of its items is the picture, and what
//! is to be done with it (23008-12); `paranoid-av1` reads the frames.

mod boxes;
mod colour;
mod file;
mod film;
mod make;
mod missing;
mod parallel;
mod put;

pub use colour::Colours;
use colour::{BITS, Lamp, ONE, Rows};
use file::{File, Said};
use film::Reel;
use make::Made;
pub use missing::Missing;
use paranoid_av1::Picture;
use paranoid_pixels::Shade;
pub use paranoid_pixels::{Channels, Light, Look, Raster, Size};
use put::Put;
use std::fmt;

/// Units of work a pixel, to make its colours of what is stored; and more for one that is made of light.
const PIXEL_WORK: u64 = 24;
const LIGHT_WORK: u64 = 60;
/// And to put one elsewhere.
const PUT_WORK: u64 = 12;

/// Why an AVIF file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before what is needed for any picture.
    Truncated,
    /// A valid AVIF file this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid AVIF file.
    Corrupt(&'static str),
    /// Larger than the [`Limits`] allow; refused before anything was allocated.
    TooLarge { width: u32, height: u32 },
    /// The work would pass [`Limits::max_work`]; what would is not begun.
    WorkLimit,
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl Error {
    /// Whether it is no fault of the file that something could not be read.
    pub(crate) fn is_limit(self) -> bool {
        matches!(self, Self::TooLarge { .. } | Self::WorkLimit | Self::OutOfMemory)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the AVIF file data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported AVIF file: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt AVIF file: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} AVIF file is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the AVIF file needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the AVIF file"),
        }
    }
}

impl std::error::Error for Error {}

impl From<paranoid_av1::Error> for Error {
    fn from(own: paranoid_av1::Error) -> Self {
        use paranoid_av1::Error as Av1;
        match own {
            Av1::Truncated => Self::Truncated,
            Av1::Unsupported(what) => Self::Unsupported(what),
            Av1::Corrupt(what) => Self::Corrupt(what),
            Av1::TooLarge { width, height } => Self::TooLarge { width, height },
            Av1::WorkLimit => Self::WorkLimit,
            Av1::OutOfMemory => Self::OutOfMemory,
        }
    }
}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

impl Default for Limits {
    /// 2^24 a side, 200 MP (Cartouche's default), and 2^35 units of work (about 34 seconds, for 200 MP with alpha).
    fn default() -> Self {
        Self { max_side: 1 << 24, max_pixels: 200_000_000, max_work: 1 << 35 }
    }
}

/// What a file says of its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// As it is to be shown: turned, and only the part that is to be seen.
    pub width: u32,
    pub height: u32,
    /// Bits a sample.
    pub depth: u8,
    pub grey: bool,
    pub alpha: bool,
    pub colours: Colours,
    /// Whether there may be light brighter than white in it (PQ and HLG).
    pub bright: bool,
    /// Whether there is a film ([`Frames`]), and how often it plays then: 0 is for ever.
    pub plays: Option<u32>,
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    pub raster: Raster,
    /// Why it is not whole, if it is not.
    pub missing: Missing,
}

/// How colours are given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// For sRGB; but as they are stored where there is a [`profile`], which says what they are. The look is that of
    /// pictures with light brighter than white, and of no others.
    Shown(Look),
    /// As they are stored, whatever they are.
    Stored,
}

impl Default for Way {
    fn default() -> Self {
        Self::Shown(Look { exposure: 0.0, soft: true })
    }
}

/// Work and sizes, counted against what is allowed.
#[derive(Debug)]
pub(crate) struct Meter<'w> {
    spent: &'w mut u64,
    limits: Limits,
    /// How many frames may be read at once.
    threads: usize,
}

impl Meter<'_> {
    pub(crate) fn spend(&mut self, units: u64) -> Result<(), Error> {
        let spent = self.spent.saturating_add(units);
        if spent > self.limits.max_work {
            return Err(Error::WorkLimit);
        }
        *self.spent = spent;
        Ok(())
    }

    pub(crate) fn allow(&self, width: u32, height: u32) -> Result<(), Error> {
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > self.limits.max_side || pixels > self.limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }

    /// What a frame may cost of what is left.
    pub(crate) fn frame_limits(&self) -> paranoid_av1::Limits {
        paranoid_av1::Limits {
            max_side: self.limits.max_side,
            max_pixels: self.limits.max_pixels,
            max_work: self.limits.max_work.saturating_sub(*self.spent),
        }
    }
}

pub(crate) fn many<T: Clone>(len: usize, one: T) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    v.resize(len, one);
    Ok(v)
}

/// What is said of the picture's colours: with it, or else in its frames.
fn colours(said: &Said<'_>, format: paranoid_av1::Format) -> Colours {
    let own = (format.primaries, format.transfer, format.matrix, format.full);
    let (primaries, transfer, matrix, full) = said.colours.unwrap_or(own);
    Colours { primaries, transfer, matrix, full }
}

/// What the file says of its picture.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let mut spent = 0;
    let mut meter = Meter { spent: &mut spent, limits, threads: 1 };
    let Some(file) = File::read(data, &mut meter)? else {
        let film = film::probe(data, &mut meter)?;
        let info = film.first;
        meter.allow(info.width, info.height)?;
        let info = Info::new(&film.track.said, info, film.alpha);
        return Ok(Info { plays: Some(film.track.plays), ..info });
    };
    let tracks = film::Track::both(data, &mut meter)?;
    let made = Made::find(&file, file.main, &mut meter)?;
    let said = file.said(file.main, &mut meter)?;
    let alpha = made.alpha(&file, file.main, &mut meter)?.is_some();
    let info = made.probe(&file, &mut meter)?;
    meter.allow(info.width, info.height)?;
    let (width, height) = Put::new((info.width, info.height), &said).0.size();
    let plays = tracks.map(|(track, _)| track.plays);
    Ok(Info { width, height, plays, ..Info::new(&said, info, alpha) })
}

impl Info {
    fn new(said: &Said<'_>, own: paranoid_av1::Info, alpha: bool) -> Self {
        let colours = colours(said, own.format);
        let (depth, grey, bright) = (own.format.depth, own.format.grey, colours.is_bright());
        let (width, height) = (own.width, own.height);
        Self { width, height, depth, grey, alpha, colours, bright, plays: None }
    }
}

/// The ICC profile of the picture's colours, if it has one. It is as the file has it, and not looked at.
///
/// # Errors
/// As [`decode`], for what comes before the picture.
pub fn profile(data: &[u8], limits: Limits) -> Result<Option<&[u8]>, Error> {
    let mut spent = 0;
    let mut meter = Meter { spent: &mut spent, limits, threads: 1 };
    match File::read(data, &mut meter)? {
        Some(file) => Ok(file.said(file.main, &mut meter)?.profile),
        None => Ok(film::Track::both(data, &mut meter)?.and_then(|(track, _)| track.said.profile)),
    }
}

/// The picture to show: grey or RGB, with straight alpha last where there is some.
///
/// # Errors
/// As [`Error`] says. What of a picture is damaged or missing is grey, and [`Image::missing`] says so.
pub fn decode(data: &[u8], limits: Limits) -> Result<Image, Error> {
    decode_metered(data, Way::default(), limits, &mut 0)
}

/// [`decode`], with colours as they are asked for; it also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(
    data: &[u8],
    way: Way,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    metered(data, way, limits, work, 1)
}

/// [`decode_metered`] on up to `threads` threads (the `threads` feature): so many frames of a grid are read at once, and of any
/// picture so many bands of rows are made the colours to show, each on a scoped thread. What it gives and the work it
/// reports are exactly those of [`decode_metered`]. A frame by itself is read on the caller's thread, and where there is no
/// room for threads so is all else.
///
/// It holds as many frames at once, which are together no larger than the limits allow for one. A file whose work goes over
/// the limit may have cost up to `threads` times as much before that is known.
///
/// # Errors
/// As [`decode`].
#[cfg(feature = "threads")]
pub fn decode_metered_threads(
    data: &[u8],
    way: Way,
    limits: Limits,
    work: &mut u64,
    threads: std::num::NonZeroUsize,
) -> Result<Image, Error> {
    metered(data, way, limits, work, threads.get())
}

fn metered(
    data: &[u8],
    way: Way,
    limits: Limits,
    work: &mut u64,
    threads: usize,
) -> Result<Image, Error> {
    *work = 0;
    let mut meter = Meter { spent: work, limits, threads };
    let found = Found::read(data, &mut meter)?;
    found.image(way, &mut meter)
}

/// One picture of a film.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    pub image: Image,
    /// For how long it is shown, in milliseconds.
    pub duration: u32,
}

/// The pictures of a film one after the other, from the first; a file with none has its picture, once. To begin again,
/// make another.
///
/// Each may be made of up to eight before it, which are held: all of them together, and again as many for alpha, are within
/// [`Limits::max_pixels`]. They may be of more sizes than one.
pub struct Frames<D> {
    data: D,
    way: Way,
    limits: Limits,
    spent: u64,
    /// The most each picture may take.
    most: u64,
    /// What reads the film, if it is one.
    reel: Option<Reel>,
    ended: bool,
}

impl<D> fmt::Debug for Frames<D> {
    /// The data is left out: it may be megabytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frames").field("spent", &self.spent).finish_non_exhaustive()
    }
}

impl<D: AsRef<[u8]>> Frames<D> {
    /// The limit of work is for all of them together.
    ///
    /// # Errors
    /// As [`probe`], for what comes before the pictures.
    pub fn new(data: D, way: Way, limits: Limits) -> Result<Self, Error> {
        let mut spent = 0;
        let mut meter = Meter { spent: &mut spent, limits, threads: 1 };
        file::check_begin(data.as_ref())?;
        let film = film::Track::both(data.as_ref(), &mut meter)?.is_some();
        let reel = film.then(|| Reel::new(&meter));
        Ok(Self { data, way, limits, spent, most: u64::MAX, reel, ended: false })
    }

    /// With a limit of work for each picture too, and not only for all of them together: a long film may then be allowed much,
    /// and no picture of it more than one by itself would be.
    #[must_use]
    pub fn each_within(self, most: u64) -> Self {
        Self { most, ..self }
    }

    /// The work done so far.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.spent
    }

    /// The next, or none after the last. A film that is cut short ends where its data does.
    ///
    /// # Errors
    /// Why there is nothing to see of the next. Those after it may be sound: ask again, until there is none. After an error
    /// that is of the limits there are no more.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        if self.ended {
            return Ok(None);
        }
        let max_work = self.limits.max_work.min(self.spent.saturating_add(self.most));
        let limits = Limits { max_work, ..self.limits };
        let mut meter = Meter { spent: &mut self.spent, limits, threads: 1 };
        let data = self.data.as_ref();
        let own = if let Some(reel) = &mut self.reel {
            reel.next(data, &mut meter)
        } else {
            self.ended = true;
            Found::read(data, &mut meter).map(|own| Some((Ok(own), 0)))
        };
        let own = own.and_then(|own| {
            let Some((found, duration)) = own else { return Ok(None) };
            let image = found?.image(self.way, &mut meter)?;
            Ok(Some(Frame { image, duration }))
        });
        self.ended |= match &own {
            Ok(own) => own.is_none(),
            Err(why) => why.is_limit(),
        };
        own
    }
}

/// How many pictures [`Frames`] would give, by the tables of a film: far less work than to read them. Of a file cut short, how
/// many there are up to there.
///
/// # Errors
/// As [`probe`].
pub fn count(data: &[u8], limits: Limits) -> Result<u32, Error> {
    let mut spent = 0;
    let mut meter = Meter { spent: &mut spent, limits, threads: 1 };
    file::check_begin(data)?;
    if film::Track::both(data, &mut meter)?.is_none() {
        return probe(data, limits).map(|_| 1);
    }
    film::count(data, &mut meter)
}

/// The picture as light, for sRGB's red, green and blue: 1 is the white of a page (203 candelas a square metre, where the
/// file says how bright it is). And why it is not whole, as [`Image::missing`].
///
/// # Errors
/// As [`decode`].
pub fn decode_light(data: &[u8], limits: Limits) -> Result<(Light, Missing), Error> {
    let mut spent = 0;
    let mut meter = Meter { spent: &mut spent, limits, threads: 1 };
    let found = Found::read(data, &mut meter)?;
    let lamp = Lamp::new(found.colours)?;
    let channels = found.channels()?;
    let samples = found.samples(channels, &mut meter, LIGHT_WORK, |stored, alpha, out| {
        put_pixel(out, lamp.light(stored), share(alpha));
    })?;
    let light = Light::new(found.size()?, channels, samples).map_err(|_e| Error::OutOfMemory)?;
    Ok((light, found.missing))
}

fn put_pixel<T: Copy>(out: &mut [T], colours: [T; 3], alpha: T) {
    let [_, green, _] = colours;
    match out {
        [grey] => *grey = green,
        [grey, last] => (*grey, *last) = (green, alpha),
        [own @ .., last] if own.len() == 3 => {
            *last = alpha;
            own.iter_mut().zip(colours).for_each(|(slot, v)| *slot = v);
        }
        own => own.iter_mut().zip(colours).for_each(|(slot, v)| *slot = v),
    }
}

/// A byte of what has [`ONE`] for all there is.
fn byte(v: i32) -> u8 {
    let v = v.saturating_add(1 << (BITS - 1)).wrapping_shr(BITS);
    u8::try_from(v.clamp(0, 255)).unwrap_or(u8::MAX)
}

#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    reason = "`as` takes the nearest there is"
)]
fn share(v: i32) -> f32 {
    (v as f32 / ONE as f32).clamp(0.0, 1.0)
}

/// A picture's frames, read, and what is said of them.
struct Found {
    picture: Picture,
    colours: Colours,
    profile: bool,
    alpha: Option<(Picture, Colours)>,
    /// Whether colours are mixed with alpha already.
    mixed: bool,
    put: Put,
    missing: Missing,
}

impl Found {
    fn read(data: &[u8], meter: &mut Meter<'_>) -> Result<Self, Error> {
        let Some(file) = File::read(data, meter)? else {
            // (A film with no picture by itself: its first.)
            let first = Reel::new(meter).next(data, meter)?;
            return first.map_or(Err(Error::Truncated), |(found, _)| found);
        };
        let made = Made::find(&file, file.main, meter)?;
        let said = file.said(file.main, meter)?;
        let (picture, mut missing) = made.picture(&file, meter)?;
        let (put, fits) = Put::new((picture.width, picture.height), &said);
        missing.leave_out(said.unknown);
        missing.damage(!fits);
        let (mut alpha, mut mixed) = (None, false);
        if let Some((made, id)) = made.alpha(&file, file.main, meter)? {
            match made.picture(&file, meter) {
                Ok((own, less)) => {
                    missing.join(less);
                    let said = file.said(id, meter)?;
                    let colours = colours(&said, own.format);
                    alpha = Some((own, colours));
                    mixed = file.linked(file.main, *b"prem", meter)?.any(|own| own == id);
                }
                Err(why) if why.is_limit() => return Err(why),
                // (It is shown all the same, and all of it is seen.)
                Err(why) => missing.unread(why),
            }
        }
        let colours = colours(&said, picture.format);
        Ok(Self { colours, profile: said.profile.is_some(), picture, alpha, mixed, put, missing })
    }

    fn image(&self, way: Way, meter: &mut Meter<'_>) -> Result<Image, Error> {
        let look = match way {
            Way::Shown(_) if self.profile || self.colours.is_srgb() => None,
            Way::Shown(look) if self.colours.is_bright() => Some(look),
            Way::Shown(_) => Some(Look::default()),
            Way::Stored => None,
        };
        let channels = self.channels()?;
        let samples = match look {
            None => self.samples(channels, meter, PIXEL_WORK, |stored, alpha, out| {
                put_pixel(out, stored.map(byte), byte(alpha));
            })?,
            Some(look) => {
                let (lamp, shade) = (Lamp::new(self.colours)?, Shade::new(look));
                self.samples(channels, meter, LIGHT_WORK, |stored, alpha, out| {
                    put_pixel(out, shade.colour(lamp.light(stored)), byte(alpha));
                })?
            }
        };
        let raster =
            Raster::new(self.size()?, channels, samples).map_err(|_e| Error::OutOfMemory)?;
        Ok(Image { raster, missing: self.missing })
    }

    fn channels(&self) -> Result<Channels, Error> {
        let colours = if self.picture.format.grey { 1 } else { 3u8 };
        let alpha = self.alpha.is_some();
        Channels::new(colours.saturating_add(alpha.into()), alpha)
            .ok_or(Error::Corrupt("no colours"))
    }

    fn size(&self) -> Result<Size, Error> {
        let (width, height) = self.put.size();
        Size::new(width, height).ok_or(Error::Corrupt("a picture of no pixels"))
    }

    /// Each pixel's samples, as `give` makes them of its colours and its alpha; and then put where they are to be.
    fn samples<T: Copy + Default + Send>(
        &self,
        channels: Channels,
        meter: &mut Meter<'_>,
        pixel_work: u64,
        give: impl Fn([i32; 3], i32, &mut [T]) + Sync,
    ) -> Result<Vec<T>, Error> {
        let pixels = u64::from(self.picture.width).saturating_mul(self.picture.height.into());
        let put_work = if self.put.is_nothing() { 0 } else { PUT_WORK };
        meter.spend(pixels.saturating_mul(pixel_work.saturating_add(put_work)))?;
        let (width, height) = Rows::new(&self.picture, self.colours)?.size();
        let each = channels.count();
        let count = width.checked_mul(height).and_then(|count| count.checked_mul(each));
        let mut out = many(count.ok_or(Error::OutOfMemory)?, T::default())?;
        // As many rows for each thread; and whether they are done.
        let rows = height.div_ceil(meter.threads.max(1)).max(1);
        let band = width.saturating_mul(each).saturating_mul(rows).max(1);
        let mut bands = Vec::new();
        let count = out.len().div_ceil(band);
        bands.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for (i, out) in (0..count).zip(out.chunks_mut(band)) {
            bands.push((i.saturating_mul(rows), out, false));
        }
        parallel::run(&mut bands, |(first, out, done)| {
            *done = self.rows(*first, out, each, &give).is_ok();
        });
        // (There was no room for a thread, or for its rows: there may be now.)
        for (first, out, _) in bands.into_iter().filter(|(_, _, done)| !done) {
            self.rows(first, out, each, &give)?;
        }
        if self.put.is_nothing() { Ok(out) } else { self.put.put(&out, each) }
    }

    /// The rows from one on, as many as there is room for.
    fn rows<T>(
        &self,
        first: usize,
        out: &mut [T],
        each: usize,
        give: impl Fn([i32; 3], i32, &mut [T]),
    ) -> Result<(), Error> {
        let mut rows = Rows::new(&self.picture, self.colours)?;
        let (width, height) = rows.size();
        // How much is to be seen of each pixel: all, if nothing says how much.
        let mut seen = many(width, ONE)?;
        let mut alpha = match &self.alpha {
            Some((picture, colours)) => Some(Rows::new(picture, *colours)?),
            None => None,
        };
        let stride = width.saturating_mul(each).max(1);
        for (y, out) in (first..height).zip(out.chunks_exact_mut(stride)) {
            if let Some(alpha) = &mut alpha {
                let (wide, high) = alpha.size();
                let near = |v: usize, all: usize, own: usize| {
                    if all == own { v } else { v.saturating_mul(own).checked_div(all).unwrap_or(0) }
                };
                let row = alpha.row(near(y, height, high));
                for (x, slot) in (0..width).zip(&mut seen) {
                    let own = row.get(near(x, width, wide)).map_or(ONE, |own| own[1]);
                    *slot = own.clamp(0, ONE);
                }
            }
            let pixels = out.chunks_exact_mut(each.max(1));
            for ((&stored, &alpha), out) in rows.row(y).iter().zip(&seen).zip(pixels) {
                let stored = if self.mixed { stored.map(|v| apart(v, alpha)) } else { stored };
                give(stored, alpha, out);
            }
        }
        Ok(())
    }
}

/// A colour that was mixed with alpha, as it was before.
fn apart(v: i32, alpha: i32) -> i32 {
    let whole = i64::from(v.max(0)).wrapping_mul(ONE.into()).checked_div(alpha.into()).unwrap_or(0);
    i32::try_from(whole).unwrap_or(ONE).min(ONE)
}
