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
//! DV (SMPTE 314M, and IEC 61834 for what camcorders for the home do otherwise): video and sound of tapes, 25 and 50 Mb/s. Held to the
//! Paranoid standard (docs/plan.md): no `unsafe`, no panics. A frame has always the same size and stands for itself, with all that belongs to it: picture,
//! sound, time code and when it was recorded.

mod packs;
mod picture;
mod segment;
mod sound;
mod tables;

pub use packs::{Moment, TimeCode};
pub use sound::Sound;
use std::fmt;

/// Why a frame could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended before the frame did.
    Truncated,
    /// A valid film this decoder does not handle.
    Unsupported(&'static str),
    /// Not valid.
    Corrupt(&'static str),
    /// Memory for the decode could not be had.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("the DV frame is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported DV film: {what}"),
            Self::Corrupt(what) => write!(f, "corrupt DV film: {what}"),
            Self::OutOfMemory => f.write_str("no memory for the DV frame"),
        }
    }
}

impl std::error::Error for Error {}

/// How many samples of colour there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sampling {
    /// One of each for four pixels side by side.
    Four11,
    /// One of each for two pixels side by side and two lines.
    Four20,
    /// One of each for two pixels side by side.
    Four22,
}

/// What a frame says of its picture. Its colours are those of ITU-R BT.601, brightness from 16 to 235.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::struct_excessive_bools, reason = "what a frame says, each for itself")]
pub struct Info {
    pub width: usize,
    /// 480 for 30 pictures a second (a thousandth less), 576 for 25.
    pub height: usize,
    pub sampling: Sampling,
    /// Bytes of a frame.
    pub size: usize,
    /// Pictures a second, as a fraction.
    pub rate: (u32, u32),
    /// To be shown as 16:9, and not as 4:3.
    pub is_wide: bool,
    /// All lines are of one time; or every other line is of half a picture later.
    pub is_progressive: bool,
    /// The first line is among those that come first: rarely.
    pub top_first: bool,
    /// The picture is the one before it again.
    pub is_repeated: bool,
    pub time_code: Option<TimeCode>,
    /// When it was recorded, by the camera's clock.
    pub recorded: Option<Moment>,
}

/// One plane of a picture, line after line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub samples: Vec<u8>,
}

/// A picture, as it is stored: nothing is turned into other colours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub info: Info,
    /// Brightness, blue less that, and red less that.
    pub planes: [Plane; 3],
    /// All of it could be read, and it says of no part that it is damaged.
    pub complete: bool,
}

/// What the first of a frame's bytes say of it: 480 of them are enough for how large it is, and all for the rest.
///
/// # Errors
/// Why it cannot be decoded.
pub fn info(data: &[u8]) -> Result<Info, Error> {
    packs::info(data)
}

/// The picture of a frame.
///
/// # Errors
/// Why there is none.
pub fn picture(data: &[u8]) -> Result<Picture, Error> {
    let info = info(data)?;
    picture::make(info, data.get(..info.size).ok_or(Error::Truncated)?)
}

/// The sound of a frame: none if it has none.
///
/// # Errors
/// Why it cannot be read.
pub fn sound(data: &[u8]) -> Result<Option<Sound>, Error> {
    let info = info(data)?;
    sound::make(info, data.get(..info.size).ok_or(Error::Truncated)?)
}

/// So many of the same.
fn many<T: Clone>(count: usize, own: T) -> Result<Vec<T>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    all.resize(count, own);
    Ok(all)
}
