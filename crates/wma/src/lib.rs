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
//! A decoder of Windows Media Audio, versions 1 and 2, as of .wma and .wmv files, held to the Paranoid standard (docs/plan.md): no `unsafe`, no
//! panics, and any packet from the one before it on.
//!
//! There is no public description of it. How it was found out is in the README.

mod bits;
mod book;
mod old_codes;
mod old_numbers;
mod older;
mod transform;

use older::Older;
use std::f64::consts::PI;
use std::fmt;
use transform::{real, single};

/// How files call version 1, and version 2.
pub const FIRST: u16 = 0x160;
pub const SECOND: u16 = 0x161;

/// Packets that a decoder must be given before those that are to be heard, where it does not begin at the start: the first brings what began
/// before it, and the sound of the next still has some of what was not there.
pub const LEAD: u32 = 2;

/// What is louder is not what it was: a million times as loud as is meant. It is silent instead, as is what is no number.
const LOUDEST: f32 = 1e6;

/// Samples that one call makes at the most, or a packet more: three minutes of two channels. A file can say that packets have a byte each, and
/// each of them can have 15 frames that are silent.
const MOST: usize = 1 << 24;

/// Why there is no decoder, or no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// What is said of the sound is not what it was, or it is of a kind that is not known.
    Unknown,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
        })
    }
}

impl std::error::Error for Error {}

/// What a file says of its sound: the fields of a `WAVEFORMATEX`, as ASF, AVI, WAV and Matroska have it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format<'a> {
    /// Which kind it is: [`FIRST`] or [`SECOND`].
    pub tag: u16,
    pub channels: usize,
    /// Samples of each channel a second.
    pub rate: u32,
    /// Bytes a second.
    pub bytes: u32,
    /// Bytes of a packet.
    pub align: usize,
    /// What comes after those fields.
    pub extra: &'a [u8],
}

impl<'a> Format<'a> {
    /// Reads a `WAVEFORMATEX`, which `paranoid-film` has as the `priv` of a track.
    #[must_use]
    pub fn read(own: &'a [u8]) -> Option<Self> {
        let two = |at: usize| own.get(at..)?.first_chunk().map(|own| u16::from_le_bytes(*own));
        let four = |at: usize| own.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own));
        Some(Self {
            tag: two(0)?,
            channels: two(2)?.into(),
            rate: four(4)?,
            bytes: four(8)?,
            align: two(12)?.into(),
            extra: own.get(18..).unwrap_or_default(),
        })
    }
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Those of all channels for a time, left before right, and then those for the next: from -1 to 1, or a little beyond.
    pub samples: &'a [f32],
    /// Some of the packet is not what it was: that is silent.
    pub is_damaged: bool,
}

/// Decodes packets.
#[derive(Clone, Debug)]
pub struct Decoder {
    own: Older,
    sound: Vec<f32>,
}

impl Decoder {
    /// # Errors
    /// If the format is not known, or there is no memory.
    pub fn new(format: &Format<'_>) -> Result<Self, Error> {
        if !matches!(format.tag, FIRST | SECOND) {
            return Err(Error::Unknown);
        }
        Ok(Self { own: Older::new(format)?, sound: Vec::new() })
    }

    /// Samples of each channel that come before the first that was recorded: what an encoder needs to begin.
    #[must_use]
    pub fn lead(&self) -> usize {
        self.own.lead()
    }

    /// Makes the sound of a packet, or of several one after the other: that of all frames that end in them, which can be none.
    /// What is beyond some minutes is not read, and [`Frame::is_damaged`] is set.
    ///
    /// # Errors
    /// If there is no memory. What is damaged is no error.
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.sound.clear();
        // (One that is empty is one that was lost.)
        let mut is_damaged = packet.is_empty() && !self.own.packet(packet, &mut self.sound)?;
        for own in packet.chunks(self.own.align().max(1)) {
            if self.sound.len() >= MOST {
                is_damaged = true;
                break;
            }
            is_damaged |= !self.own.packet(own, &mut self.sound)?;
        }
        Ok(Frame { samples: &self.sound, is_damaged })
    }

    /// What is left when there is no further packet: one frame.
    ///
    /// # Errors
    /// If there is no memory.
    pub fn finish(&mut self) -> Result<Frame<'_>, Error> {
        self.sound.clear();
        self.own.finish(&mut self.sound)?;
        self.own.reset();
        Ok(Frame { samples: &self.sound, is_damaged: false })
    }

    /// Forgets all sound: for a packet that does not follow the last one.
    pub fn reset(&mut self) {
        self.own.reset();
    }
}

/// Makes a list as long as it is to be.
fn grow<T: Clone>(to: &mut Vec<T>, count: usize, own: T) -> Result<(), Error> {
    to.try_reserve(count.saturating_sub(to.len())).ok().ok_or(Error::OutOfMemory)?;
    to.resize(count, own);
    Ok(())
}

fn wide(own: usize) -> u64 {
    u64::try_from(own).unwrap_or(u64::MAX)
}

/// What is no number is not less than anything: it is silent.
#[inline]
fn heard(own: f32) -> f32 {
    if own.abs() < LOUDEST { own } else { 0.0 }
}

/// How a block begins where it has so many samples in common with the last: as a sine does.
fn rise(size: usize) -> Result<Vec<f32>, Error> {
    let mut own = Vec::new();
    grow(&mut own, size, 0.0)?;
    for (to, at) in own.iter_mut().zip(0..usize::MAX) {
        *to = single((PI / 2.0 * (real(at) + 0.5) / real(size)).sin());
    }
    Ok(own)
}
