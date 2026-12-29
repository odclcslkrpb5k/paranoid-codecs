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
#![doc = include_str!("../README.md")]

mod backward;
mod backward_numbers;
mod book;
mod cook;
mod cook_numbers;
mod cook_pairs;
#[cfg(test)]
mod tests;

use backward::Backward;
use cook::Cook;
use std::fmt;

/// Frames of [`COOK`] that a decoder must be given before those that are to be heard, where it does not begin at the start: each reaches into the next.
const LEAD: u32 = 1;
/// Frames of [`SECOND`], whose filters are found from the sound before: measured with a public file, as the README says. They take three seconds,
/// and a thousandth of one to decode.
const LEAD_SECOND: u32 = 150;
/// How files call the sound of `RealAudio` G2 and later ones.
pub const COOK: [u8; 4] = *b"cook";
/// And that of `RealAudio` 2, "28.8".
pub const SECOND: [u8; 4] = *b"28_8";

/// What is louder is not what it was: a million times as loud as is meant. It is silent instead, as is what is no number.
const LOUDEST: f32 = 1e6;
/// Bytes of a frame at the most: no file has longer ones, for there is one number of 16 bits for it.
const LONGEST: usize = 0xFFFF;

/// Why there is no sound.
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

/// What a file says of its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format<'a> {
    /// How the file calls the codec: [`COOK`] or [`SECOND`].
    pub codec: [u8; 4],
    pub channels: usize,
    /// Samples of each channel a second.
    pub rate: u32,
    /// Bytes of a frame.
    pub size: usize,
    /// What sets up the codec.
    pub setup: &'a [u8],
}

fn two(own: &[u8], at: usize) -> Option<usize> {
    own.get(at..)?.first_chunk().map(|own| u16::from_be_bytes(*own).into())
}

/// Where what follows a text begins, which has its length before it.
fn after(own: &[u8], at: usize) -> Option<usize> {
    at.checked_add(1)?.checked_add((*own.get(at)?).into())
}

impl<'a> Format<'a> {
    /// Reads the head of a track of sound, which `paranoid-film` has as its `priv`, from `.ra` on.
    #[must_use]
    pub fn read(own: &'a [u8]) -> Option<Self> {
        own.starts_with(b".ra\xFD").then_some(())?;
        let at = match two(own, 4)? {
            4 => 48usize,
            5 => 54,
            _ => return None,
        };
        let (rate, channels) = (two(own, at)?, two(own, at.checked_add(6)?)?);
        let name = at.checked_add(8)?;
        // (Two names: how its packets are woven, and the codec. Three bytes after them nobody knows, and one more in the later version.)
        let (codec, setup) = if at == 54 {
            (name.checked_add(4)?, name.checked_add(12)?)
        } else {
            let own_at = after(own, name)?;
            (own_at.checked_add(1)?, after(own, own_at)?.checked_add(3)?)
        };
        let codec = own.get(codec..)?.first_chunk().copied()?;
        let rate = u32::try_from(rate).ok()?;
        if codec == SECOND {
            // (Nothing sets it up. How long a frame is has another place.)
            return Some(Self { codec, channels, rate, size: two(own, 26)?, setup: &[] });
        }
        let long = own.get(setup..)?.first_chunk().map(|own| u32::from_be_bytes(*own))?;
        let setup = own.get(setup.checked_add(4)?..)?.get(..usize::try_from(long).ok()?)?;
        Some(Self { codec, channels, rate, size: two(own, 44)?, setup })
    }
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Those of all channels for a time, and then those for the next: from -1 to 1, or a little beyond.
    pub samples: &'a [f32],
    /// Some of the packet is not what it was: that is silent.
    pub is_damaged: bool,
}

/// The kinds that there are.
#[expect(clippy::large_enum_variant, reason = "a decoder has one of them")]
#[derive(Clone, Debug)]
enum Kind {
    Cook(Cook),
    Second(Backward),
}

/// Decodes packets.
#[derive(Clone, Debug)]
pub struct Decoder {
    own: Kind,
    size: usize,
    channels: usize,
    sound: Vec<f32>,
}

impl Decoder {
    /// # Errors
    /// If the format is not known, or there is no memory.
    pub fn new(format: &Format<'_>) -> Result<Self, Error> {
        let own = match format.codec {
            COOK if (1..=LONGEST).contains(&format.size) => Kind::Cook(Cook::new(format)?),
            SECOND if (format.size, format.channels) == (backward::SIZE, 1) => {
                Kind::Second(Backward::new())
            }
            _ => return Err(Error::Unknown),
        };
        Ok(Self { own, size: format.size, channels: format.channels, sound: Vec::new() })
    }

    /// How many channels the sound has.
    #[must_use]
    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Where the channels are to be heard, as a `WAVEFORMATEXTENSIBLE` says it: a bit for each, in their order. 0 if that is not told.
    #[must_use]
    pub fn speakers(&self) -> u32 {
        match &self.own {
            Kind::Cook(own) => own.speakers(),
            Kind::Second(_) => 0,
        }
    }

    /// Bytes of a frame: a packet can have several.
    #[must_use]
    pub fn size(&self) -> usize {
        self.size
    }

    /// Frames that a decoder must be given before those that are to be heard, where it does not begin at the start.
    #[must_use]
    pub fn lead(&self) -> u32 {
        match &self.own {
            Kind::Cook(_) => LEAD,
            Kind::Second(_) => LEAD_SECOND,
        }
    }

    /// Makes the sound of a packet: one frame, or several one after the other.
    ///
    /// # Errors
    /// If there is no memory. What is damaged is no error.
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.sound.clear();
        let mut is_damaged = false;
        for frame in packet.chunks(self.size.max(1)) {
            let (own, is_good) = match &mut self.own {
                Kind::Cook(own) => own.frame(frame),
                Kind::Second(own) => own.frame(frame),
            };
            is_damaged |= !is_good;
            self.sound.try_reserve(own.len()).ok().ok_or(Error::OutOfMemory)?;
            self.sound.extend_from_slice(own);
        }
        Ok(Frame { samples: &self.sound, is_damaged })
    }

    /// Forgets all sound: for a packet that does not follow the last one.
    pub fn reset(&mut self) {
        match &mut self.own {
            Kind::Cook(own) => own.reset(),
            Kind::Second(own) => own.reset(),
        }
    }
}

/// Makes a list as long as it is to be.
fn grow<T: Clone>(to: &mut Vec<T>, count: usize, own: T) -> Result<(), Error> {
    to.try_reserve_exact(count.saturating_sub(to.len())).ok().ok_or(Error::OutOfMemory)?;
    to.resize(count, own);
    Ok(())
}

/// To 32 bits.
#[inline]
fn narrow(own: f64) -> f32 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "to the nearest")]
    let own = own as f32;
    own
}

/// What is no number is not less than anything: it is silent.
#[inline]
fn heard(own: f32) -> f32 {
    if own.abs() < LOUDEST { own } else { 0.0 }
}
