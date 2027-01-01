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
//! Pixel buffers shared by the paranoid codecs (docs/plan.md §4): a [`Raster`] of 8-bit samples,
//! one to four interleaved components a pixel, the last optionally alpha; and the 2×2 halving
//! and [`Pyramid`] that consumers shrink rasters with. And [`Light`], pictures that may be brighter
//! than white, with what makes them ones to show; and [`Deep`], pictures of 16 bits a sample.
//!
//! A raster's samples always hold exactly `width × height × components` bytes: [`Raster::new`]
//! refuses anything else, so code reading a raster never meets a short one.

mod deep;
mod light;
mod pyramid;

pub use deep::Deep;
pub use light::{Light, Look, Primaries, Shade, from_half, to_light};
pub use pyramid::{Pyramid, halve};

use std::fmt;
use std::num::NonZeroU32;

/// A raster's dimensions, each at least 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Size {
    width: NonZeroU32,
    height: NonZeroU32,
}

impl Size {
    /// `None` when either side is 0.
    #[must_use]
    pub fn new(width: u32, height: u32) -> Option<Self> {
        Some(Self { width: NonZeroU32::new(width)?, height: NonZeroU32::new(height)? })
    }

    #[must_use]
    pub fn width(self) -> u32 {
        self.width.get()
    }

    #[must_use]
    pub fn height(self) -> u32 {
        self.height.get()
    }

    /// The pixel count (at most 2^64 - 2^33 + 1: it cannot overflow).
    #[must_use]
    pub fn pixels(self) -> u64 {
        u64::from(self.width()).saturating_mul(u64::from(self.height()))
    }
}

/// How a pixel's samples are laid out: 1 to 4 components, the last of them alpha when `alpha`.
/// What the components mean (grey, RGB, CMYK, YCbCr) is the producer's to say: a codec states it
/// alongside the raster.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Channels {
    count: u8,
    alpha: bool,
}

impl Channels {
    /// Grey.
    pub const GREY: Self = Self { count: 1, alpha: false };
    /// Three colour components.
    pub const RGB: Self = Self { count: 3, alpha: false };
    /// Three colour components and alpha (straight, not premultiplied).
    pub const RGBA: Self = Self { count: 4, alpha: true };
    /// Four colour components (CMYK, YCCK).
    pub const FOUR: Self = Self { count: 4, alpha: false };

    /// `count` components, the last alpha when `alpha`; `None` unless `count` is 1 to 4, or with
    /// alpha and a single component (alpha needs a colour beside it).
    #[must_use]
    pub fn new(count: u8, alpha: bool) -> Option<Self> {
        let ok = (1..=4).contains(&count) && !(alpha && count == 1);
        ok.then_some(Self { count, alpha })
    }

    /// Components a pixel.
    #[must_use]
    pub fn count(self) -> usize {
        usize::from(self.count)
    }

    /// Whether the last component is alpha.
    #[must_use]
    pub fn alpha(self) -> bool {
        self.alpha
    }
}

/// Why a raster could not be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// The samples are not `width × height × components` bytes.
    WrongLength { expected: u64, found: u64 },
    /// `width × height × components` does not fit in memory on this platform.
    TooLarge,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongLength { expected, found } => {
                write!(f, "a raster needs {expected} sample bytes, not {found}")
            }
            Self::TooLarge => f.write_str("the raster is too large for this platform"),
        }
    }
}

impl std::error::Error for Error {}

/// 8-bit samples, row by row, top to bottom, components interleaved.
#[derive(Clone, PartialEq, Eq)]
pub struct Raster {
    size: Size,
    channels: Channels,
    samples: Vec<u8>,
}

impl fmt::Debug for Raster {
    /// The samples are summarised: a raster may hold hundreds of megabytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Raster")
            .field("size", &self.size)
            .field("channels", &self.channels)
            .field("samples", &format_args!("{} bytes", self.samples.len()))
            .finish()
    }
}

/// The byte length of a raster of `size` and `channels`, if it fits in a `usize`.
///
/// # Errors
/// [`Error::TooLarge`] when it does not.
pub fn sample_len(size: Size, channels: Channels) -> Result<usize, Error> {
    let len = size.pixels().checked_mul(u64::from(channels.count)).ok_or(Error::TooLarge)?;
    usize::try_from(len).map_err(|_e| Error::TooLarge)
}

impl Raster {
    /// # Errors
    /// [`Error::WrongLength`] unless `samples` holds exactly `width × height × components`
    /// bytes; [`Error::TooLarge`] when that does not fit in memory here.
    pub fn new(size: Size, channels: Channels, samples: Vec<u8>) -> Result<Self, Error> {
        let expected = sample_len(size, channels)?;
        if samples.len() != expected {
            let as_u64 = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
            return Err(Error::WrongLength {
                expected: as_u64(expected),
                found: as_u64(samples.len()),
            });
        }
        Ok(Self { size, channels, samples })
    }

    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    #[must_use]
    pub fn channels(&self) -> Channels {
        self.channels
    }

    /// The samples: `width × height × components` bytes.
    #[must_use]
    pub fn samples(&self) -> &[u8] {
        &self.samples
    }

    /// The samples, taken out of the raster.
    #[must_use]
    pub fn into_samples(self) -> Vec<u8> {
        self.samples
    }

    /// Row `y` (`None` past the last).
    #[must_use]
    pub fn row(&self, y: u32) -> Option<&[u8]> {
        let len = usize::try_from(self.size.width()).ok()?.checked_mul(self.channels.count())?;
        let start = usize::try_from(y).ok()?.checked_mul(len)?;
        self.samples.get(start..start.checked_add(len)?)
    }
}
