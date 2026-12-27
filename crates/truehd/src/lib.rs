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
//! A decoder of Dolby `TrueHD` and of MLP, sound without loss as of Blu-rays and of DVDs with sound alone, held to the Paranoid standard
//! (docs/plan.md): no `unsafe`, no panics, and no more work than the bytes pay for.

mod bits;
mod head;
mod noise;
mod part;
mod stream;
mod sums;

use head::{CHANNELS, Head, PARTS, SAMPLES};
use noise::Noise;
use part::{Part, Room, State, low};
use std::fmt;
use stream::{Stream, Unit};

/// The bit that a weight of 1 has.
const POINT: u32 = 14;
/// Bits of the room that a sample has below it, in numbers of 32 bits.
const BELOW: u32 = 8;

/// So many frames before the one that is wanted a decoder has to be given at the most: a stream can be begun at least at each 128th.
pub const LEAD: usize = 128;

/// Why there is no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutOfMemory;

impl fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no memory for the sound")
    }
}

impl std::error::Error for OutOfMemory {}

/// Where a channel's speaker is. They are in the order in which players and files have them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Left,
    Right,
    Center,
    /// Low sounds only: the ".1" of 5.1.
    Low,
    BackLeft,
    BackRight,
    /// Between the left and the middle one.
    NearLeft,
    NearRight,
    BackCenter,
    SideLeft,
    SideRight,
    /// Above the listener.
    Top,
    TopLeft,
    TopCenter,
    TopRight,
    /// Between the ones in front and those at the sides.
    WideLeft,
    WideRight,
    /// At the sides, for sound that comes from there alone.
    DirectLeft,
    DirectRight,
    /// Another one for low sounds.
    OtherLow,
}

/// The sound of an access unit: 1/1200 of a second or so.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Where it begins: how many bytes were pushed before its first.
    pub at: u64,
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Samples a second, of each channel.
    pub rate: u32,
    /// Bits of a sample.
    pub depth: u32,
    /// Those of all channels for a time, and then those for the next: from -2^(depth - 1) on, and less than 2^(depth - 1).
    pub samples: &'a [i32],
    /// Decoding can begin here.
    pub is_start: bool,
    /// Whether all since the last start and before this frame was what was recorded, to the last bit: the stream tells a sum of it. `None` if
    /// it does not tell it here, or if not all was heard.
    pub was_right: Option<bool>,
    /// It is not what it was, or one before it was not, without which it is nothing. It is silent.
    pub is_damaged: bool,
}

/// Decodes a stream of sound.
#[derive(Clone, Debug)]
pub struct Decoder {
    stream: Stream,
    parts: [Part; PARTS],
    /// Which substreams the sound is made of: all but those whose channels others have as well.
    wanted: [bool; PARTS],
    noise: Noise,
    room: Room,
    places: [Place; CHANNELS],
    own: Vec<i32>,
}

impl Decoder {
    /// # Errors
    /// If there is no memory for it.
    pub fn new() -> Result<Self, OutOfMemory> {
        let mut own = Self {
            stream: Stream::new(),
            parts: [const { Part::NEW }; PARTS],
            wanted: [false; PARTS],
            noise: Noise::NEW,
            room: [[0; CHANNELS]; SAMPLES],
            places: [Place::Left; CHANNELS],
            own: Vec::new(),
        };
        own.own.try_reserve_exact(CHANNELS * SAMPLES).map_err(|_unavailable| OutOfMemory)?;
        Ok(own)
    }

    /// Takes the next bytes of the stream, cut anywhere. (Those of frames that were not asked for yet are kept.)
    ///
    /// # Errors
    /// If there is no memory for them.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        self.stream.push(bytes)
    }

    /// No more bytes come: what is there of a frame that is cut off is no frame.
    pub fn finish(&mut self) {
        self.stream.finish();
    }

    /// Forgets all that it was given: what comes next is from another place. ([`Frame::at`] begins at 0 again.)
    pub fn reset(&mut self) {
        self.stream.reset();
        self.parts.iter_mut().for_each(|own| *own = Part::NEW);
    }

    /// The next frame, or `None` if it needs more bytes. Frames before the first that can be a start are passed over.
    pub fn frame(&mut self) -> Option<Frame<'_>> {
        let unit = self.stream.next()?;
        let mut was_right = None;
        let read = self.read(&unit, &mut was_right);
        let count = read.unwrap_or_else(|| self.silence(&unit.head));
        if self
            .parts
            .get(unit.head.used.wrapping_sub(1))
            .is_some_and(|own| own.state == State::Ended)
        {
            // What comes after an end is another stream.
            self.stream.end();
            self.parts.iter_mut().for_each(|own| *own = Part::NEW);
        }
        Some(Frame {
            at: unit.at,
            places: self.places.get(..count).unwrap_or_default(),
            rate: unit.head.rate,
            depth: depth(&unit.head),
            samples: &self.own,
            is_start: unit.is_start,
            was_right,
            is_damaged: read.is_none(),
        })
    }

    /// As much silence as an access unit has sound: says how many channels.
    fn silence(&mut self, head: &Head) -> usize {
        for own in &mut self.parts {
            (own.state, own.sum) = (State::Unknown, None);
        }
        let mut count = 0usize;
        for (to, own) in self.places.iter_mut().zip(head.places.iter().flatten()) {
            *to = *own;
            count = count.wrapping_add(1);
        }
        self.sort(count, &mut [0; CHANNELS]);
        self.own.clear();
        self.own.resize(head.samples.wrapping_mul(count), 0);
        count
    }

    /// Puts places in order, and with them what is told of each.
    fn sort(&mut self, count: usize, with: &mut [usize; CHANNELS]) {
        let (Some(places), Some(with)) = (self.places.get_mut(..count), with.get_mut(..count))
        else {
            return;
        };
        for last in 1..count {
            for at in (1..=last).rev() {
                let two = [at.wrapping_sub(1), at];
                let own = (places.get_disjoint_mut(two), with.get_disjoint_mut(two));
                let (Ok([one, other]), Ok([a, b])) = own else { break };
                if *one <= *other {
                    break;
                }
                std::mem::swap(one, other);
                std::mem::swap(a, b);
            }
        }
    }

    /// Reads an access unit and makes its sound: says how many channels it has.
    fn read(&mut self, unit: &Unit, was_right: &mut Option<bool>) -> Option<usize> {
        let data = self.stream.of(&unit.bytes);
        let head = &unit.head;
        let of = |own: &stream::Place| data.get(own.bytes.clone());
        if unit.is_start {
            let mut spans = [(0, 0); PARTS];
            for (to, own) in spans.iter_mut().zip(&unit.parts).take(head.used) {
                *to = Part::span(of(own)?)?;
            }
            self.wanted = wanted(head, &spans);
        }
        let last = head.used.checked_sub(1)?;
        let all = self.parts.iter_mut().zip(&unit.parts).zip(self.wanted).take(head.used);
        for ((part, own), _) in all.filter(|own| own.1) {
            part.read(of(own)?, own.has_sum, head, &mut self.room)?;
        }
        let samples = self.parts.get(last)?.samples;
        let mut all = self.parts.iter().zip(self.wanted).take(last);
        if samples == 0 || all.any(|(own, is_wanted)| is_wanted && own.samples < samples) {
            return None;
        }
        let part = self.parts.get_mut(last)?;
        if let Some(told) = part.told {
            let own = part.sum.map(|own| own ^ own.wrapping_shr(16));
            *was_right = own.map(|own| (own ^ own.wrapping_shr(8)) & 0xFF == told);
            part.sum = Some(0);
        }
        let rows = self.room.get_mut(..samples)?;
        self.noise.make(part, head, rows);
        together(part, &self.noise, rows);
        self.write(last, head)
    }

    /// Writes what is heard.
    fn write(&mut self, last: usize, head: &Head) -> Option<usize> {
        let count = self.parts.get(last)?.count;
        if head.places.iter().flatten().fold(0usize, |all, _| all.wrapping_add(1)) != count {
            return None;
        }
        let mut from = [0; CHANNELS];
        let order = self.parts.get(last)?.order;
        let mut seen = 0u8;
        for ((channel, own), (to, place)) in
            (0..count).zip(order).zip(from.iter_mut().zip(&mut self.places))
        {
            *to = channel;
            *place = (*head.places.get(own)?)?;
            seen |= 1u8.wrapping_shl(u32::try_from(own).ok()?);
        }
        // (Each has a speaker of its own.)
        if seen.count_ones() != u32::try_from(count).ok()? {
            return None;
        }
        self.sort(count, &mut from);
        let part = self.parts.get_mut(last)?;
        let rows = self.room.get(..part.samples)?;
        let from = from.get(..count)?;
        self.own.clear();
        self.own.resize(part.samples.checked_mul(count)?, 0);
        let mut sum = part.sum.unwrap_or(0);
        let less = 32u32.wrapping_sub(depth(head)).wrapping_sub(BELOW);
        for (to, row) in self.own.chunks_exact_mut(count.max(1)).zip(rows) {
            for (to, channel) in to.iter_mut().zip(from) {
                let more = part.more.get(*channel)?;
                // (24 bits of it are what it is.)
                let own = row.get(*channel)?.wrapping_shl(*more).wrapping_shl(BELOW);
                let bits = own.cast_unsigned().wrapping_shr(BELOW);
                sum ^= bits.wrapping_shl(u32::try_from(*channel).ok()?);
                *to = own.wrapping_shr(BELOW).wrapping_shr(less);
            }
        }
        part.sum = part.sum.map(|_| sum);
        Some(count)
    }
}

/// Bits of a sample as it is given: 16, or 24 for all that have more.
fn depth(head: &Head) -> u32 {
    if head.depth == 16 { 16 } else { 24 }
}

/// Which substreams are needed for all channels, by which channels each has.
fn wanted(head: &Head, spans: &[(usize, usize); PARTS]) -> [bool; PARTS] {
    let mut to = [false; PARTS];
    let last = head.used.wrapping_sub(1);
    let Some(whole) = spans.get(last) else { return to };
    let meets = |one: &(usize, usize), two: &(usize, usize)| one.0 <= two.1 && two.0 <= one.1;
    let count = head.places.iter().flatten().fold(0usize, |all, _| all.wrapping_add(1));
    // The second of three can be for fewer channels alone, and not be a part of the whole.
    let is_part = match count {
        6 => head.six == 3,
        8 => matches!(head.all, 3 | 6 | 7),
        _ => true,
    };
    for (at, (to, own)) in (0..PARTS).zip(to.iter_mut().zip(spans)).take(head.used) {
        let is_alone = at == 1 && last == 2 && !is_part && meets(own, &spans[0]);
        *to = at == last || !meets(own, whole) && !is_alone;
    }
    to
}

/// Puts channels together, a step after the other.
fn together(part: &Part, noise: &Noise, rows: &mut [[i32; CHANNELS]]) {
    let bits = part.bits;
    for (at, step) in (0..part::STEPS).zip(&part.steps).take(part.used) {
        let mask = (-1i32).wrapping_shl(part.zeros(step.to));
        let mut table = noise.table(part.used.wrapping_sub(at));
        for (row, bits) in rows.iter_mut().zip(bits) {
            let mut own = row.iter().zip(&step.by).fold(0i64, |sum, (own, by)| {
                sum.wrapping_add(i64::from(*own).wrapping_mul(i64::from(*by)))
            });
            if step.noise > 0 {
                let more = step.noise.wrapping_add(7);
                own = own.wrapping_add(i64::from(table.next()).wrapping_shl(more));
            }
            let lowest = i32::from(bits.wrapping_shr(u32::try_from(at).unwrap_or(0)) & 1);
            if let Some(to) = row.get_mut(step.to) {
                *to = (low(own.wrapping_shr(POINT)) & mask).wrapping_add(lowest);
            }
        }
    }
}

#[cfg(test)]
mod made;
#[cfg(test)]
mod tests;
