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
//! APV, Advanced Professional Video (RFC 9924), which phones and cameras record films in that are to be edited: light and two colours, red, green and blue, with and without
//! alpha, and grey, of 10 to 16 bits. Held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and all work is known before it is done. Any picture can be had at
//! once, for none is made of another.

mod codes;
mod frame;
mod header;
#[cfg(test)]
mod made;
mod parallel;
#[cfg(test)]
mod tests;
mod transform;

use header::Header;
pub use header::{Notes, Units};
use std::fmt;
use std::sync::atomic::AtomicBool;

/// Units of work a sample, whatever is in it.
const SAMPLE_WORK: u64 = 4;
/// And a byte of what is stored.
const BYTE_WORK: u64 = 20;

/// Why a picture could not be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The data ended inside a header.
    Truncated,
    /// A valid film this decoder does not handle.
    Unsupported(&'static str),
    /// There is no picture in the sample, but only other things.
    NoPicture,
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
            Self::Truncated => f.write_str("the APV picture is truncated"),
            Self::Unsupported(what) => write!(f, "unsupported APV film: {what}"),
            Self::NoPicture => f.write_str("there is no picture in the APV sample"),
            Self::Corrupt(what) => write!(f, "corrupt APV film: {what}"),
            Self::TooLarge { width, height } => {
                write!(f, "a {width}×{height} APV picture is larger than the limits allow")
            }
            Self::WorkLimit => f.write_str("the APV picture needs more work than the limits allow"),
            Self::OutOfMemory => f.write_str("no memory for the APV picture"),
            Self::Stopped => f.write_str("the APV picture is wanted no more"),
        }
    }
}

impl std::error::Error for Error {}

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

/// How samples are to be understood, as numbers of ITU-T H.273; 2 is "not known".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Colour {
    pub primaries: u8,
    pub transfer: u8,
    pub matrix: u8,
    /// Black is 0 and white all ones, and not 16 and 235 of 255.
    pub is_full: bool,
}

/// What the planes of a picture are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Grey,
    /// Light, blue less that, and red less that, of which colours have half as many samples in a line (4:2:2).
    Half,
    /// Three planes of one size: light and colours, or, if [`Colour::matrix`] is 0, green, blue and red.
    Full,
    /// The same, and a fourth, which is how opaque a pixel is.
    Four,
}

impl Kind {
    /// How many planes there are.
    #[must_use]
    pub const fn planes(self) -> usize {
        match self {
            Self::Grey => 1,
            Self::Half | Self::Full => 3,
            Self::Four => 4,
        }
    }
}

/// What is said of a frame before its samples.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub width: u32,
    pub height: u32,
    pub kind: Kind,
    /// Bits of a sample: 10 to 16.
    pub depth: u32,
    pub colour: Colour,
    /// The profile, 33 for 4:2:2 with 10 bits (9.3), the level times 30, and the band of its rate, 0 to 3.
    pub profile: u8,
    pub level: u8,
    pub band: u32,
}

/// One plane of a picture, line after line.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Plane {
    pub width: usize,
    pub height: usize,
    pub samples: Vec<u16>,
}

impl Plane {
    /// The same memory for a plane of this size, if it is enough; what is in it means nothing.
    fn again(self, width: usize, height: usize) -> Result<Self, Error> {
        let Self { mut samples, .. } = self;
        let count = width.saturating_mul(height);
        if samples.capacity() < count {
            // (Not a copy of what was there.)
            samples = Vec::new();
            samples.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        }
        samples.resize(count, 0);
        Ok(Self { width, height, samples })
    }
}

/// A picture, as it is stored: nothing is turned into other colours.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picture {
    pub info: Info,
    /// As many as [`Info::kind`] has; what is left is empty.
    pub planes: [Plane; 4],
    /// All of it was there and could be read.
    pub complete: bool,
}

/// What a unit of a sample is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum What {
    /// The frame that is the picture of the film.
    Primary,
    /// Another view of the same.
    Second,
    /// A smaller picture of the same.
    Preview,
    /// How far away things are.
    Depth,
    /// How opaque the picture of the same group is.
    Alpha,
    /// What frames there are.
    About,
    /// See [`Unit::notes`].
    Notes,
    Filler,
    /// What is not known here, by its number.
    Other(u8),
}

/// A part of a sample: a frame, or something else.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unit<'a> {
    pub what: What,
    /// What belongs together has the same number.
    pub group: u16,
    pub data: &'a [u8],
}

impl<'a> Unit<'a> {
    /// What is noted in it, if it is [`What::Notes`]: a number that says what each is (4: of ITU-T T.35, as HDR10+; 5: the screen that it was made on; 6: how bright it gets; 170: by a
    /// UUID), and its bytes (RFC 9924, 8).
    #[must_use]
    pub fn notes(&self) -> Notes<'a> {
        Notes::new(self)
    }

    /// Whether it is a frame, which [`Decoder::frame`] can decode.
    #[must_use]
    pub const fn is_frame(&self) -> bool {
        matches!(
            self.what,
            What::Primary | What::Second | What::Preview | What::Depth | What::Alpha
        )
    }
}

/// The units of a sample of a film.
///
/// # Errors
/// [`Error::Truncated`] and [`Error::Corrupt`] if it does not begin as one.
pub fn units(sample: &[u8]) -> Result<Units<'_>, Error> {
    Units::new(sample)
}

/// Memory that is used again for the next picture.
#[derive(Clone, Debug, Default)]
pub struct Room {
    planes: [Plane; 4],
}

impl Room {
    /// Takes the memory of a picture that is wanted no more.
    pub fn take(&mut self, picture: Picture) {
        self.planes = picture.planes;
    }
}

/// A number of a header, as what is counted in memory is.
pub(crate) fn size(own: u32) -> usize {
    usize::try_from(own).unwrap_or(usize::MAX)
}

/// The frame that is the picture of a sample.
fn primary(sample: &[u8]) -> Result<Unit<'_>, Error> {
    units(sample)?.find(|own| own.what == What::Primary).ok_or(Error::NoPicture)
}

/// How much work a frame is.
fn cost(header: &Header<'_>) -> u64 {
    let Info { width, height, kind, .. } = header.info;
    let blocks = u64::from(width.div_ceil(16)).saturating_mul(height.div_ceil(16).into());
    let pixels = blocks.saturating_mul(16 * 16);
    let pixels = match kind {
        Kind::Grey => pixels,
        Kind::Half => pixels.saturating_mul(2),
        Kind::Full => pixels.saturating_mul(3),
        Kind::Four => pixels.saturating_mul(4),
    };
    let bytes = u64::try_from(header.data.len()).unwrap_or(u64::MAX);
    pixels.saturating_mul(SAMPLE_WORK).saturating_add(bytes.saturating_mul(BYTE_WORK))
}

/// Decodes pictures.
#[derive(Clone, Copy, Debug)]
pub struct Decoder {
    limits: Limits,
    threads: usize,
}

impl Decoder {
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self { limits, threads: 1 }
    }

    /// On up to `threads` threads, that of the caller among them.
    #[cfg(feature = "threads")]
    #[must_use]
    pub fn on_threads(self, threads: std::num::NonZeroUsize) -> Self {
        Self { threads: threads.get(), ..self }
    }

    fn header<'a>(&self, unit: &Unit<'a>) -> Result<Header<'a>, Error> {
        if !unit.is_frame() {
            return Err(Error::NoPicture);
        }
        let header = Header::read(unit.data)?;
        header.check(self.limits)?;
        Ok(header)
    }

    /// What a sample of a film says of its picture.
    ///
    /// # Errors
    /// Why it cannot be decoded.
    pub fn info(&self, sample: &[u8]) -> Result<Info, Error> {
        Ok(self.header(&primary(sample)?)?.info)
    }

    /// The work that the picture of a sample is, as [`Limits::max_work`] counts it: known from its size and the length of its data.
    ///
    /// # Errors
    /// Why it cannot be decoded, for what its header says.
    pub fn work(&self, sample: &[u8]) -> Result<u64, Error> {
        Ok(cost(&self.header(&primary(sample)?)?))
    }

    /// The picture of a sample. `stop` may be set by another thread: it is heard within a few lines.
    ///
    /// # Errors
    /// Why there is none. Of what is damaged as much is read as there is, and [`Picture::complete`] is false.
    pub fn picture(&self, sample: &[u8], stop: &AtomicBool) -> Result<Picture, Error> {
        self.picture_in(sample, stop, &mut Room::default())
    }

    /// [`Self::picture`], in memory that was used before. What was in it makes no difference.
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn picture_in(
        &self,
        sample: &[u8],
        stop: &AtomicBool,
        room: &mut Room,
    ) -> Result<Picture, Error> {
        self.frame(&primary(sample)?, stop, room)
    }

    /// Any frame of a sample: another view, a small picture, how far things are, or how opaque.
    ///
    /// # Errors
    /// As [`Self::picture`].
    pub fn frame(
        &self,
        unit: &Unit<'_>,
        stop: &AtomicBool,
        room: &mut Room,
    ) -> Result<Picture, Error> {
        let header = self.header(unit)?;
        if cost(&header) > self.limits.max_work {
            return Err(Error::WorkLimit);
        }
        let (planes, complete) = frame::make(&header, (self.threads, stop), room)?;
        Ok(Picture { info: header.info, planes, complete })
    }
}
