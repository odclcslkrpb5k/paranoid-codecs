//! Pictures of 16 bits a sample.

use crate::{Channels, Error, Raster, Size, sample_len};
use std::fmt;

/// As a [`Raster`], but samples are of 16 bits: 65535 is white, and wholly opaque.
#[derive(Clone, PartialEq, Eq)]
pub struct Deep {
    size: Size,
    channels: Channels,
    samples: Vec<u16>,
}

impl fmt::Debug for Deep {
    /// The samples are summarised, as a raster's are.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Deep")
            .field("size", &self.size)
            .field("channels", &self.channels)
            .field("samples", &format_args!("{} samples", self.samples.len()))
            .finish()
    }
}

/// What a sample of 8 bits is multiplied by to be one of 16: 65535 / 255, so that white stays white.
const WIDER: u16 = 257;

impl Deep {
    /// From samples, a row after the other.
    ///
    /// # Errors
    /// [`Error::WrongLength`] if there are not as many as there are to be.
    pub fn new(size: Size, channels: Channels, samples: Vec<u16>) -> Result<Self, Error> {
        let expected = sample_len(size, channels)?;
        if samples.len() != expected {
            let long = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
            return Err(Error::WrongLength {
                expected: long(expected),
                found: long(samples.len()),
            });
        }
        Ok(Self { size, channels, samples })
    }

    /// The same picture as one of 8 bits a sample.
    ///
    /// # Errors
    /// [`Error::TooLarge`] if there is no memory for it.
    pub fn of(raster: &Raster) -> Result<Self, Error> {
        let samples = Self::widened(raster.samples())?;
        Ok(Self { size: raster.size(), channels: raster.channels(), samples })
    }

    /// Samples of 8 bits as ones of 16.
    ///
    /// # Errors
    /// [`Error::TooLarge`] if there is no memory for them.
    pub fn widened(samples: &[u8]) -> Result<Vec<u16>, Error> {
        let mut out = Vec::new();
        out.try_reserve_exact(samples.len()).map_err(|_e| Error::TooLarge)?;
        out.extend(samples.iter().map(|own| u16::from(*own).wrapping_mul(WIDER)));
        Ok(out)
    }

    #[must_use]
    pub fn size(&self) -> Size {
        self.size
    }

    #[must_use]
    pub fn channels(&self) -> Channels {
        self.channels
    }

    #[must_use]
    pub fn samples(&self) -> &[u16] {
        &self.samples
    }

    #[must_use]
    pub fn into_samples(self) -> Vec<u16> {
        self.samples
    }
}
