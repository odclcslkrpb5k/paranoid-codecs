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
//! A decoder of Dolby Digital sound, AC-3 and Enhanced AC-3, as of DVDs, broadcasts and films from the net, held to the Paranoid
//! standard (docs/plan.md): no `unsafe`, no panics, and no more work than the bytes pay for.
//!
//! A [`Decoder`] is given the bytes of a stream in any pieces and gives its frames one after the other.
//!
//! ```
//! let mut decoder = paranoid_ac3::Decoder::new();
//! # let stream: [&[u8]; 1] = [&[0; 100]];
//! for piece in stream {
//!     decoder.push(piece)?;
//!     while let Some(frame) = decoder.frame() {
//!         println!("{} samples for {:?}", frame.samples.len(), frame.places);
//!     }
//! }
//! # Ok::<(), paranoid_ac3::OutOfMemory>(())
//! ```

mod allocation;
mod bits;
mod header;
mod numbers;
mod plan;
mod sound;
mod transform;
mod vectors;

use bits::Bits;
use header::{BLOCKS, CHANNELS, HEADER, Header, Info, PLACES, Role};
use sound::{LOW, Reading, SETS};
use std::fmt;
use transform::{BLOCK, Table};

pub use header::Place;

/// A programme's frame has up to eight more after it with more channels (E.1.3.1.2).
const PARTS: usize = 9;
/// Samples of a frame at the most, of all places.
const SOUND: usize = BLOCK * BLOCKS * PLACES;
/// What sums are made with, x^16 + x^15 + x^2 + 1 (6.10.1), the highest left out.
const POLYNOMIAL: u16 = 0x8005;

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
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Those of all channels for a time, and then those for the next: from -1 to 1, or a little beyond.
    pub samples: &'a [f32],
    /// The left and the right channel are programmes of their own, only one of which is to be heard.
    pub is_two: bool,
    /// How many dB below the loudest that can be speech is, from 1 to 31: a player that makes all sound less loud by 31 less this
    /// plays all programmes equally loud.
    pub speech: u8,
    /// How loud the centre is to be in left and in right each, and each channel of the surround in its own side's, for two speakers.
    pub center: f32,
    pub surround: f32,
    /// Bytes of it are not what they were: what was made of them is silent.
    pub is_damaged: bool,
}

/// A frame of the stream, all bytes of which are there.
#[derive(Clone, Copy, Debug)]
struct Part {
    header: Header,
    from: usize,
    /// Which places its channels have, if they are not those of its mode.
    map: Option<u16>,
    /// Its bytes are what they were, as far as is known.
    is_whole: bool,
}

/// All frames that are one for who listens.
type Parts = [Option<Part>; PARTS];

/// Decodes a stream of sound. It takes some 220 KB, and the bytes that it was given and has not read yet.
#[expect(clippy::struct_excessive_bools, reason = "what is known of the stream, each on its own")]
#[derive(Clone, Debug)]
pub struct Decoder {
    /// Bytes that were given, how many of them are done with, and how many were given before them.
    bytes: Vec<u8>,
    from: usize,
    before: u64,
    /// No more bytes come.
    is_last: bool,
    /// A frame ended where the next is to begin.
    is_known: bool,
    /// A frame's sum was right once: so one that is wrong means damage, and not that they are wrong in all of the stream.
    has_sums: bool,
    /// Loud sound is left as loud as it is, and quiet sound as quiet.
    is_full: bool,
    table: Table,
    /// What is left of the last block of each place.
    rests: Vec<[f32; BLOCK]>,
    /// Numbers of all six blocks of a frame at once, for those that are stored that way.
    hybrid: Vec<[f32; BLOCK]>,
    places: [Place; PLACES],
    sound: Vec<f32>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

/// Makes a list as long as it is to be, once.
fn grow<T: Clone>(to: &mut Vec<T>, count: usize, own: T) -> Result<(), OutOfMemory> {
    let more = count.saturating_sub(to.len());
    to.try_reserve_exact(more).map_err(|_unavailable| OutOfMemory)?;
    to.resize(count, own);
    Ok(())
}

impl Decoder {
    /// How many frames before the one that is wanted have to be decoded for that to be as it is in the whole stream.
    pub const LEAD: usize = 1;

    #[must_use]
    pub fn new() -> Self {
        Self {
            bytes: Vec::new(),
            from: 0,
            before: 0,
            is_last: false,
            is_known: false,
            has_sums: false,
            is_full: false,
            table: Table::new(),
            rests: Vec::new(),
            hybrid: Vec::new(),
            places: [Place::Left; PLACES],
            sound: Vec::new(),
        }
    }

    /// Whether loud sound stays as loud and quiet sound as quiet as they were made (`true`), or each block is as loud as the stream asks
    /// for (`false`, as at first), so that all of it can be heard at home and none of it is too loud.
    pub fn set_full_range(&mut self, is_full: bool) {
        self.is_full = is_full;
    }

    /// Takes the next bytes of the stream, cut anywhere. (Those of frames that were not asked for yet are kept.)
    ///
    /// # Errors
    /// If there is no memory for them.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        grow(&mut self.rests, PLACES, [0.0; BLOCK])?;
        grow(&mut self.hybrid, SETS.saturating_mul(BLOCKS), [0.0; BLOCK])?;
        grow(&mut self.sound, SOUND, 0.0)?;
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
        (self.from, self.before, self.is_last, self.is_known) = (0, 0, false, false);
        for own in &mut self.rests {
            own.fill(0.0);
        }
    }

    /// The next frame, or `None` if it needs more bytes. (Whether a frame has more channels after it is told by what follows: it waits
    /// for that, or for [`Self::finish`].)
    pub fn frame(&mut self) -> Option<Frame<'_>> {
        loop {
            let header = self.next()?;
            let first = Part { header, from: self.from, map: None, is_whole: true };
            let mut parts = [None; PARTS];
            let end = if header.role == Role::Main {
                self.gather(first, &mut parts)?
            } else {
                self.from.saturating_add(header.size)
            };
            self.from = end;
            self.is_known = true;
            if header.role == Role::Main {
                return Some(self.decode(&mut parts, first));
            }
        }
    }

    /// Goes to where a frame begins of which all bytes are there.
    fn next(&mut self) -> Option<Header> {
        loop {
            let rest = self.bytes.get(self.from..).unwrap_or_default();
            if rest.len() < HEADER {
                return None;
            }
            let Some(header) = Header::read(rest) else {
                // (The next that can begin one.)
                let skip = rest.iter().skip(1).take_while(|own| **own != 0x0B);
                let skip = skip.map(|_| 1usize).sum::<usize>().saturating_add(1);
                self.from = self.from.saturating_add(skip);
                self.is_known = false;
                continue;
            };
            let after = rest.get(header.size..);
            // Where none came before, what follows has to be one as well, as sound can look like a header.
            let is_one = match (after, self.is_known) {
                (Some(_), true) => true,
                (Some(after), false) if after.len() >= HEADER => Header::read(after).is_some(),
                (Some(_), false) if self.is_last => true,
                _ if self.is_last => false,
                _ => return None,
            };
            if is_one {
                return Some(header);
            }
            self.from = self.from.saturating_add(1);
            self.is_known = false;
        }
    }

    /// Finds the frames that belong to one, and returns where they end. `None` if it is not known yet.
    fn gather(&self, first: Part, to: &mut Parts) -> Option<usize> {
        let mut end = first.from.saturating_add(first.header.size);
        let mut to = to.iter_mut();
        if let Some(to) = to.next() {
            *to = Some(first);
        }
        loop {
            let rest = self.bytes.get(end..).unwrap_or_default();
            if rest.len() < HEADER && !self.is_last {
                return None;
            }
            let Some(header) = Header::read(rest).filter(|own| own.role == Role::More) else {
                return Some(end);
            };
            if rest.len() < header.size {
                return self.is_last.then_some(end);
            }
            let is_one = (header.rate, header.blocks) == (first.header.rate, first.header.blocks);
            if let Some(to) = is_one.then(|| to.next()).flatten() {
                *to = Some(Part { header, from: end, ..first });
            }
            end = end.saturating_add(header.size);
        }
    }

    fn bytes_of(&self, part: &Part) -> &[u8] {
        let end = part.from.saturating_add(part.header.size);
        self.bytes.get(part.from..end).unwrap_or_default()
    }

    /// Makes the sound of a frame and those that belong to it.
    fn decode(&mut self, parts: &mut Parts, first: Part) -> Frame<'_> {
        for part in parts.iter_mut().flatten() {
            part.is_whole = sum(self.bytes_of(part).get(2..).unwrap_or_default()) == 0;
            self.has_sums |= part.is_whole;
        }
        let mut has = [false; PLACES];
        for part in parts.iter_mut().flatten() {
            part.is_whole |= !self.has_sums;
            // (Of what is damaged not even the places are known.)
            let info = Info::read(&part.header, &mut Bits::new(self.bytes_of(part)));
            part.map = info.map.filter(|_| part.is_whole);
            for (has, place) in has.iter_mut().zip(ALL) {
                *has |= part.header.places(part.map).any(|own| own == place);
            }
        }
        let mut count = 0usize;
        for (place, _) in ALL.iter().zip(has).filter(|own| own.1) {
            if let Some(to) = self.places.get_mut(count) {
                *to = *place;
                count = count.saturating_add(1);
            }
        }
        // (What another frame had, and this one does not, is over.)
        for (rest, _) in self.rests.iter_mut().zip(has).filter(|own| !own.1) {
            rest.fill(0.0);
        }
        let samples = BLOCK.saturating_mul(first.header.blocks).saturating_mul(count);
        self.sound.iter_mut().take(samples).for_each(|own| *own = 0.0);
        // What more channels come with takes the place of what the first frame has for them; and how loud all is is told by the last.
        let mut gains = None;
        let mut is_right = true;
        for part in parts.iter().rev().flatten() {
            is_right &= self.part(part, &mut has, &mut gains, count);
        }
        let info = Info::read(&first.header, &mut Bits::new(self.bytes_of(&first)));
        Frame {
            at: self.before.saturating_add(u64::try_from(first.from).unwrap_or(u64::MAX)),
            rate: first.header.rate,
            places: self.places.get(..count).unwrap_or_default(),
            samples: self.sound.get(..samples).unwrap_or_default(),
            is_two: first.header.mode == 0,
            speech: info.speech,
            center: info.center,
            surround: info.surround,
            is_damaged: !is_right,
        }
    }

    /// Makes the sound of one frame, of those places that nobody made yet. Returns whether it is what it was.
    fn part(
        &mut self,
        part: &Part,
        left: &mut [bool; PLACES],
        gains: &mut Option<[[f32; 2]; BLOCKS]>,
        count: usize,
    ) -> bool {
        let header = part.header;
        // Where each channel is in the sound, and its place.
        let mut slots = [None; CHANNELS];
        for (to, place) in slots.iter_mut().zip(header.places(part.map)) {
            let mut all = self.places.iter().take(count);
            let slot = all.position(|own| *own == place);
            let place = index(place);
            if let Some(own) = left.get_mut(place).filter(|own| **own) {
                *own = false;
                *to = slot.map(|slot| (slot, place));
            }
        }
        let end = part.from.saturating_add(header.size);
        let bytes = self.bytes.get(part.from..end).unwrap_or_default();
        let mut bits = Bits::new(bytes);
        let _ = Info::read(&header, &mut bits);
        // (Its own last bytes are as good as any number, and the same wherever decoding began.)
        let noise = bytes.last_chunk::<4>().map_or(0, |own| u32::from_be_bytes(*own));
        let reading = Reading::new(&header, bits, &mut self.hybrid, noise);
        let mut reading = reading.filter(|_| part.is_whole);
        let mut told = [[1.0; 2]; BLOCKS];
        let given = *gains;
        for (block, told) in told.iter_mut().enumerate().take(header.blocks) {
            // (Nothing can be read after a block that is not what it was.)
            reading = reading.and_then(|mut own| own.block().map(|()| own));
            if let Some(read) = &reading {
                *told = read.gains;
            }
            let gains = given.and_then(|all| all.get(block).copied()).unwrap_or(*told);
            for (channel, slot) in slots.iter().enumerate() {
                let Some((slot, place)) = *slot else { continue };
                let from = if channel == header.full() { LOW } else { channel };
                let mut waves = [0.0; BLOCK];
                let mut is_short = false;
                if let Some(read) = &reading {
                    waves = read.waves.get(from).copied().unwrap_or(waves);
                    is_short = read.is_short.get(from).copied().unwrap_or(false);
                }
                if !self.is_full {
                    let second = usize::from(header.mode == 0 && channel == 1);
                    let gain = gains.get(second).copied().unwrap_or(1.0);
                    for own in &mut waves {
                        *own *= gain;
                    }
                }
                let Some(rest) = self.rests.get_mut(place) else { continue };
                let sound = self.table.sound(&waves, is_short, rest);
                let skip = block.saturating_mul(BLOCK).saturating_mul(count);
                let to = self.sound.get_mut(skip..).unwrap_or_default();
                for (to, own) in to.chunks_exact_mut(count.max(1)).zip(sound) {
                    if let Some(to) = to.get_mut(slot) {
                        *to = own;
                    }
                }
            }
        }
        gains.get_or_insert(told);
        reading.is_some()
    }
}

/// All places, in their order.
const ALL: [Place; PLACES] = [
    Place::Left,
    Place::Right,
    Place::Center,
    Place::Low,
    Place::BackLeft,
    Place::BackRight,
    Place::LeftOfCenter,
    Place::RightOfCenter,
    Place::BackCenter,
    Place::SideLeft,
    Place::SideRight,
    Place::Top,
    Place::TopFrontLeft,
    Place::TopFrontCenter,
    Place::TopFrontRight,
    Place::TopSideLeft,
    Place::TopSideRight,
    Place::WideLeft,
    Place::WideRight,
    Place::DirectLeft,
    Place::DirectRight,
    Place::SecondLow,
];

/// How many come before a place.
fn index(place: Place) -> usize {
    ALL.iter().take_while(|own| **own != place).map(|_| 1usize).sum()
}

/// The sum of bytes that end with one, which is 0 if they are what they were.
fn sum(bytes: &[u8]) -> u16 {
    bytes.iter().fold(0, |sum, own| {
        (0..8).fold(sum ^ u16::from(*own).wrapping_shl(8), |sum: u16, _| {
            let next = sum.wrapping_shl(1);
            if sum & 0x8000 == 0 { next } else { next ^ POLYNOMIAL }
        })
    })
}
