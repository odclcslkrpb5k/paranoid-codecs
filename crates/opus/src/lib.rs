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
//! A decoder of Opus sound, as of web films, calls and music files, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics,
//! and no more work than the packets pay for.

mod bands;
mod gaps;
mod head;
mod levels;
mod lost;
mod lots;
#[cfg(test)]
mod made;
mod music;
mod numbers;
mod packet;
mod pulses;
mod range;
mod rise;
mod shape;
mod shares;
mod speech;
mod stream;
#[cfg(test)]
mod tests;
mod voice;
mod waves;
mod whole;

use head::Head;
use music::Tools;
use packet::{LONGEST, Packet};
use std::fmt;
use stream::Stream;

pub use head::Place;
pub use packet::RATE;

/// Samples that a decoder must be given before those that are to be heard, where it does not begin at the start: 80 ms (RFC 7845, 4.6).
pub const LEAD: u32 = 3840;

/// Samples of a missing packet, if there was none before: 20 ms, as almost all have.
const USUAL: usize = 960;

/// Why there is no decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// The sound is of a kind that this decoder does not know, or what says so is not what it was.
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

/// There is no memory for what was asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutOfMemory;

impl From<OutOfMemory> for Error {
    fn from(_: OutOfMemory) -> Self {
        Self::OutOfMemory
    }
}

/// Makes a list as long as it is to be, once.
pub(crate) fn grow<T: Clone>(to: &mut Vec<T>, count: usize, own: T) -> Result<(), OutOfMemory> {
    let more = count.saturating_sub(to.len());
    to.try_reserve_exact(more).map_err(|_unavailable| OutOfMemory)?;
    to.resize(count, own);
    Ok(())
}

/// The sound of a packet: 2.5 to 120 ms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Those of all channels for a time, and then those for the next, [`RATE`] a second: from -1 to 1, or a little beyond.
    pub samples: &'a [f32],
    /// The packet was empty or is not what it was: the sound before goes on instead, ever quieter.
    pub is_damaged: bool,
}

/// Decodes packets, as a file or a call has them.
#[derive(Clone, Debug)]
pub struct Decoder {
    head: Head,
    places: Vec<Place>,
    tools: Tools,
    streams: Vec<Stream>,
    /// The sound of one stream, of both channels one after the other.
    own: Vec<f32>,
    sound: Vec<f32>,
    /// Samples of the last packet.
    last: usize,
    range: u32,
}

impl Decoder {
    /// Of a stream as its file describes it: with an `OpusHead`, as Ogg and Matroska have it, or with what is in the `dOps` of an MP4.
    ///
    /// # Errors
    /// If there is no memory for it, or the sound is of a kind that this does not know.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        Self::of(Head::read(head).ok_or(Error::Unknown)?)
    }

    /// Of a stream of which nothing is known but whether it is to have two channels. (All streams can be heard with one or with two.)
    ///
    /// # Errors
    /// If there is no memory for it.
    pub fn plain(is_pair: bool) -> Result<Self, Error> {
        Self::of(Head::plain(is_pair))
    }

    fn of(head: Head) -> Result<Self, Error> {
        let mut streams = Vec::new();
        streams.try_reserve_exact(head.streams).map_err(|_unavailable| Error::OutOfMemory)?;
        for _ in 0..head.streams {
            streams.push(Stream::new()?);
        }
        let channels = head.channels();
        let mut places = Vec::new();
        places.try_reserve_exact(channels.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        places.extend(channels.iter().map(|own| own.place));
        let (mut own, mut sound) = (Vec::new(), Vec::new());
        grow(&mut own, 2 * LONGEST, 0.0)?;
        grow(&mut sound, channels.len().saturating_mul(LONGEST), 0.0)?;
        Ok(Self { head, places, tools: Tools::new()?, streams, own, sound, last: USUAL, range: 0 })
    }

    /// Where the speakers of its channels are.
    #[must_use]
    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// Samples of each channel at the start of the stream that are not to be heard. This only tells: `frame` gives them all.
    #[must_use]
    pub fn skipped(&self) -> u32 {
        u32::from(self.head.skipped)
    }

    /// Forgets all sound: for a packet that does not follow the last one.
    pub fn reset(&mut self) {
        for own in &mut self.streams {
            own.reset();
        }
        self.last = USUAL;
    }

    /// Makes the sound of a packet. An empty one is a packet that is missing.
    pub fn frame(&mut self, packet: &[u8]) -> Frame<'_> {
        let samples = self.length(packet);
        let is_damaged = samples.is_none();
        let samples = samples.unwrap_or(self.last);
        self.last = samples;
        let count = self.places.len();
        let sound = self.sound.get_mut(..samples.saturating_mul(count)).unwrap_or_default();
        sound.fill(0.0);
        let mut rest = if is_damaged { &[] } else { packet };
        let last = self.head.streams.saturating_sub(1);
        self.range = 0;
        for (at, stream) in (0..=last).zip(&mut self.streams) {
            let own = Packet::read(rest, at < last);
            let is_heard = |own: &head::Channel| own.from.is_some_and(|own| own.0 == at);
            // (A stream that no channel has needs no work.)
            if self.head.channels().iter().any(is_heard) {
                let (one, two) = self.own.split_at_mut_checked(LONGEST).unwrap_or_default();
                let mut to = [one, two];
                let to = to.get_mut(..if at < self.head.pairs { 2 } else { 1 }).unwrap_or_default();
                if let Some(own) = &own {
                    let mut from = 0usize;
                    for bytes in own.frames() {
                        let mut to = later(to, from);
                        let to = to.get_mut(..if at < self.head.pairs { 2 } else { 1 });
                        let bytes = rest.get(bytes.clone()).unwrap_or_default();
                        self.range =
                            stream.frame(&self.tools, &own.kind, bytes, to.unwrap_or_default());
                        from = from.saturating_add(own.kind.samples);
                    }
                } else {
                    stream.lose(&self.tools, samples, to);
                }
            }
            for (slot, channel) in (0..count).zip(self.head.channels()) {
                let Some((_, part)) = channel.from.filter(|own| own.0 == at) else { continue };
                let own = self.own.get(part.saturating_mul(LONGEST)..).unwrap_or_default();
                for (to, own) in sound.iter_mut().skip(slot).step_by(count.max(1)).zip(own) {
                    *to = own * self.head.loud;
                }
            }
            rest = own.and_then(|own| rest.get(own.length..)).unwrap_or_default();
        }
        Frame { places: &self.places, samples: sound, is_damaged }
    }

    /// Samples of a packet, if all of it can be read.
    fn length(&self, packet: &[u8]) -> Option<usize> {
        let mut rest = packet;
        let mut all = None;
        for at in 1..=self.head.streams {
            let own = Packet::read(rest, at < self.head.streams)?;
            let samples = own.samples();
            if all.is_some_and(|all| all != samples) {
                return None;
            }
            all = Some(samples);
            rest = rest.get(own.length..)?;
        }
        all
    }
}

/// Both channels' samples from a place on.
fn later<'a>(own: &'a mut [&mut [f32]], from: usize) -> [&'a mut [f32]; 2] {
    let mut later: [&mut [f32]; 2] = [&mut [], &mut []];
    for (later, own) in later.iter_mut().zip(own) {
        *later = own.get_mut(from..).unwrap_or_default();
    }
    later
}
