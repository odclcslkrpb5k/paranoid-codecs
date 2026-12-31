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
//! ATRAC, Sony's sound of `MiniDiscs`, Walkmans and `PlayStations`, held to the Paranoid standard (docs/plan.md): no `unsafe` and no panics.
//!
//! [`Decoder::frame`] makes samples of packets that a file's reader has cut. It knows the first ATRAC ([`ONE`]), ATRAC3 ([`THREE`], and [`REAL`] of
//! `RealMedia`), and `ATRAC3plus` ([`PLUS`]).

mod bits;
mod one;
mod plus;
mod three;
mod wave;

use std::fmt;

/// The ATRAC of `MiniDiscs` (`.aea`).
pub const ONE: [u8; 4] = *b"atr1";
/// ATRAC3, as WAV and Sony's own files have it.
pub const THREE: [u8; 4] = *b"atr3";
/// ATRAC3, as `RealMedia` has it.
pub const REAL: [u8; 4] = *b"atrc";
/// `ATRAC3plus`, of WAV and Sony's own files.
pub const PLUS: [u8; 4] = *b"at3p";

/// The most channels.
const MOST_CHANNELS: usize = 8;
/// Bytes of a frame at the most: as many as Sony's files can say, and four times as many as any known file has.
const LONGEST: usize = 8192;
/// What the bytes of ATRAC3 are mixed with in `RealMedia`, four after four.
const MIXED: [u8; 4] = [0x53, 0x7F, 0x61, 0x03];
/// What the setup of `RealMedia` says where two channels are stored together.
const TOGETHER: [u8; 2] = [0, 0x12];
/// What is louder is not what it was: a million times as loud as is meant. It is silent instead, as is what is no number.
const LOUDEST: f32 = 1e6;

/// There is no memory for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutOfMemory;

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

impl From<OutOfMemory> for Error {
    fn from(_: OutOfMemory) -> Self {
        Self::OutOfMemory
    }
}

/// What a file says of its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format<'a> {
    /// [`ONE`], [`THREE`], [`REAL`] or [`PLUS`].
    pub codec: [u8; 4],
    pub channels: usize,
    /// Bytes of a frame of all channels.
    pub size: usize,
    /// What sets up the codec: the 14 bytes that follow a WAV's format, or the 10 or 12 of `RealMedia`. The first ATRAC and
    /// `ATRAC3plus` need nothing.
    pub setup: &'a [u8],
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
#[derive(Clone, Debug)]
enum Kind {
    One {
        tables: one::Tables,
        channels: Vec<one::Channel>,
    },
    Apart {
        tables: three::Tables,
        channels: Vec<three::Channel>,
    },
    Together {
        tables: three::Tables,
        pairs: Vec<three::Pair>,
        turned: Vec<u8>,
    },
    /// (There is one of the tables. They are many, and so not kept in here.)
    Plus {
        tables: Vec<plus::Tables>,
        units: Vec<plus::Unit>,
    },
}

/// Decodes packets.
#[derive(Clone, Debug)]
pub struct Decoder {
    own: Kind,
    size: usize,
    channels: usize,
    is_mixed: bool,
    /// A frame whose bytes were mixed.
    plain: Vec<u8>,
    sound: Vec<f32>,
}

/// So many of a kind.
fn many<T: Clone>(count: usize, own: &T) -> Result<Vec<T>, OutOfMemory> {
    let mut all = Vec::new();
    all.try_reserve_exact(count).map_err(|_unavailable| OutOfMemory)?;
    all.resize(count, own.clone());
    Ok(all)
}

/// Puts the samples of some channels among those of all.
fn put<const N: usize>(all: &mut [f32], channels: usize, first: usize, own: &[f32; N]) {
    for (to, own) in all.iter_mut().skip(first).step_by(channels.max(1)).zip(own) {
        *to = if own.abs() < LOUDEST { *own } else { 0.0 };
    }
}

impl Decoder {
    /// Frames that a decoder must be given before those that are to be heard, where it does not begin at the start: each lies over the next, the filters go
    /// back a little further, and how a tone of `ATRAC3plus` ends can hang on the frame before it began.
    pub const LEAD: usize = 3;

    /// # Errors
    /// If the format is not known, or there is no memory.
    pub fn new(format: &Format<'_>) -> Result<Self, Error> {
        let Format { codec, channels, size, setup } = *format;
        let share = size.checked_div(channels).filter(|own| *own > 0).ok_or(Error::Unknown)?;
        if channels > MOST_CHANNELS || size > LONGEST {
            return Err(Error::Unknown);
        }
        let is_together = match codec {
            ONE if share == one::SIZE => {
                let own = Kind::One {
                    tables: one::Tables::new()?,
                    channels: many(channels, &one::Channel::NEW)?,
                };
                return Ok(Self::with(own, format));
            }
            PLUS => {
                let units = plus::units(channels)?.ok_or(Error::Unknown)?;
                let mut tables = Vec::new();
                tables.try_reserve_exact(1).map_err(|_unavailable| Error::OutOfMemory)?;
                tables.push(plus::Tables::new()?);
                return Ok(Self::with(Kind::Plus { tables, units }, format));
            }
            // (Bytes 6 and 7 of the one, 8 and 9 of the other.)
            THREE => setup.get(6..8).ok_or(Error::Unknown)? != [0, 0],
            REAL => setup.get(8..10).ok_or(Error::Unknown)? == TOGETHER,
            _ => return Err(Error::Unknown),
        };
        let tables = three::Tables::new()?;
        let own = if is_together {
            if channels & 1 != 0 {
                return Err(Error::Unknown);
            }
            Kind::Together {
                tables,
                pairs: many(channels / 2, &three::Pair::NEW)?,
                turned: Vec::new(),
            }
        } else {
            Kind::Apart { tables, channels: many(channels, &three::Channel::NEW)? }
        };
        Ok(Self::with(own, format))
    }

    fn with(own: Kind, format: &Format<'_>) -> Self {
        Self {
            own,
            size: format.size,
            channels: format.channels,
            is_mixed: format.codec == REAL,
            plain: Vec::new(),
            sound: Vec::new(),
        }
    }

    /// Bytes of a frame: a packet can have several.
    #[must_use]
    pub fn size(&self) -> usize {
        self.size
    }

    /// Samples of a frame, of each channel.
    #[must_use]
    pub fn samples(&self) -> usize {
        match self.own {
            Kind::One { .. } => one::SAMPLES,
            Kind::Apart { .. } | Kind::Together { .. } => three::SAMPLES,
            Kind::Plus { .. } => plus::SAMPLES,
        }
    }

    /// Forgets all sound: what comes next is from another place.
    pub fn reset(&mut self) {
        match &mut self.own {
            Kind::One { channels, .. } => channels.fill(one::Channel::NEW),
            Kind::Apart { channels, .. } => channels.fill(three::Channel::NEW),
            Kind::Together { pairs, .. } => pairs.fill(three::Pair::NEW),
            Kind::Plus { units, .. } => units.iter_mut().for_each(plus::Unit::reset),
        }
    }

    /// Makes the sound of a packet: one frame, or several one after the other.
    ///
    /// # Errors
    /// If there is no memory. What is damaged is no error.
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.sound.clear();
        let long = self.samples().saturating_mul(self.channels);
        let mut is_damaged = false;
        for frame in packet.chunks(self.size.max(1)) {
            let from = self.sound.len();
            let to = from.saturating_add(long);
            self.sound.try_reserve(long).map_err(|_unavailable| Error::OutOfMemory)?;
            self.sound.resize(to, 0.0);
            let plain = if self.is_mixed {
                self.plain.clear();
                self.plain.try_reserve(frame.len()).map_err(|_unavailable| Error::OutOfMemory)?;
                self.plain.extend(frame.iter().zip(MIXED.iter().cycle()).map(|(own, by)| own ^ by));
                &self.plain
            } else {
                frame
            };
            let sound = self.sound.get_mut(from..).unwrap_or_default();
            is_damaged |= !self.own.frame(plain, self.size, self.channels, sound)?;
        }
        Ok(Frame { samples: &self.sound, is_damaged })
    }
}

impl Kind {
    /// The sound of a frame of so many bytes and channels, and whether all was well with it.
    fn frame(
        &mut self,
        frame: &[u8],
        size: usize,
        count: usize,
        sound: &mut [f32],
    ) -> Result<bool, OutOfMemory> {
        let share = size.checked_div(count).unwrap_or(0);
        // (What is cut off is as damaged as what says nothing.)
        let part = |at: usize, long: usize| {
            let from = at.saturating_mul(long);
            frame.get(from..from.saturating_add(long)).unwrap_or_default()
        };
        let mut is_good = true;
        match self {
            Self::One { tables, channels } => {
                let mut own = [0f32; one::SAMPLES];
                for (channel, at) in channels.iter_mut().zip(0..count) {
                    is_good &= channel.frame(tables, part(at, share), &mut own);
                    put(sound, count, at, &own);
                }
            }
            Self::Apart { tables, channels } => {
                let mut own = [0f32; three::SAMPLES];
                for (channel, at) in channels.iter_mut().zip(0..count) {
                    is_good &= channel.frame(tables, part(at, share), &mut own);
                    put(sound, count, at, &own);
                }
            }
            Self::Together { tables, pairs, turned } => {
                let mut own = [[0f32; three::SAMPLES]; 2];
                for (pair, at) in pairs.iter_mut().zip(0..count) {
                    is_good &=
                        pair.frame(tables, part(at, share.saturating_mul(2)), &mut own, turned)?;
                    for (own, side) in own.iter().zip(0..2) {
                        put(sound, count, at.saturating_mul(2).saturating_add(side), own);
                    }
                }
            }
            Self::Plus { tables, units } => {
                is_good = tables
                    .first()
                    .is_some_and(|tables| plus::frame(tables, units, frame, count, sound));
            }
        }
        Ok(is_good)
    }
}
