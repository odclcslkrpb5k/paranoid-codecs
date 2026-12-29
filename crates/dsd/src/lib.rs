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

mod bits;
mod packed;
mod slow;

use packed::Tables;
pub use slow::Past;
use std::fmt;

/// The most channels: those of SACDs.
pub const CHANNELS: usize = 6;
/// Packets that a decoder must be given before the one that is to be heard, where it does not begin at the start: of the seven bytes before it a sample is
/// made as well.
pub const LEAD: u32 = 1;
/// The highest rate: 512 times that of CDs in bits, and an eighth of that in samples.
const FASTEST: u32 = 512 * 44_100 / 8;
/// So many packed frames there are in a second.
const FRAMES: u32 = 75;

/// Why there is no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(why) => to.write_str(why),
            Self::OutOfMemory => to.write_str("out of memory"),
        }
    }
}

impl std::error::Error for Error {}

/// How packets are stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    /// `DSD `: bytes of eight bits, the first of which is the highest, one of each channel after the other.
    Plain,
    /// `DST `: packed, 75 frames a second.
    Packed,
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    /// Samples of 24 bits, an eighth as many as there were bits, one of each channel after the other.
    pub samples: &'a [i32],
    /// The bits themselves, one byte of each channel after the other, for what can play them as they are.
    pub bits: &'a [u8],
    /// It could not be unpacked and is silent, or had no byte for some of the channels.
    pub is_damaged: bool,
}

/// Decodes packets, as `paranoid-film` gives them.
#[derive(Clone, Debug)]
pub struct Decoder {
    channels: usize,
    /// How many bytes of each channel a packed frame has.
    long: usize,
    tables: Option<Tables>,
    past: [Past; CHANNELS],
    bits: Vec<u8>,
    samples: Vec<i32>,
}

impl Decoder {
    /// Of sound with so many channels and samples a second, an eighth of the bits: 352,800 for SACDs.
    ///
    /// # Errors
    /// If there are more channels than [`CHANNELS`], or none, if the rate is one that no such sound has, or there is no memory.
    pub fn new(form: Form, channels: u32, rate: u32) -> Result<Self, Error> {
        let channels = usize::try_from(channels).ok().filter(|own| (1..=CHANNELS).contains(own));
        let channels = channels.ok_or(Error::Invalid("not one to six channels"))?;
        if !(1..=FASTEST).contains(&rate) {
            return Err(Error::Invalid("not a rate of such sound"));
        }
        let tables = match form {
            Form::Plain => None,
            Form::Packed if rate.is_multiple_of(FRAMES) => Some(Tables::new()?),
            Form::Packed => return Err(Error::Invalid("not a rate of packed sound")),
        };
        let long = usize::try_from(rate.wrapping_div(FRAMES)).unwrap_or(0);
        Ok(Self {
            channels,
            long,
            tables,
            past: [Past::default(); CHANNELS],
            bits: Vec::new(),
            samples: Vec::new(),
        })
    }

    /// Forgets what was before: the next packet is the first, or one elsewhere.
    pub fn reset(&mut self) {
        self.past = [Past::default(); CHANNELS];
    }

    /// The sound of a packet. One that is packed has always as much as all others.
    ///
    /// # Errors
    /// If there is no memory.
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.bits.clear();
        let mut is_damaged = false;
        if let Some(tables) = &mut self.tables {
            let all = self.long.saturating_mul(self.channels);
            self.bits.try_reserve(all).map_err(|_unavailable| Error::OutOfMemory)?;
            self.bits.resize(all, 0);
            is_damaged = tables.unpack(packet, self.channels, &mut self.bits).is_none();
            if is_damaged {
                packed::hush(&mut self.bits);
            }
        } else {
            let more = packet.len().checked_rem(self.channels).unwrap_or(0);
            let all = packet.len().saturating_sub(more);
            is_damaged |= more > 0;
            self.bits.try_reserve(all).map_err(|_unavailable| Error::OutOfMemory)?;
            self.bits.extend_from_slice(packet.get(..all).unwrap_or_default());
        }
        self.samples.clear();
        self.samples.try_reserve(self.bits.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        for own in self.bits.chunks_exact(self.channels.max(1)) {
            for (own, past) in own.iter().zip(&mut self.past) {
                self.samples.push(past.sample(*own));
            }
        }
        Ok(Frame { samples: &self.samples, bits: &self.bits, is_damaged })
    }
}
