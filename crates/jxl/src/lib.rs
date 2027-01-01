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
//! A JPEG XL decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every limit enforced and all
//! work paid for before it is done.
//!
//! [`probe`] says what a file holds, [`decode`] gives the picture to show and [`decode_light`] the same as light, which
//! may be brighter than white. A file is frames (ISO/IEC 18181-1), of frequencies or of whole numbers that are foretold,
//! put over each other; it may be in boxes (18181-2).

mod bits;
mod colour;
mod dct;
mod draw;
mod entropy;
mod film;
mod frame;
mod header;
mod icc;
mod missing;
mod modular;
mod notes;
mod num;
mod quant;
mod render;
mod show;
mod tables;
mod vardct;

use bits::Bits;
use colour::Lamp;
use film::{Film, Shown};
pub use missing::Missing;
pub use notes::Metadata;
use paranoid_pixels::Shade;
pub use paranoid_pixels::{Channels, Light, Look, Raster, Size};
use show::{Canvas, byte, turned};
use std::fmt;

/// Work for a pixel, to make a picture of its samples; and more, for one that is made of light.
const PIXEL_WORK: u64 = 12;
const LIGHT_WORK: u64 = 40;

/// Work for any file, however soon it is refused: what a header of any kind takes to read.
const FILE_WORK: u64 = 2000;

/// Why a JPEG XL file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before what is needed for any picture.
    Truncated,
    /// A valid JPEG XL file this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid JPEG XL file.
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
    fn is_limit(self) -> bool {
        matches!(self, Self::TooLarge { .. } | Self::WorkLimit | Self::OutOfMemory)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the JPEG XL file data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported JPEG XL file: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt JPEG XL file: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} JPEG XL file is larger than the limits allow")
            }
            Self::WorkLimit => {
                f.write_str("the JPEG XL file needs more work than the limits allow")
            }
            Self::OutOfMemory => f.write_str("no memory for the JPEG XL file"),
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
    /// 2^24 a side, 200 MP (Cartouche's default), and 2^35 units of work (about 34 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 24, max_pixels: 200_000_000, max_work: 1 << 35 }
    }
}

/// Units of work that are left.
#[derive(Clone, Copy, Debug)]
struct Work(u64);

impl Work {
    /// Pays for work before it is done.
    #[inline]
    fn spend(&mut self, units: u64) -> Result<(), Error> {
        self.0 = self.0.checked_sub(units).ok_or(Error::WorkLimit)?;
        Ok(())
    }
}

/// So many of one thing, or no memory for them.
fn many<T: Clone>(len: usize, one: T) -> Result<Vec<T>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    all.resize(len, one);
    Ok(all)
}

fn push<T>(all: &mut Vec<T>, one: T) -> Result<(), Error> {
    all.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    all.push(one);
    Ok(())
}

/// What a file says of its picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "what a file says, each by itself")]
pub struct Info {
    /// As it is to be shown, turned.
    pub width: u32,
    pub height: u32,
    /// Bits a sample.
    pub depth: u8,
    pub grey: bool,
    pub alpha: bool,
    /// Whether it is stored as four inks, cyan, magenta, yellow and black: its colours are then near what they are to be.
    pub inks: bool,
    /// Whether there may be light brighter than white in it.
    pub bright: bool,
    /// Whether it moves ([`Frames`]), and how often it plays then: 0 is for ever.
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

/// One picture of those that move.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// All of it, with what was there before where that is still to be seen.
    pub image: Image,
    /// For how long it is shown, in milliseconds. (`u32::MAX` is for ever: a page, not a picture that moves.)
    pub duration: u32,
}

/// The pictures of a file one after the other, from the first; a still one has one. Each is whole, and needs nothing of those
/// before it. To begin again, make another.
pub struct Frames<D> {
    data: D,
    /// The data without the boxes it was in, if it was in more than one.
    joined: Option<Vec<u8>>,
    place: std::ops::Range<usize>,
    film: Film,
    way: Way,
    limits: Limits,
    work: Work,
    /// The most each picture may take of it.
    most: u64,
}

impl<D> fmt::Debug for Frames<D> {
    /// The data is left out: it may be megabytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Frames").field("work", &self.work).finish_non_exhaustive()
    }
}

impl<D: AsRef<[u8]>> Frames<D> {
    /// The limit of work is for all of them together.
    ///
    /// # Errors
    /// As [`probe`].
    pub fn new(data: D, way: Way, limits: Limits) -> Result<Self, Error> {
        let mut work = Work(limits.max_work);
        let whole = data.as_ref();
        begin(whole, &mut work)?;
        let (place, joined) = match header::stream(whole)? {
            header::Stream::At(place) => (place, None),
            header::Stream::Joined(all) => (0..0, Some(all)),
        };
        let own = joined.as_deref().or_else(|| whole.get(place.clone())).unwrap_or_default();
        let film = Film::new(own, limits, &mut work)?;
        Ok(Self { data, joined, place, film, way, limits, work, most: u64::MAX })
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
        self.limits.max_work.saturating_sub(self.work.0)
    }

    /// The next, or none after the last.
    ///
    /// # Errors
    /// Why there is nothing to see of the next. Those after it may be sound: ask again, until there is none. After an error
    /// that is of the limits there are no more.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        if self.film.ended {
            return Ok(None);
        }
        let own = self.read();
        self.film.ended |= own.as_ref().is_err_and(|why| why.is_limit());
        own.map(Some)
    }

    fn read(&mut self) -> Result<Frame, Error> {
        let file = || self.data.as_ref().get(self.place.clone());
        let data = self.joined.as_deref().or_else(file).unwrap_or_default();
        let allowed = self.work.0.min(self.most);
        let mut work = Work(allowed);
        let own = pictured(&mut self.film, data, self.way, None, self.limits, &mut work);
        self.work.0 = self.work.0.saturating_sub(allowed.saturating_sub(work.0));
        let (image, ticks) = own?;
        let duration = self.film.image.clock.map_or(0, |clock| clock.time(ticks));
        Ok(Frame { image, duration })
    }
}

/// How many pictures [`Frames`] would give, by what is said of each: far less work than to read them. Of a file cut short, how
/// many there are up to there.
///
/// # Errors
/// As [`probe`], and if there is not one.
pub fn count(data: &[u8], limits: Limits) -> Result<u32, Error> {
    let mut work = Work(limits.max_work);
    begin(data, &mut work)?;
    let data = header::codestream(data)?;
    Film::new(&data, limits, &mut work)?.count(&data, &mut work)
}

/// What the file says of its picture.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let data = header::codestream(data)?;
    let image = Film::new(&data, limits, &mut Work(limits.max_work))?.image;
    let (width, height) = turned(&image, (image.width, image.height));
    Ok(Info {
        width,
        height,
        depth: u8::try_from(image.depth.bits).unwrap_or(u8::MAX),
        grey: image.is_grey(),
        alpha: image.alpha().is_some(),
        inks: image.black().is_some(),
        bright: colour::is_bright(&image),
        plays: image.clock.map(|clock| clock.plays),
    })
}

/// The ICC profile of the picture's colours, if they are given as it has them. It is not looked at. (There is none where
/// colours are made sRGB's here, whatever the file has: where they are stored as the eye sees them, or as four inks.)
///
/// # Errors
/// As [`decode`], for what comes before the picture.
pub fn profile(data: &[u8], limits: Limits) -> Result<Option<Vec<u8>>, Error> {
    let data = header::codestream(data)?;
    let mut bits = Bits::new(&data, Work(limits.max_work));
    let image = header::Image::read(&mut bits)?;
    if colour::has_profile(&image) { icc::unpack(&image.packed).map(Some) } else { Ok(None) }
}

/// What the file says of its picture that is not needed to show it: Exif and XMP, if there are any. They are as the file has them, and not looked at. (What
/// Exif says of turns is for others: [`decode`] turns a picture as the file itself says.)
///
/// # Errors
/// That it is no such file, [`Error::WorkLimit`] and [`Error::OutOfMemory`]. Notes that are damaged are none.
pub fn metadata(data: &[u8], limits: Limits) -> Result<Metadata<'_>, Error> {
    notes::metadata(data, limits)
}

/// The picture to show: grey or RGB, with straight alpha last where there is some. Where a smaller one is enough, and is
/// less work, it is a half, a quarter or an eighth as wide and high, but not smaller than `wanted`.
///
/// # Errors
/// As [`Error`] says. What of a picture is damaged or missing is blurred or black, and [`Image::missing`] says so.
pub fn decode(data: &[u8], wanted: Option<(u32, u32)>, limits: Limits) -> Result<Image, Error> {
    decode_metered(data, Way::default(), wanted, limits, &mut 0)
}

/// [`decode`], with colours as they are asked for; it also says how much work it was.
///
/// # Errors
/// As [`decode`].
pub fn decode_metered(
    data: &[u8],
    way: Way,
    wanted: Option<(u32, u32)>,
    limits: Limits,
    work: &mut u64,
) -> Result<Image, Error> {
    let mut left = Work(limits.max_work);
    let own = picture(data, way, wanted, limits, &mut left);
    *work = limits.max_work.saturating_sub(left.0);
    own
}

/// Pays for what comes before any frame.
fn begin(file: &[u8], work: &mut Work) -> Result<(), Error> {
    // (In boxes there may be a few bytes of the picture in each, all to be put together.)
    let boxed = if header::is_boxed(file) { num::long(file.len()) } else { 0 };
    work.spend(boxed.saturating_add(FILE_WORK))
}

fn picture(
    data: &[u8],
    way: Way,
    wanted: Option<(u32, u32)>,
    limits: Limits,
    work: &mut Work,
) -> Result<Image, Error> {
    begin(data, work)?;
    let data = header::codestream(data)?;
    let mut film = Film::new(&data, limits, work)?;
    pictured(&mut film, &data, way, wanted, limits, work).map(|own| own.0)
}

/// What there is to see next, as colours are asked for; and for how long, in ticks.
fn pictured(
    film: &mut Film,
    data: &[u8],
    way: Way,
    wanted: Option<(u32, u32)>,
    limits: Limits,
    work: &mut Work,
) -> Result<(Image, u32), Error> {
    let image = &film.image;
    let look = match way {
        Way::Stored => None,
        Way::Shown(_) if colour::has_profile(image) => None,
        Way::Shown(look) if colour::is_bright(image) => Some(look),
        Way::Shown(_) => Some(Look::default()),
    };
    let lamp = if look.is_some() { Lamp::new(image, work)? } else { None };
    let (channels, Shown { missing, duration }, own) =
        if let (Some(look), Some(lamp)) = (look, lamp) {
            let shade = Shade::new(look);
            let mut out = Canvas::new(image, LIGHT_WORK, |stored, alpha| {
                (shade.colour(lamp.light(stored)), byte(alpha))
            })?;
            let shown = film.next(data, wanted, limits, work, &mut out)?;
            (out.channels, shown, out.pixels()?)
        } else {
            let give = |own: [f32; 3], alpha| (own.map(byte), byte(alpha));
            let mut out = Canvas::new(image, PIXEL_WORK, give)?;
            let shown = film.next(data, wanted, limits, work, &mut out)?;
            (out.channels, shown, out.pixels()?)
        };
    let raster = Raster::new(own.size, channels, own.samples).map_err(|_e| Error::OutOfMemory)?;
    Ok((Image { raster, missing }, duration))
}

/// The picture as light, for sRGB's red, green and blue: 1 is the white of a page (203 candelas a square metre, where the
/// file says how bright it is). And why it is not whole, as [`Image::missing`].
///
/// # Errors
/// As [`decode`].
pub fn decode_light(data: &[u8], limits: Limits) -> Result<(Light, Missing), Error> {
    let mut work = Work(limits.max_work);
    begin(data, &mut work)?;
    let data = header::codestream(data)?;
    let mut film = Film::new(&data, limits, &mut work)?;
    let lamp = Lamp::new(&film.image, &mut work)?;
    let mut out = Canvas::new(&film.image, LIGHT_WORK, |stored: [f32; 3], alpha: f32| {
        let light = lamp.as_ref().map_or_else(
            || stored.map(|v| paranoid_pixels::to_light(v.max(0.0))),
            |lamp| lamp.light(stored),
        );
        (light.map(|v| if v.is_finite() { v } else { 0.0 }), alpha.clamp(0.0, 1.0))
    })?;
    let Shown { missing, .. } = film.next(&data, None, limits, &mut work, &mut out)?;
    let channels = out.channels;
    let own = out.pixels()?;
    let light = Light::new(own.size, channels, own.samples).map_err(|_e| Error::OutOfMemory)?;
    Ok((light, missing))
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the JPEG XL file data is truncated"),
            (Error::Unsupported("x"), "unsupported JPEG XL file: x"),
            (Error::Corrupt("x"), "corrupt JPEG XL file: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 JPEG XL file is larger than the limits allow",
            ),
            (Error::WorkLimit, "the JPEG XL file needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the JPEG XL file"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
