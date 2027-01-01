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
//! A HEIC decoder held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, every limit enforced and all
//! work paid for before it is done.
//!
//! [`probe`] says what a file holds, [`decode`] gives the picture to show and [`decode_light`] the same as light, which
//! may be brighter than white. `paranoid-heif` reads the boxes of a file and makes the picture; `paranoid-hevc` reads the frames.

mod film;
mod frames;

use frames::Hevc;
pub use paranoid_heif::{
    Channels, Colours, Image, Info, Light, Limits, Look, Metadata, Missing, Raster, Size, Way,
};
use paranoid_heif::{Meter, film as films};
use std::fmt;

/// Why a HEIC file could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before what is needed for any picture.
    Truncated,
    /// A valid HEIC file this decoder does not handle.
    Unsupported(&'static str),
    /// Not a valid HEIC file.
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
            Self::Truncated => f.write_str("the HEIC file data is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported HEIC file: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt HEIC file: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} HEIC file is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the HEIC file needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the HEIC file"),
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

/// What the file says of its picture.
///
/// # Errors
/// As [`Error`] says; the limits are applied as for [`decode`].
pub fn probe(data: &[u8], limits: Limits) -> Result<Info, Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    Ok(films::probe::<Hevc>(data, &mut meter)?)
}

/// The ICC profile of the picture's colours, if it has one. It is as the file has it, and not looked at.
///
/// # Errors
/// As [`decode`], for what comes before the picture.
pub fn profile(data: &[u8], limits: Limits) -> Result<Option<&[u8]>, Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    Ok(films::profile::<Hevc>(data, &mut meter)?)
}

/// What the file says of its picture that is not needed to show it: Exif and XMP, if there are any. They are as the file has them, and not looked at. (What
/// Exif says of turns is for others: [`decode`] turns a picture as the file itself says.)
///
/// # Errors
/// As [`decode`], for what comes before the picture.
pub fn metadata(data: &[u8], limits: Limits) -> Result<Metadata<'_>, Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    Ok(paranoid_heif::metadata::<Hevc>(data, &mut meter)?)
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
    Ok(films::read::<Hevc>(data, &mut meter)?.image(way, &mut meter)?)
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
/// Each may be made of up to sixteen others, which are held: all of them together, and again as many for alpha, are within
/// [`Limits::max_pixels`]. They may be of more sizes than one. They come in the order in which they are shown.
#[derive(Debug)]
pub struct Frames<D>(films::Frames<D, Hevc>);

impl<D: AsRef<[u8]>> Frames<D> {
    /// The limit of work is for all of them together.
    ///
    /// # Errors
    /// As [`probe`], for what comes before the pictures.
    pub fn new(data: D, way: Way, limits: Limits) -> Result<Self, Error> {
        Ok(Self(films::Frames::new(data, way, limits)?))
    }

    /// With a limit of work for each picture too, and not only for all of them together: a long film may then be allowed much,
    /// and no picture of it more than one by itself would be.
    #[must_use]
    pub fn each_within(self, most: u64) -> Self {
        Self(self.0.each_within(most))
    }

    /// On up to `threads` threads (the `threads` feature), which read each picture as [`decode_metered_threads`] does. The
    /// pictures, the errors and the work stay the same. No thread is left between two pictures.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self(self.0.on_threads(threads))
    }

    /// The work done so far.
    #[must_use]
    pub fn spent(&self) -> u64 {
        self.0.spent()
    }

    /// The next, or none after the last. A film that is cut short ends where its data does.
    ///
    /// # Errors
    /// Why there is nothing to see of the next. Those after it may be sound: ask again, until there is none. After an error
    /// that is of the limits there are no more.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, Error> {
        let own = self.0.next_frame()?;
        Ok(own.map(|(image, duration)| Frame { image, duration }))
    }
}

/// How many pictures [`Frames`] would give, by the tables of a film: far less work than to read them. Of a file cut short, how
/// many there are up to there. (Pictures that the film says are not to be shown are counted too.)
///
/// # Errors
/// As [`probe`].
pub fn count(data: &[u8], limits: Limits) -> Result<u32, Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    Ok(films::count::<Hevc>(data, &mut meter)?)
}

/// The picture as light, for sRGB's red, green and blue: 1 is the white of a page (203 candelas a square metre, where the
/// file says how bright it is). And why it is not whole, as [`Image::missing`].
///
/// # Errors
/// As [`decode`].
pub fn decode_light(data: &[u8], limits: Limits) -> Result<(Light, Missing), Error> {
    let mut spent = 0;
    let mut meter = Meter::new(&mut spent, limits, 1);
    Ok(films::read::<Hevc>(data, &mut meter)?.light(&mut meter)?)
}

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the HEIC file data is truncated"),
            (Error::Unsupported("x"), "unsupported HEIC file: x"),
            (Error::Corrupt("x"), "corrupt HEIC file: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 HEIC file is larger than the limits allow",
            ),
            (Error::WorkLimit, "the HEIC file needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the HEIC file"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
