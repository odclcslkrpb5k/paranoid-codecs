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
//! Codecs of the first films on home computers: Cinepak, Microsoft Video 1 and RLE, and `QuickTime`'s Animation, Video and Graphics, and Flash Screen Video. Each picture says what is
//! other than in the one before. A [`Run`] finds out where one needs nothing before it, and gives any picture, in any order.

mod animation;
mod apple;
mod cinepak;
mod input;
mod paper;
mod run;
mod screen;
mod setup;
mod windows;

pub use run::{Needs, Run, Said};
pub use setup::{Codec, Palette, Setup, repaint};
use std::fmt;

/// Units of work a pixel of a picture, which is copied from the one before and drawn at the most once.
const PIXEL_WORK: u64 = 4;
/// Of a picture however small: Cinepak's books are copied too.
const PICTURE_WORK: u64 = 60_000;
/// Of a byte of what is stored.
const BYTE_WORK: u64 = 8;
/// The last byte of a pixel that nothing is seen through.
const OPAQUE: u8 = 255;

/// Why a picture could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside the header.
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
    /// It was told to stop.
    Stopped,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported film: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt picture: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} picture is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the picture needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the picture"),
            Self::Stopped => f.write_str("the picture was not wanted any longer"),
        }
    }
}

impl std::error::Error for Error {}

/// Caps applied before anything is allocated or decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_side: u32,
    /// For all frames that are held at once: a picture needs one before it.
    pub max_pixels: u64,
    /// The most work, in units of about a nanosecond.
    pub max_work: u64,
}

impl Default for Limits {
    /// 2^14 a side, 200 MP (Cartouche's default), and 2^34 units of work (about 17 seconds).
    fn default() -> Self {
        Self { max_side: 1 << 14, max_pixels: 200_000_000, max_work: 1 << 34 }
    }
}

/// A decoded picture.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue, and how opaque it is, for each pixel, a line after the other from the top down. Only Animation of 32 bits has pixels that are not
    /// opaque, and there are films with such pixels that are meant to be seen: the film says how it is shown, not the codec.
    pub pixels: Vec<u8>,
    /// Whether all of it was there, and all it was made of.
    pub complete: bool,
}

fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// A colour of 15 bits, five each: what is highest is said again in the bits below.
fn fifteen(own: u16) -> u32 {
    let part = |at: u32| {
        let five = u8::try_from(own.wrapping_shr(at) & 31).unwrap_or(0);
        five.wrapping_shl(3) | five.wrapping_shr(2)
    };
    u32::from_be_bytes([part(10), part(5), part(0), OPAQUE])
}

fn grey(own: u8) -> u32 {
    u32::from_be_bytes([own, own, own, OPAQUE])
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

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn errors_say_what_is_wrong() {
        for (error, wanted) in [
            (Error::Truncated, "the picture is truncated"),
            (Error::Unsupported("x"), "unsupported film: x"),
            (Error::Corrupt("x"), "corrupt picture: x"),
            (
                Error::TooLarge { width: 7, height: 8 },
                "a 7×8 picture is larger than the limits allow",
            ),
            (Error::WorkLimit, "the picture needs more work than the limits allow"),
            (Error::OutOfMemory, "no memory for the picture"),
            (Error::Stopped, "the picture was not wanted any longer"),
        ] {
            assert_eq!(error.to_string(), wanted);
        }
    }
}
