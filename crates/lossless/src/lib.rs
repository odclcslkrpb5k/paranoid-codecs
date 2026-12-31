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
//! Codecs of films that lose nothing: [`huffyuv`], as of capture cards, and [`ffv1`] (RFC 9043), as of archives.

mod classic;
mod codes;
mod crc;
pub mod ffv1;
pub mod huffyuv;
mod parallel;

use std::fmt;

/// Units of work a byte of what is stored.
const BYTE_WORK: u64 = 4;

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

/// What the planes of a picture are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colours {
    /// Light alone.
    Grey,
    /// Light and two colours, which have so many times half as many samples across and down.
    Yuv { across: u8, down: u8 },
    /// Red, green and blue.
    Rgb,
}

/// What a picture is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    /// Bits of a sample, 8 to 16.
    pub depth: u32,
    pub colours: Colours,
    /// After the others there is a plane that says how opaque each pixel is.
    pub has_alpha: bool,
}

impl Info {
    fn planes(&self) -> usize {
        let own = if self.colours == Colours::Grey { 1usize } else { 3 };
        own.saturating_add(usize::from(self.has_alpha))
    }

    /// The size of a plane. (Half of an odd number is one more than its half cut off.)
    fn side(&self, plane: usize) -> (usize, usize) {
        let own = (size(self.width), size(self.height));
        match self.colours {
            Colours::Yuv { across, down } if matches!(plane, 1 | 2) => {
                let less = |own: usize, by: u8| own.div_ceil(1usize.wrapping_shl(by.into()));
                (less(own.0, across), less(own.1, down))
            }
            Colours::Grey | Colours::Yuv { .. } | Colours::Rgb => own,
        }
    }

    fn samples(&self) -> u64 {
        let one = |plane| {
            let (width, height) = self.side(plane);
            wide(width).saturating_mul(wide(height))
        };
        (0..self.planes()).map(one).fold(0, u64::saturating_add)
    }

    fn check(&self, limits: Limits) -> Result<(), Error> {
        let Self { width, height, .. } = *self;
        if width == 0 || height == 0 {
            return Err(Error::Corrupt("pictures without pixels"));
        }
        if width.max(height) > limits.max_side
            || u64::from(width).saturating_mul(height.into()) > limits.max_pixels
        {
            return Err(Error::TooLarge { width, height });
        }
        Ok(())
    }
}

/// Samples of 8 bits, or of more: those are in the lower bits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Samples {
    Eight(Vec<u8>),
    More(Vec<u16>),
}

/// One plane of a picture, line after line from the top.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub samples: Samples,
}

/// A decoded picture, as it is stored: nothing is turned into other colours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub info: Info,
    /// Light and the two colours; or red, green and blue; and then how opaque it is.
    pub planes: Vec<Plane>,
    /// Whether all of it was there.
    pub complete: bool,
    /// How much work it was.
    pub work: u64,
}

/// Makes a picture of planes, whose lines may be stored from the lowest up; in the memory of one that is not needed any more.
fn finish<'a>(
    info: Info,
    planes: impl Iterator<Item = &'a [u16]>,
    from_below: bool,
    (complete, work): (bool, u64),
    room: Option<Picture>,
) -> Result<Picture, Error> {
    let mut own = room.map(|own| own.planes).unwrap_or_default();
    own.reverse();
    let mut all = Vec::new();
    all.try_reserve_exact(info.planes()).map_err(|_e| Error::OutOfMemory)?;
    for (number, from) in (0..usize::MAX).zip(planes) {
        let (width, height) = info.side(number);
        let old = own.pop().map(|own| own.samples);
        let samples = if info.depth > 8 {
            let to = if let Some(Samples::More(own)) = old { own } else { Vec::new() };
            Samples::More(lines(to, from, width, from_below, |own| own)?)
        } else {
            let to = if let Some(Samples::Eight(own)) = old { own } else { Vec::new() };
            Samples::Eight(lines(to, from, width, from_below, |own| own.to_le_bytes()[0])?)
        };
        all.push(Plane { width, height, samples });
    }
    Ok(Picture { info, planes: all, complete, work })
}

fn lines<T>(
    mut to: Vec<T>,
    from: &[u16],
    width: usize,
    from_below: bool,
    one: impl Fn(u16) -> T,
) -> Result<Vec<T>, Error> {
    to.clear();
    to.try_reserve_exact(from.len()).map_err(|_e| Error::OutOfMemory)?;
    let mut rows = from.chunks(width.max(1));
    while let Some(row) = if from_below { rows.next_back() } else { rows.next() } {
        to.extend(row.iter().map(|own| one(*own)));
    }
    Ok(to)
}

fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

fn wide(v: usize) -> u64 {
    u64::try_from(v).unwrap_or(u64::MAX)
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

fn bytes(long: usize) -> u64 {
    wide(long).saturating_mul(BYTE_WORK)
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
