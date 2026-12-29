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
//! Speex, as Ogg, Matroska and Flash files and calls have it: speech of 8000, 16,000 or 32,000 samples a second, for one ear or two, held to the
//! Paranoid standard (docs/plan.md): no `unsafe` and no panics.
//!
//! A frame is 20 ms. It tells what a voice sounds like (its throat, as a filter), and for each quarter how far back the last sound is taken from,
//! how much of it, and shapes that are added. That is the sound up to 4000 Hz, which all streams have. A wide one has a second part for what is
//! above that, and an ultra-wide one a third.

mod bits;
mod filter;
mod narrow;
mod tables;
mod upper;

use bits::Bits;
use narrow::{Narrow, Stop};
use std::fmt;
use upper::{Lower, Upper};

/// Frames that a decoder must be given before those that are to be heard, where it does not begin at the start: one second. Sound is made from what
/// came before, so that it is never quite the same, and a tone that never pauses is worst: of a sawtooth and a sine that swell, at 15,000 bits a second,
/// half of all places are 61 and 28 dB right after 50 frames if narrow, and 37 and 29 dB if wide; after 10 frames it is 10 dB or less. Voices that
/// pause are right far sooner: half is 79 dB right after 10. (Noise where nobody speaks is another noise after a jump, as loud as it was.)
pub const LEAD: u32 = 50;

/// Frames of a packet at the most: 8 seconds, of what is half a second at the most in the files that there are.
pub const MOST: usize = 400;

/// Why there is no decoder, or no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// It is not a stream that this knows.
    Unknown,
    /// A packet has more than [`MOST`] frames.
    TooLong,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
            Self::TooLong => "too much sound at once",
        })
    }
}

impl std::error::Error for Error {}

/// How much of all sounds a stream has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    /// Up to 4000 Hz: 8000 samples a second.
    Narrow,
    /// Up to 8000 Hz.
    Wide,
    /// Up to 16,000 Hz.
    UltraWide,
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Those of both channels for a time, if there are two, and then those for the next. The loudest that was recorded is 1; it can be a little more.
    pub samples: &'a [f32],
    /// A part of the packet cannot be read, or is not there: its sound is made from what came before.
    pub is_damaged: bool,
}

/// What frames leave for the next.
#[derive(Clone, Debug)]
struct Voice {
    narrow: Narrow,
    wide: Upper<40, 80>,
    ultra: Upper<80, 160>,
    /// How loud each ear hears it now. (It goes over to what it is to be.)
    ears: (f32, f32),
}

/// Reads packets of one stream.
#[derive(Clone, Debug)]
pub struct Decoder {
    voice: Voice,
    band: Band,
    rate: u32,
    is_pair: bool,
    /// Frames of a packet, where that is known.
    frames: Option<usize>,
    own: Vec<f32>,
}

impl Voice {
    fn new(band: Band) -> Self {
        let narrow = Narrow::new(band != Band::Narrow);
        Self { narrow, wide: Upper::NEW, ultra: Upper::NEW, ears: (1.0, 1.0) }
    }

    /// The next frame, or without bits one that is missing. Its samples are the first of these.
    fn frame(
        &mut self,
        bits: Option<&mut Bits<'_>>,
        band: Band,
        to: &mut [[f32; 160]; 4],
    ) -> Result<(), Stop> {
        let (mut sound, mut new) = ([[0.0; 40]; 4], [[0.0; 40]; 4]);
        let mut bits = bits;
        match &mut bits {
            Some(bits) => self.narrow.frame(bits, &mut sound, &mut new)?,
            None => self.narrow.lost(&mut sound),
        }
        if band == Band::Narrow {
            copy(&sound, to);
            return Ok(());
        }
        let is_still = self.narrow.is_still;
        let (tops, louds) = (self.narrow.tops, self.narrow.louds());
        let lower = Lower { sound: &sound, new: &new, tops, louds, is_still };
        let (mut sound, mut new) = ([[0.0; 80]; 4], [[0.0; 80]; 4]);
        match &mut bits {
            Some(bits) => {
                self.wide.frame(bits, &lower, &mut sound, &mut new).ok_or(Stop::Damaged)?;
            }
            None => self.wide.missing(&lower, &mut sound),
        }
        if band == Band::Wide {
            copy(&sound, to);
            return Ok(());
        }
        let (tops, louds) = (self.wide.tops, self.wide.louds);
        let lower = Lower { sound: &sound, new: &new, tops, louds, is_still };
        match &mut bits {
            Some(bits) => {
                self.ultra.frame(bits, &lower, to, &mut [[0.0; 160]; 4]).ok_or(Stop::Damaged)?;
            }
            None => self.ultra.missing(&lower, to),
        }
        Ok(())
    }

    /// Adds a frame's samples to those of a packet, for two ears if there are two channels.
    fn hand(&mut self, own: &[f32], is_pair: bool, to: &mut Vec<f32>) -> Result<(), Error> {
        /// The loudest sample, as the format counts them.
        const LOUDEST: f32 = 32_768.0;
        to.try_reserve(own.len().saturating_mul(2)).map_err(|_e| Error::OutOfMemory)?;
        if !is_pair {
            for own in own {
                to.push(own / LOUDEST);
            }
            return Ok(());
        }
        let (more, share) = self.narrow.sides;
        let right = 1.0 / (share * (1.0 + more)).sqrt();
        let left = more.sqrt() * right;
        let from = to.len();
        for own in own {
            to.extend_from_slice(&[own / LOUDEST; 2]);
        }
        // (From the last sample of a frame to the first: so libspeex does it.)
        for [one, two] in
            to.get_mut(from..).unwrap_or_default().as_chunks_mut::<2>().0.iter_mut().rev()
        {
            self.ears.0 = self.ears.0 * 0.98 + left * 0.02;
            self.ears.1 = self.ears.1 * 0.98 + right * 0.02;
            (*one, *two) = (*one * self.ears.0, *two * self.ears.1);
        }
        Ok(())
    }
}

/// To the first places of these.
fn copy<const N: usize>(own: &[[f32; N]; 4], to: &mut [[f32; 160]; 4]) {
    for (to, own) in to.as_flattened_mut().iter_mut().zip(own.as_flattened()) {
        *to = *own;
    }
}

impl Decoder {
    /// Of a stream as an Ogg describes it: with its first packet, of 80 bytes. (`paranoid-film` gives it as a track's setup.)
    ///
    /// # Errors
    /// [`Error::Unknown`].
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let head = head.first_chunk::<80>().filter(|own| own.starts_with(b"Speex   "));
        let head = head.ok_or(Error::Unknown)?;
        let four = |at: usize| {
            let own = head.get(at..).and_then(|own| own.first_chunk::<4>());
            own.map_or(0, |own| u32::from_le_bytes(*own))
        };
        let band = match four(40) {
            0 => Band::Narrow,
            1 => Band::Wide,
            2 => Band::UltraWide,
            _ => return Err(Error::Unknown),
        };
        let is_pair = match four(48) {
            1 => false,
            2 => true,
            _ => return Err(Error::Unknown),
        };
        let frames = usize::try_from(four(64).max(1)).ok().filter(|own| *own <= MOST);
        let own = Self::plain(band, is_pair);
        let rate = Some(four(36)).filter(|own| *own > 0).unwrap_or(own.rate);
        Ok(Self { frames: Some(frames.ok_or(Error::TooLong)?), rate, ..own })
    }

    /// Of a stream of which no more is known: a Flash file has wide ones, for one ear.
    #[must_use]
    pub fn plain(band: Band, is_pair: bool) -> Self {
        let rate = match band {
            Band::Narrow => 8000,
            Band::Wide => 16_000,
            Band::UltraWide => 32_000,
        };
        Self { voice: Voice::new(band), band, rate, is_pair, frames: None, own: Vec::new() }
    }

    /// Samples of a second, of each channel.
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    #[must_use]
    pub fn channels(&self) -> usize {
        if self.is_pair { 2 } else { 1 }
    }

    /// Samples of a frame, of each channel.
    #[must_use]
    pub fn samples(&self) -> usize {
        match self.band {
            Band::Narrow => 160,
            Band::Wide => 320,
            Band::UltraWide => 640,
        }
    }

    /// Forgets all sound that came before, for what comes after a jump.
    pub fn reset(&mut self) {
        self.voice = Voice::new(self.band);
    }

    /// The sound of a packet: [`Self::samples`] of each frame. An empty one is a packet that is missing.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`]; [`Error::TooLong`].
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.own.clear();
        let long = self.samples();
        let most = self.frames.unwrap_or(MOST);
        let mut bits = Bits::new(packet);
        let mut is_damaged = packet.is_empty();
        let mut count = 0usize;
        while count < most {
            let mut sound = [[0.0; 160]; 4];
            let before = self.voice.narrow.sides;
            let read = if is_damaged {
                // (As many as there should be. If that is not known, one is.)
                if self.frames.is_none() && count > 0 {
                    break;
                }
                self.voice.frame(None, self.band, &mut sound)
            } else {
                self.voice.frame(Some(&mut bits), self.band, &mut sound)
            };
            match read {
                Ok(()) => {}
                // (A packet can have fewer frames than it should, if it says so. If it is not known how many that is, any end is one.)
                Err(Stop::Ended) => break,
                Err(Stop::Short) if count > 0 && (self.frames.is_none() || bits.is_filled()) => {
                    break;
                }
                Err(Stop::Short | Stop::Damaged) => {
                    is_damaged = true;
                    continue;
                }
            }
            let own = sound.as_flattened().get(..long).unwrap_or_default();
            if own.iter().any(|own| !own.is_finite()) {
                // (A filter that grew without end: that is no stream that a voice was made to.)
                self.voice = Voice { ears: self.voice.ears, ..Voice::new(self.band) };
                self.voice.narrow.sides = before;
                is_damaged = true;
                continue;
            }
            self.voice.hand(own, self.is_pair, &mut self.own)?;
            count = count.saturating_add(1);
            is_damaged |= bits.is_over();
        }
        if self.frames.is_none() && count == MOST && bits.left() >= 5 {
            return Err(Error::TooLong);
        }
        Ok(Frame { samples: &self.own, is_damaged })
    }
}
