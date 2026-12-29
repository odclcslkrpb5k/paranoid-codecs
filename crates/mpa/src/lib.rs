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
//! A decoder of MPEG sound, layers I to III (MP3 is the third), as of music files, films, broadcasts and DVDs, held to the Paranoid standard (docs/plan.md): no
//! `unsafe`, no panics, and no more work than the bytes pay for.
//!
//! A [`Decoder`] is given the bytes of a stream in any pieces and gives its frames one after the other.
//!
//! ```
//! let mut decoder = paranoid_mpa::Decoder::new();
//! # let stream: [&[u8]; 1] = [&[0; 100]];
//! for piece in stream {
//!     decoder.push(piece)?;
//!     while let Some(frame) = decoder.frame() {
//!         println!("{} samples of {} channels", frame.samples.len(), frame.channels);
//!     }
//! }
//! # Ok::<(), paranoid_mpa::OutOfMemory>(())
//! ```

mod bits;
mod book;
mod codes;
mod filter;
mod header;
mod layers;
#[cfg(test)]
mod made;
#[cfg(test)]
mod tests;
mod third;
mod waves;
mod window;

/// What Musepack has of this format as well: for `paranoid-musepack`, and nobody else.
pub mod parts {
    pub use crate::bits::Bits;
    pub use crate::book::Book;
    pub use crate::codes::Codes;
    pub use crate::filter::{BANDS, Bands};
}

use filter::{BANDS, Filter, Table};
use header::{HEADER, Header, Kind, Layer};
use layers::{Samples, TIMES};
use std::fmt;
use third::Third;

/// Samples of a frame, of both channels, at the most.
const SOUND: usize = TIMES * BANDS * 2;

/// There is no memory for the bytes that were given: they are not taken.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

impl fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no memory for the bytes of the sound")
    }
}

impl std::error::Error for OutOfMemory {}

/// Some hundredths of a second of sound.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Where the frame begins: how many bytes were pushed before its first.
    pub at: u64,
    /// Samples a second, of each channel.
    pub rate: u32,
    /// 1, or 2: left and right.
    pub channels: usize,
    /// Those of all channels for a time, and then those for the next: from -1 to 1, or a little beyond.
    pub samples: &'a [f32],
    /// Its bytes are not what they were: it is silent.
    pub is_damaged: bool,
}

/// Decodes a stream of sound. It takes some 100 KB, and the bytes that it was given and has not read yet.
#[derive(Clone, Debug)]
pub struct Decoder {
    /// Bytes that were given, how many of them are done with, and how many were given before them.
    bytes: Vec<u8>,
    from: usize,
    before: u64,
    /// No more bytes come.
    is_last: bool,
    /// What the last frame was, if the next one is to follow it.
    kind: Option<Kind>,
    /// A frame's sum was right once: so one that is wrong means damage, and not that they are wrong in all of the stream.
    has_sums: bool,
    table: Table,
    filters: [Filter; 2],
    third: Third,
    bands: Samples,
    sound: [f32; SOUND],
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    /// How many frames before the one that is wanted have to be decoded for that to be as it is in the whole stream.
    /// That is of layers I and II; for MP3 it is [`Self::LEAD_THREE`].
    pub const LEAD: usize = 2;

    /// The same for layer III, MP3, whose frames keep some of their bytes in those before: up to 511, for which it takes 9 frames of 32 kbit/s,
    /// the slowest that MPEG-1 has, with 60 bytes each besides what every frame has; and [`Self::LEAD`] on top. Frames are usually
    /// longer, and then all is right sooner; of slower ones (MPEG-2 has 8 kbit/s) it can take more.
    /// A frame that lacks its first bytes is told as damaged: the second after the last such one is right, and the third with the rates of MPEG-2.
    pub const LEAD_THREE: usize = 12;

    #[must_use]
    pub fn new() -> Self {
        Self {
            bytes: Vec::new(),
            from: 0,
            before: 0,
            is_last: false,
            kind: None,
            has_sums: false,
            table: Table::new(),
            filters: std::array::from_fn(|_| Filter::new()),
            third: Third::new(),
            bands: [[[0.0; BANDS]; TIMES]; 2],
            sound: [0.0; SOUND],
        }
    }

    /// Takes the next bytes of the stream, cut anywhere. (Those of frames that were not asked for yet are kept.)
    ///
    /// # Errors
    /// If there is no memory for them.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        let all = self.bytes.len();
        let left = all.saturating_sub(self.from);
        self.bytes.copy_within(self.from.min(all).., 0);
        self.bytes.truncate(left);
        self.before = self.before.saturating_add(u64::try_from(self.from).unwrap_or(u64::MAX));
        self.from = 0;
        self.bytes.try_reserve(bytes.len()).map_err(|_unavailable| OutOfMemory)?;
        self.bytes.extend_from_slice(bytes);
        self.is_last = false;
        Ok(())
    }

    /// No more bytes come: the last frame need not wait for one after it.
    pub fn finish(&mut self) {
        self.is_last = true;
    }

    /// Forgets all that it was given: what comes next is from another place. ([`Frame::at`] begins at 0 again.)
    pub fn reset(&mut self) {
        self.bytes.clear();
        (self.from, self.before, self.is_last, self.kind) = (0, 0, false, None);
        self.filters = std::array::from_fn(|_| Filter::new());
        self.third.reset();
    }

    /// The next frame, or `None` if it needs more bytes.
    pub fn frame(&mut self) -> Option<Frame<'_>> {
        let header = self.next()?;
        let from = self.from;
        self.from = from.saturating_add(header.size);
        self.kind = Some(header.kind);
        let at = self.before.saturating_add(u64::try_from(from).unwrap_or(u64::MAX));
        let is_damaged = !self.decode(&header, from);
        let Kind { channels, rate, .. } = header.kind;
        let times = match (header.kind.layer, header.kind.is_one) {
            (Layer::First, _) => 12,
            (Layer::Third, false) => TIMES / 2,
            _ => TIMES,
        };
        let count = times.saturating_mul(BANDS).saturating_mul(channels);
        let samples = self.sound.get(..count).unwrap_or_default();
        Some(Frame { at, rate, channels, samples, is_damaged })
    }

    /// Goes to where a frame begins of which all bytes are there.
    fn next(&mut self) -> Option<Header> {
        loop {
            let rest = self.bytes.get(self.from..).unwrap_or_default();
            if rest.len() < HEADER {
                return None;
            }
            let Some(header) = Header::read(rest).filter(|own| own.size > HEADER) else {
                // (The next that can begin one: nothing else is of use here.)
                let skip = rest.iter().skip(1).take_while(|own| **own != 0xFF).count();
                self.from = self.from.saturating_add(skip).saturating_add(1);
                self.kind = None;
                continue;
            };
            let after = rest.get(header.size..);
            let is_known = self.kind == Some(header.kind);
            // Where none came before, what follows has to be one as well, as sound can look like a header.
            let next = after.and_then(|own| own.first_chunk::<HEADER>());
            let is_one = match (is_known, next, after) {
                (true, _, Some(_)) => true,
                (false, Some(next), _) => {
                    Header::read(next).is_some_and(|own| own.kind == header.kind)
                }
                (false, None, Some(_)) if self.is_last => true,
                _ if self.is_last => false,
                _ => return None,
            };
            if is_one {
                return Some(header);
            }
            self.from = self.from.saturating_add(1);
            self.kind = None;
        }
    }

    /// Makes a frame's sound. Returns whether it is what it was.
    fn decode(&mut self, header: &Header, from: usize) -> bool {
        let rest = self.bytes.get(from..).unwrap_or_default();
        let frame = rest.get(..header.size).unwrap_or(rest);
        let read = if header.kind.layer == Layer::Third {
            self.third.read(header, frame, &mut self.bands)
        } else {
            layers::read(header, frame, &mut self.bands)
        };
        self.has_sums |= read.sum == Some(true);
        let is_right = read.is_right && (read.sum != Some(false) || !self.has_sums);
        if !is_right {
            for own in self.bands.iter_mut().flatten() {
                own.fill(0.0);
            }
            // (What was read of a damaged one is not to sound in the next.)
            self.third.hush();
        }
        let channels = header.kind.channels;
        let both = self.filters.iter_mut().zip(&self.bands).take(channels);
        for (channel, (filter, bands)) in both.enumerate() {
            let all = self.sound.chunks_exact_mut(BANDS.saturating_mul(channels).max(1));
            for (to, bands) in all.zip(bands).take(read.times) {
                let sound = filter.sound(&self.table, bands);
                for (to, own) in to.iter_mut().skip(channel).step_by(channels.max(1)).zip(sound) {
                    *to = own;
                }
            }
        }
        is_right
    }
}
