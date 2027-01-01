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
//! Pictures in boxes, held to the Paranoid standard (docs/plan.md): what AVIF and HEIC files have in common (ISO/IEC 14496-12 and
//! 23008-12). No `unsafe`, no panics, every limit enforced and all work paid for before it is done.
//!
//! A file is boxes that say which of its items is the picture, and what is to be done with it. What reads the frames in it is a
//! [`Codec`]; `paranoid-avif` and `paranoid-heic` each have one, and are what a program uses: this crate is only for them.

pub mod boxes;
mod colour;
mod derived;
mod file;
pub mod film;
mod make;
mod missing;
mod notes;
mod parallel;
mod put;

pub use colour::Colours;
use colour::{BITS, Lamp, ONE, Rows};
use derived::DEEP;
pub use file::{ALPHA, File, Said, check_begin, length};
use make::Made;
pub use missing::Missing;
pub use notes::{Metadata, metadata};
use paranoid_pixels::Shade;
pub use paranoid_pixels::{Channels, Light, Look, Raster, Size};
pub use put::Put;
use std::fmt;

/// Units of work a pixel, to make its colours of what is stored; and more for one that is made of light.
const PIXEL_WORK: u64 = 24;
const LIGHT_WORK: u64 = 60;
/// And to put one elsewhere.
const PUT_WORK: u64 = 12;

/// Why a file of pictures could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before what is needed for any picture.
    Truncated,
    /// A valid file of pictures this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid file of pictures.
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
    #[must_use]
    pub fn is_limit(self) -> bool {
        matches!(self, Self::TooLarge { .. } | Self::WorkLimit | Self::OutOfMemory)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the file of pictures is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported file of pictures: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt file of pictures: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} file of pictures is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the file of pictures needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the file of pictures"),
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
    /// 2^24 a side, 200 MP (Cartouche's default), and 2^35 units of work (about 34 seconds, for 200 MP with alpha).
    fn default() -> Self {
        Self { max_side: 1 << 24, max_pixels: 200_000_000, max_work: 1 << 35 }
    }
}

/// What reads the frames of a kind of file.
pub trait Codec {
    /// The kinds of items that are frames.
    const FRAMES: &'static [[u8; 4]];
    /// Why there is no picture in a file with none of these.
    const NONE: &'static str;
    /// Units of work a byte, that [`Codec::probe`] takes: they are paid for before it is asked.
    const PROBE_WORK: u64;

    /// What a frame says of itself.
    ///
    /// # Errors
    /// Why that cannot be read.
    fn probe(data: &[u8], said: &Said<'_>, limits: Limits) -> Result<FrameInfo, Error>;

    /// The picture of a frame, and how much work it was; on up to `threads` threads, which change nothing but time.
    ///
    /// # Errors
    /// Why there is nothing to see of it.
    fn decode(
        data: &[u8],
        said: &Said<'_>,
        limits: Limits,
        work: &mut u64,
        threads: usize,
    ) -> Result<Picture, Error>;
}

/// What the planes of a frame are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    /// Bits a sample.
    pub depth: u8,
    /// There is only how light it is, and no colour.
    pub grey: bool,
    /// Colours have half the columns, and half the rows.
    pub halved: (bool, bool),
    /// What its numbers mean, where the file does not say it.
    pub colours: Colours,
}

/// What a frame says of itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameInfo {
    pub width: u32,
    pub height: u32,
    pub format: Format,
}

/// One plane of a frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layer {
    pub width: usize,
    pub height: usize,
    /// A row after the other.
    pub samples: Vec<u16>,
}

/// A frame, read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub format: Format,
    /// How light it is, and then the two colours, unless there are none.
    pub planes: Vec<Layer>,
    /// Whether all of it was there.
    pub complete: bool,
    /// Why there is not a sharper one, if that could not be read.
    pub more: Option<Error>,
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
    /// Whether there is a film, and how often it plays then: 0 is for ever.
    pub plays: Option<u32>,
    /// How large the pictures of the film are to be shown, all of them, if it says so and the limits allow it. Some may be
    /// stored smaller, the first too, and are given as they are stored.
    pub film_size: Option<(u32, u32)>,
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
pub struct Meter<'w> {
    spent: &'w mut u64,
    limits: Limits,
    /// How many frames may be read at once.
    threads: usize,
}

impl<'w> Meter<'w> {
    /// One that begins at nothing, for so many threads.
    #[must_use]
    pub fn new(spent: &'w mut u64, limits: Limits, threads: usize) -> Self {
        *spent = 0;
        Self { spent, limits, threads }
    }

    /// One that goes on from what was spent before.
    #[must_use]
    pub fn from(spent: &'w mut u64, limits: Limits, threads: usize) -> Self {
        Self { spent, limits, threads }
    }

    /// For how many threads it is.
    #[must_use]
    pub fn threads(&self) -> usize {
        self.threads
    }

    /// Pays for work that is about to be done.
    ///
    /// # Errors
    /// [`Error::WorkLimit`], where that is more than is left; nothing is paid then.
    pub fn spend(&mut self, units: u64) -> Result<(), Error> {
        let spent = self.spent.saturating_add(units);
        if spent > self.limits.max_work {
            return Err(Error::WorkLimit);
        }
        *self.spent = spent;
        Ok(())
    }

    /// Whether a picture may be so large.
    ///
    /// # Errors
    /// [`Error::TooLarge`], where it may not.
    pub fn allow(&self, width: u32, height: u32) -> Result<(), Error> {
        let pixels = u64::from(width).saturating_mul(height.into());
        if width.max(height) > self.limits.max_side || pixels > self.limits.max_pixels {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }

    /// What a frame may cost of what is left.
    #[must_use]
    pub fn frame_limits(&self) -> Limits {
        Limits {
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
#[must_use]
pub fn colours(said: &Said<'_>, format: Format) -> Colours {
    said.colours.map_or(format.colours, |(primaries, transfer, matrix, full)| Colours {
        primaries,
        transfer,
        matrix,
        full,
    })
}

/// What a file says of its picture, if it has one that is no film; and all that is said of it.
///
/// # Errors
/// As [`Error`] says.
pub fn probe<'a, C: Codec>(
    data: &'a [u8],
    meter: &mut Meter<'_>,
) -> Result<Option<(Info, Said<'a>)>, Error> {
    let Some(file) = File::read::<C>(data, meter)? else { return Ok(None) };
    derived::probe::<C>(&file, file.main, DEEP, meter).map(Some)
}

impl Info {
    /// Of a picture as large as its frame.
    #[must_use]
    pub fn new(said: &Said<'_>, own: FrameInfo, alpha: bool) -> Self {
        let colours = colours(said, own.format);
        let (depth, grey, bright) = (own.format.depth, own.format.grey, colours.is_bright());
        let (width, height) = (own.width, own.height);
        let (plays, film_size) = (None, None);
        Self { width, height, depth, grey, alpha, colours, bright, plays, film_size }
    }
}

/// A row of pixels of `count` samples each, that `give` makes of what is stored: three colours and alpha.
fn each<T: Copy>(
    out: &mut [T],
    count: usize,
    ([red, green, blue], alpha): ([&[i32]; 3], &[i32]),
    give: impl Fn([i32; 3], i32) -> ([T; 3], T),
) {
    let stored = red.iter().zip(green).zip(blue.iter().zip(alpha));
    for (out, ((&red, &green), (&blue, &alpha))) in out.chunks_exact_mut(count.max(1)).zip(stored) {
        let (colours, alpha) = give([red, green, blue], alpha);
        put_pixel(out, colours, alpha);
    }
}

fn put_pixel<T: Copy>(out: &mut [T], [red, green, blue]: [T; 3], alpha: T) {
    match out {
        [grey] => *grey = green,
        [grey, last] => (*grey, *last) = (green, alpha),
        [r, g, b] => (*r, *g, *b) = (red, green, blue),
        [r, g, b, last] => (*r, *g, *b, *last) = (red, green, blue, alpha),
        _ => {}
    }
}

/// [`each`] of what needs no more than to be made bytes. Of three colours, as nearly all pictures have them, a compiler can
/// make vectors.
fn put_bytes(out: &mut [u8], count: usize, stored: [&[i32]; 3], alpha: &[i32]) {
    if count != 3 {
        return each(out, count, (stored, alpha), |own, alpha| (own.map(byte), byte(alpha)));
    }
    let [red, green, blue] = stored;
    let own = red.iter().zip(green).zip(blue);
    for (out, ((&red, &green), &blue)) in out.as_chunks_mut::<3>().0.iter_mut().zip(own) {
        *out = [byte(red), byte(green), byte(blue)];
    }
}

/// A byte of what has [`ONE`] for all there is.
fn byte(v: i32) -> u8 {
    // (There is never more than some three times all there is, so that nothing goes round.)
    let v = v.wrapping_add(1 << (BITS - 1)).wrapping_shr(BITS);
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
#[derive(Debug)]
pub struct Found {
    pub picture: Picture,
    pub colours: Colours,
    /// Whether there is a profile of its colours.
    pub profile: bool,
    pub alpha: Option<(Picture, Colours)>,
    /// Whether colours are mixed with alpha already.
    pub mixed: bool,
    pub put: Put,
    /// Why it is not whole, if it is not.
    pub missing: Missing,
}

impl Found {
    /// The picture of a file, if it has one that is no film.
    ///
    /// # Errors
    /// As [`Error`] says.
    pub fn read<C: Codec>(data: &[u8], meter: &mut Meter<'_>) -> Result<Option<Self>, Error> {
        let Some(file) = File::read::<C>(data, meter)? else { return Ok(None) };
        let mut found = derived::read::<C>(&file, file.main, DEEP, meter)?;
        found.missing.leave_out(file.other);
        Ok(Some(found))
    }

    /// Of a picture with what is said of it; all of it is seen.
    fn new(picture: Picture, colours: Colours, said: &Said<'_>, mut missing: Missing) -> Self {
        let (put, fits) = Put::new((picture.width, picture.height), said);
        missing.leave_out(said.unknown);
        missing.damage(!fits);
        let profile = said.profile.is_some();
        Self { picture, colours, profile, alpha: None, mixed: false, put, missing }
    }

    /// Takes a picture of how much of this one, an item, is to be seen.
    fn see<C: Codec>(
        &mut self,
        file: &File<'_>,
        id: u32,
        (made, alpha): (&Made, u32),
        meter: &mut Meter<'_>,
    ) -> Result<(), Error> {
        match made.picture::<C>(file, meter) {
            Ok((own, less)) => {
                self.missing.join(less);
                let said = file.said(alpha, meter)?;
                let colours = colours(&said, own.format);
                self.alpha = Some((own, colours));
                self.mixed = file.linked(id, *b"prem", meter)?.any(|own| own == alpha);
            }
            Err(why) if why.is_limit() => return Err(why),
            // (It is shown all the same, and all of it is seen.)
            Err(why) => self.missing.unread(why),
        }
        Ok(())
    }

    /// The picture to show, with colours as they are asked for.
    ///
    /// # Errors
    /// Where there is no memory for it, or the work would be over the limits.
    pub fn image(&self, way: Way, meter: &mut Meter<'_>) -> Result<Image, Error> {
        let look = match way {
            Way::Shown(_) if self.profile || self.colours.is_srgb() => None,
            Way::Shown(look) if self.colours.is_bright() => Some(look),
            Way::Shown(_) => Some(Look::default()),
            Way::Stored => None,
        };
        let channels = self.channels()?;
        let samples = match look {
            None => self.samples(channels, meter, PIXEL_WORK, |stored, alpha, out| {
                put_bytes(out, channels.count(), stored, alpha);
            })?,
            Some(look) => {
                let (lamp, shade) = (Lamp::new(self.colours)?, Shade::new(look));
                self.samples(channels, meter, LIGHT_WORK, |stored, alpha, out| {
                    each(out, channels.count(), (stored, alpha), |stored, alpha| {
                        (shade.colour(lamp.light(stored)), byte(alpha))
                    });
                })?
            }
        };
        let raster =
            Raster::new(self.size()?, channels, samples).map_err(|_e| Error::OutOfMemory)?;
        Ok(Image { raster, missing: self.missing })
    }

    /// The picture as light, for sRGB's red, green and blue: 1 is the white of a page.
    ///
    /// # Errors
    /// As [`Found::image`].
    pub fn light(&self, meter: &mut Meter<'_>) -> Result<(Light, Missing), Error> {
        let lamp = Lamp::new(self.colours)?;
        let channels = self.channels()?;
        let samples = self.samples(channels, meter, LIGHT_WORK, |stored, alpha, out| {
            each(out, channels.count(), (stored, alpha), |stored, alpha| {
                (lamp.light(stored), share(alpha))
            });
        })?;
        let light = Light::new(self.size()?, channels, samples).map_err(|_e| Error::OutOfMemory)?;
        Ok((light, self.missing))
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

    /// Each pixel's samples, as `give` makes a row of them of its colours and its alpha; and then put where they are to be.
    fn samples<T: Copy + Default + Send>(
        &self,
        channels: Channels,
        meter: &mut Meter<'_>,
        pixel_work: u64,
        give: impl Fn([&[i32]; 3], &[i32], &mut [T]) + Sync,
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
        give: impl Fn([&[i32]; 3], &[i32], &mut [T]),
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
                let [_, row, _] = alpha.row(near(y, height, high));
                for (x, slot) in (0..width).zip(&mut seen) {
                    let own = row.get(near(x, width, wide)).copied().unwrap_or(ONE);
                    *slot = own.clamp(0, ONE);
                }
            }
            let own = rows.row(y);
            if self.mixed {
                for row in &mut *own {
                    row.iter_mut().zip(&seen).for_each(|(v, &alpha)| *v = apart(*v, alpha));
                }
            }
            give(own.each_ref().map(Vec::as_slice), &seen, out);
        }
        Ok(())
    }
}

/// A colour that was mixed with alpha, as it was before.
fn apart(v: i32, alpha: i32) -> i32 {
    let whole = i64::from(v.max(0)).wrapping_mul(ONE.into()).checked_div(alpha.into()).unwrap_or(0);
    i32::try_from(whole).unwrap_or(ONE).min(ONE)
}

#[cfg(test)]
mod tests {
    use super::{Error, Limits, Meter, ONE, share};

    #[test]
    fn a_share_is_from_none_to_all() {
        for (v, wanted) in [(0, 0.0), (ONE, 1.0), (ONE / 4 + 1, 0.25), (-5, 0.0), (i32::MAX, 1.0)] {
            assert!((share(v) - wanted).abs() < 1e-6, "{v}: {}", share(v));
        }
    }

    #[test]
    fn a_picture_is_as_large_as_it_may_be_and_no_larger() {
        let limits = Limits { max_side: 10, max_pixels: 60, ..Limits::default() };
        let mut spent = 0;
        let meter = Meter::from(&mut spent, limits, 1);
        for (width, height, may) in [
            (10, 6, true),
            (6, 10, true),
            (10, 7, false),
            (8, 8, false),
            (11, 1, false),
            (1, 11, false),
        ] {
            let wanted = if may { Ok(()) } else { Err(Error::TooLarge { width, height }) };
            assert_eq!(meter.allow(width, height), wanted);
        }
    }

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the file of pictures is truncated"),
            (Error::Unsupported("x"), "unsupported file of pictures: x"),
            (Error::Corrupt("x"), "corrupt file of pictures: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 file of pictures is larger than the limits allow",
            ),
            (Error::WorkLimit, "the file of pictures needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the file of pictures"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
