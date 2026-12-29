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

mod codes;
mod eight;
#[cfg(test)]
mod made;
mod seven;
mod sound;

use paranoid_mpa::parts::{Bands, Bits, Book, Codes};
use sound::{Levels, Noise, Side};
use std::fmt;

/// Samples of each channel in a frame: 36 of each band.
pub const FRAME: usize = TIMES * BANDS;
/// Samples of one band in a frame.
const TIMES: usize = 36;
/// How many bands there are.
const BANDS: usize = 32;
/// So much later than it is told does the sound come out: a file's first samples of each channel, as many as this, are to be left away. (`paranoid-film`
/// gives samples the times that this makes.)
pub const DELAY: u32 = 481;
/// Frames that a decoder of version 7 must be given before those that are to be heard, where it does not begin at the start ([`Decoder::land`]): levels
/// are told as differences, and up to so many frames may pass until all were told anew. Its own program goes back as far.
pub const LEAD_SEVEN: u32 = 32;
/// Packets for that of version 8: each tells its levels anew, but the sound of the first half of a frame reaches into it from the one before.
pub const LEAD_EIGHT: u32 = 1;
/// Samples a second, by the number that the file has for it.
const RATES: [u32; 4] = [44_100, 48_000, 37_800, 32_000];

/// Why there is no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// It is not Musepack, or not of a version that is known.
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

/// What a file says of all its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// 7 or 8.
    pub version: u8,
    /// 1 or 2.
    pub channels: usize,
    /// Samples a second.
    pub rate: u32,
    /// How many samples of each channel a packet has, unless it is the last: 1152 in version 7, and up to 16384 times that in version 8.
    pub long: u32,
    /// How many bands have sound.
    bands: usize,
    /// Channels can be told as their sum and difference.
    is_joint: bool,
}

impl Info {
    /// Of what `paranoid-film` gives as a track's setup: of version 7 what the file begins with, 28 bytes; of version 8 what is in its block `SH` after the
    /// sum of it.
    ///
    /// # Errors
    /// If it is of a kind that is not known.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let wrong = Error::Invalid("not Musepack of version 7 or 8");
        let own = match head {
            [b'M', b'P', b'+', version, _, _, _, _, _, _, rate, high, ..] => {
                (version & 15 == 7).then_some(()).ok_or(wrong)?;
                Self {
                    version: 7,
                    channels: 2,
                    rate: RATES.get(usize::from(rate & 3)).copied().ok_or(wrong)?,
                    long: 1152,
                    bands: usize::from(high & 63).saturating_add(1),
                    is_joint: high & 64 != 0,
                }
            }
            [8, rest @ ..] => {
                // (Two numbers of any length: how many samples there are, and how many of them are to be left away.)
                let mut rest = rest.iter();
                rest.by_ref().find(|own| **own < 128).ok_or(wrong)?;
                rest.by_ref().find(|own| **own < 128).ok_or(wrong)?;
                let [first, second] = *rest.as_slice().first_chunk().ok_or(wrong)?;
                Self {
                    version: 8,
                    channels: usize::from(second >> 4).saturating_add(1),
                    rate: *RATES.get(usize::from(first >> 5)).ok_or(wrong)?,
                    // (Four times as many for each more.)
                    long: 1152u32.wrapping_shl(u32::from(second & 7).wrapping_mul(2)),
                    bands: usize::from(first & 31).saturating_add(2),
                    is_joint: second & 8 != 0,
                }
            }
            _ => return Err(wrong),
        };
        let is_known = own.channels <= 2 && (2..=BANDS).contains(&own.bands);
        is_known.then_some(own).ok_or(wrong)
    }
}

/// The sound of a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Up to 1152 of each channel, one of each after the other: numbers of -1 to 1, or somewhat more.
    pub samples: &'a [f32],
    /// It made no sense, and is silent, or fades out.
    pub is_damaged: bool,
}

/// Decodes packets, as `paranoid-film` gives them, a frame of 1152 samples at a time.
#[derive(Clone, Debug)]
pub struct Decoder {
    info: Info,
    books: Vec<Book>,
    filter: Bands,
    sides: [Side; 2],
    levels: Levels,
    /// Of these bands the first is the sum of both channels, and the second the difference.
    is_joint: [bool; BANDS],
    /// Of version 8, how many bands the last frame had.
    known: usize,
    noise: Noise,
    /// How many samples are left of the packet, and up to which of its bits it was read.
    left: u32,
    at: usize,
    /// The rest of this packet cannot be read.
    is_lost: bool,
    samples: [f32; 2 * FRAME],
}

impl Decoder {
    /// Of a file that says this of itself: see [`Info::new`].
    ///
    /// # Errors
    /// If it is of a kind that is not known, or there is no memory.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let info = Info::new(head)?;
        let mut books = Vec::new();
        let mut add = |own: &[Codes]| {
            for own in own {
                books.try_reserve(1).map_err(|_unavailable| Error::OutOfMemory)?;
                books.push(Book::new(own));
            }
            Ok(())
        };
        if info.version == 7 { seven::BOOKS } else { eight::BOOKS }
            .iter()
            .try_for_each(|own| add(own))?;
        Ok(Self {
            info,
            books,
            filter: Bands::new(),
            sides: [Side::new(); 2],
            levels: Levels::new(),
            is_joint: [false; BANDS],
            known: 0,
            noise: Noise::new(),
            left: 0,
            at: 0,
            is_lost: false,
            samples: [0.0; 2 * FRAME],
        })
    }

    /// What the file says of all its sound.
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// Forgets all sound: the next packet is the first of a file.
    pub fn reset(&mut self) {
        self.filter.reset();
        self.sides = [Side::new(); 2];
        self.is_joint = [false; BANDS];
        self.known = 0;
        self.noise = Noise::new();
        (self.left, self.at, self.is_lost) = (0, 0, false);
    }

    /// Forgets all sound: the next packet is one within a file. In version 7 a band is then silent until its level is told anew: see [`LEAD_SEVEN`].
    pub fn land(&mut self) {
        self.reset();
        self.sides = [Side::unknown(); 2];
    }

    /// From here on a packet is decoded that has so many samples of each channel: [`Info::long`], or fewer if it is the last. One that was not decoded to its
    /// end is left.
    pub fn begin(&mut self, long: u32) {
        self.left = long.min(self.info.long);
        (self.at, self.is_lost) = (0, false);
    }

    /// The next frame of the packet, or `None` if there are no more. `packet` are always all of its bytes.
    pub fn next(&mut self, packet: &[u8]) -> Option<Frame<'_>> {
        if self.left == 0 {
            return None;
        }
        let long = usize::try_from(self.left).unwrap_or(FRAME).min(FRAME);
        let few = u32::try_from(long).unwrap_or(0);
        self.left = self.left.saturating_sub(few);
        let mut bits = Bits::new(packet);
        let is_first = self.at == 0;
        bits.at = self.at;
        let read = if self.is_lost {
            None
        } else if self.info.version == 7 {
            self.seven(&mut bits)
        } else {
            self.eight(&mut bits, is_first)
        };
        self.is_lost = read.is_none() || bits.is_over();
        self.at = bits.at;
        let channels = self.info.channels;
        if self.is_lost {
            self.sides.iter_mut().for_each(Side::hush);
        }
        self.sound();
        let samples = self.samples.get(..long.saturating_mul(channels)).unwrap_or_default();
        Some(Frame { samples, is_damaged: self.is_lost })
    }

    /// Makes sound of the bands.
    fn sound(&mut self) {
        let [first, second] = &self.sides;
        let mut one = [[0.0; BANDS]; TIMES];
        let mut other = [[0.0; BANDS]; TIMES];
        first.scale(&self.levels, self.info.bands, &mut one);
        second.scale(&self.levels, self.info.bands, &mut other);
        for (one, other) in one.iter_mut().zip(&mut other) {
            for ((one, other), is_joint) in one.iter_mut().zip(other).zip(self.is_joint) {
                if is_joint {
                    (*one, *other) = (*one + *other, *one - *other);
                }
            }
        }
        if self.info.channels == 1 {
            for (to, own) in self.samples.as_chunks_mut::<BANDS>().0.iter_mut().zip(&one) {
                *to = self.filter.sound(0, own);
            }
            return;
        }
        let to = self.samples.as_chunks_mut::<{ 2 * BANDS }>().0;
        for ((to, one), other) in to.iter_mut().zip(&one).zip(&other) {
            let one = self.filter.sound(0, one);
            let other = self.filter.sound(1, other);
            for ((to, one), other) in to.as_chunks_mut::<2>().0.iter_mut().zip(one).zip(other) {
                *to = [one, other];
            }
        }
    }
}
