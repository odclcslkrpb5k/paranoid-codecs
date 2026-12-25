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

mod film;
mod frames;

use film::Reel;
use frames::Av1;
pub use paranoid_heif::{
    Channels, Colours, Image, Light, Limits, Look, Missing, Raster, Size, Way,
};
use paranoid_heif::{File, Found, Meter, check_begin};
use std::fmt;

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

impl From<paranoid_heif::Error> for Error {
    fn from(own: paranoid_heif::Error) -> Self {
        use paranoid_heif::Error as Own;
        match own {
            Own::Truncated => Self::Truncated,
            Own::Unsupported(what) => Self::Unsupported(what),
            Own::Corrupt(what) => Self::Corrupt(what),
            Own::TooLarge { width, height } => Self::TooLarge { width, height },
            Own::WorkLimit => Self::WorkLimit,
            Own::OutOfMemory => Self::OutOfMemory,
        }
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
    /// How large the pictures of the film are to be shown, all of them, if it says so and the limits allow it. Some may be
    /// stored smaller, the first too, and [`Frames`] gives them as they are stored.
    pub film_size: Option<(u32, u32)>,
}

/// What the file says of its picture.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    let Some((info, _)) = paranoid_heif::probe::<Av1>(data, &mut meter)? else {
        let film = film::probe(data, &mut meter)?;
        let info = film.first;
        meter.allow(info.width, info.height)?;
        let info = paranoid_heif::Info::new(&film.track.said, info, film.alpha);
        return Ok(Info::new(info, Some(film.track.film(&meter))));
    };
    let film = film::Track::both(data, &mut meter)?.map(|(track, _)| track.film(&meter));
    Ok(Info::new(info, film))
}

impl Info {
    fn new(own: paranoid_heif::Info, film: Option<film::Film>) -> Self {
        let paranoid_heif::Info { width, height, depth, grey, alpha, colours, bright } = own;
        let (plays, film_size) = (film.map(|own| own.plays), film.and_then(|own| own.size));
        Self { width, height, depth, grey, alpha, colours, bright, plays, film_size }
    }
}

/// The ICC profile of the picture's colours, if it has one. It is as the file has it, and not looked at.
///
/// # Errors
/// As [`decode`], for what comes before the picture.
pub fn profile(data: &[u8], limits: Limits) -> Result<Option<&[u8]>, Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    match File::read::<Av1>(data, &mut meter)? {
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
    let mut meter = Meter::new(work, limits, threads);
    Ok(read(data, &mut meter)?.image(way, &mut meter)?)
}

/// The picture of a file; or, if it has none by itself, the first of its film.
fn read(data: &[u8], meter: &mut Meter<'_>) -> Result<Found, paranoid_heif::Error> {
    if let Some(found) = Found::read::<Av1>(data, meter)? {
        return Ok(found);
    }
    let first = Reel::new(meter).next(data, meter)?;
    first.map_or(Err(paranoid_heif::Error::Truncated), |(found, _)| found)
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
    /// On how many threads at most.
    threads: usize,
    /// What reads the film, if it is one.
    reel: Option<Reel>,
    ended: bool,
}

impl<D> fmt::Debug for Frames<D> {
    /// The data is left out: it may be megabytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut own = f.debug_struct("Frames");
        own.field("spent", &self.spent).field("threads", &self.threads).field("reel", &self.reel);
        own.finish_non_exhaustive()
    }
}

impl<D: AsRef<[u8]>> Frames<D> {
    /// The limit of work is for all of them together.
    ///
    /// # Errors
    /// As [`probe`], for what comes before the pictures.
    pub fn new(data: D, way: Way, limits: Limits) -> Result<Self, Error> {
        let mut spent = 0;
        let mut meter = Meter::new(&mut spent, limits, 1);
        check_begin(data.as_ref())?;
        let film = film::Track::both(data.as_ref(), &mut meter)?.is_some();
        let reel = film.then(|| Reel::new(&meter));
        Ok(Self { data, way, limits, spent, most: u64::MAX, threads: 1, reel, ended: false })
    }

    /// With a limit of work for each picture too, and not only for all of them together: a long film may then be allowed much,
    /// and no picture of it more than one by itself would be.
    #[must_use]
    pub fn each_within(self, most: u64) -> Self {
        Self { most, ..self }
    }

    /// On up to `threads` threads (the `threads` feature), which read each picture as [`decode_metered_threads`] does. The
    /// pictures, the errors and the work stay the same. No thread is left between two pictures.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        let threads = threads.get();
        Self { threads, reel: self.reel.map(|own| own.on_threads(threads)), ..self }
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
        let mut meter = Meter::from(&mut self.spent, limits, self.threads);
        let data = self.data.as_ref();
        let own = if let Some(reel) = &mut self.reel {
            reel.next(data, &mut meter)
        } else {
            self.ended = true;
            read(data, &mut meter).map(|own| Some((Ok(own), 0)))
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
        Ok(own?)
    }
}

/// How many pictures [`Frames`] would give, by the tables of a film: far less work than to read them. Of a file cut short, how
/// many there are up to there.
///
/// # Errors
/// As [`probe`].
pub fn count(data: &[u8], limits: Limits) -> Result<u32, Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    check_begin(data)?;
    if film::Track::both(data, &mut meter)?.is_none() {
        return probe(data, limits).map(|_| 1);
    }
    Ok(film::count(data, &mut meter)?)
}

/// The picture as light, for sRGB's red, green and blue: 1 is the white of a page (203 candelas a square metre, where the
/// file says how bright it is). And why it is not whole, as [`Image::missing`].
///
/// # Errors
/// As [`decode`].
pub fn decode_light(data: &[u8], limits: Limits) -> Result<(Light, Missing), Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    Ok(read(data, &mut meter)?.light(&mut meter)?)
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the AVIF file data is truncated"),
            (Error::Unsupported("x"), "unsupported AVIF file: x"),
            (Error::Corrupt("x"), "corrupt AVIF file: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 AVIF file is larger than the limits allow",
            ),
            (Error::WorkLimit, "the AVIF file needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the AVIF file"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
