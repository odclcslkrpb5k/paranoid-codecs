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
//! A decoder of DTS sound, as of discs and films, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and no more work
//! than the bytes pay for.
//!
//! Numbers in parentheses are sections of ETSI TS 102 114 V1.6.1.

mod bits;
mod book;
mod codes;
mod core;
mod exact;
mod express;
mod express_bands;
mod express_bits;
mod express_numbers;
mod express_sound;
mod express_tones;
mod factors;
mod filter;
mod finer;
mod forms;
mod head;
mod higher;
mod lossless;
mod numbers;
mod set;
mod stream;
mod substream;
mod vectors;
mod wide;

use crate::core::Core;
use crate::express::Express;
use filter::fit;
use lossless::{End, Lossless, SETS};
use std::fmt;
use std::ops::Range;
use stream::Stream;

/// Bits of a sample of the core.
const DEPTH: u32 = 24;
/// Channels at the most that are played.
const CHANNELS: usize = SETS * lossless::CHANNELS;
/// What the substream after a core begins at: a number of bytes that can be divided by this.
const ALIGNED: usize = 4;

/// Where that is, at the earliest.
fn aligned(bytes: usize) -> usize {
    /// The bits that are 0 in a number that can be divided by it, which is a power of 2.
    const MORE: usize = ALIGNED - 1;
    bytes.saturating_add(MORE) & !MORE
}

/// Why there is no decoder.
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
    TopBackLeft,
    TopBackCenter,
    TopBackRight,
    /// Somewhere else, or where there is one already: its number in the stream (table 7-9).
    Other(u8),
}

impl Place {
    /// Where the speaker with a number of the stream is (table 7-9).
    fn of(speaker: u32) -> Self {
        match speaker {
            0 => Self::Center,
            1 => Self::Left,
            2 => Self::Right,
            3 | 9 => Self::SideLeft,
            4 | 10 => Self::SideRight,
            5 => Self::Low,
            6 => Self::BackCenter,
            7 => Self::BackLeft,
            8 => Self::BackRight,
            11 => Self::NearLeft,
            12 => Self::NearRight,
            13 => Self::TopLeft,
            14 => Self::TopCenter,
            15 => Self::TopRight,
            19 => Self::Top,
            22 => Self::TopBackCenter,
            23 => Self::TopBackLeft,
            24 => Self::TopBackRight,
            _ => Self::Other(u8::try_from(speaker).unwrap_or(u8::MAX)),
        }
    }
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Where the frame begins: how many bytes were pushed before its first.
    pub at: u64,
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Samples a second, of each channel.
    pub rate: u32,
    /// Bits of a sample.
    pub depth: u32,
    /// Those of all channels for a time, and then those for the next: from -2^(depth - 1) on, and less than 2^(depth - 1).
    pub samples: &'a [i32],
    /// It is what was recorded, to the last bit.
    pub is_lossless: bool,
    /// The packet is not what it was. It is silent; if not even its head can be read, it has no samples.
    pub is_damaged: bool,
}

/// What is played: where the speaker of a channel is, and which channel of which set it is, or of the core.
#[derive(Clone, Copy, Debug)]
struct Slot {
    place: Place,
    set: usize,
    channel: usize,
    speaker: u32,
}

const SLOT: Slot = Slot { place: Place::Left, set: 0, channel: 0, speaker: 0 };

/// Decodes a stream of sound.
#[derive(Clone, Debug)]
pub struct Decoder {
    stream: Stream,
    core: Core,
    lossless: Vec<Lossless>,
    /// Sound of few bytes, once there was some.
    express: Vec<Express>,
    /// The last packet that was heard was one of those.
    is_express: bool,
    /// The packet before had sound without loss; and a core, which the next one's needs.
    was_lossless: bool,
    had_core: bool,
    /// A packet of another form as films have it.
    plain: Vec<u8>,
    slots: [Slot; CHANNELS],
    count: usize,
    places: Vec<Place>,
    own: Vec<i32>,
    /// Samples a second and bits of a sample.
    rate: u32,
    depth: u32,
}

/// A sample between -1 and 1 as one of [`DEPTH`] bits.
#[expect(
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "it ends where it does not fit, as is meant"
)]
fn whole(own: f32) -> i32 {
    /// As much as the highest sample and one more.
    const ONE: f32 = 8_388_608.0;
    fit((own * ONE).round() as i32)
}

/// Makes a list as long as it is to be.
fn grow<T: Clone>(to: &mut Vec<T>, count: usize, own: T) -> Result<(), OutOfMemory> {
    let more = count.saturating_sub(to.len());
    to.try_reserve_exact(more).map_err(|_unavailable| OutOfMemory)?;
    to.resize(count, own);
    Ok(())
}

impl Decoder {
    /// How many packets before the one that is wanted have to be decoded for that to be as it is in the whole film, if none of them is
    /// foretold out of those before. (One after another place is nearly right at once.)
    pub const LEAD: usize = 1;

    /// # Errors
    /// If there is no memory for it.
    pub fn new() -> Result<Self, OutOfMemory> {
        let mut own = Self {
            stream: Stream::new(),
            core: Core::new()?,
            lossless: Vec::new(),
            express: Vec::new(),
            is_express: false,
            was_lossless: false,
            had_core: false,
            plain: Vec::new(),
            slots: [SLOT; CHANNELS],
            count: 0,
            places: Vec::new(),
            own: Vec::new(),
            rate: 0,
            depth: DEPTH,
        };
        own.places.try_reserve_exact(CHANNELS).map_err(|_unavailable| OutOfMemory)?;
        Ok(own)
    }

    /// Takes the next bytes of the stream, cut anywhere. (Those of frames that were not asked for yet are kept.)
    ///
    /// # Errors
    /// If there is no memory for them.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), OutOfMemory> {
        self.stream.push(bytes)
    }

    /// No more bytes come: the last frame need not wait for one after it.
    pub fn finish(&mut self) {
        self.stream.finish();
    }

    /// Forgets all that it was given: what comes next is from another place. ([`Frame::at`] begins at 0 again.)
    pub fn reset(&mut self) {
        self.stream.reset();
        self.forget();
        self.is_express = false;
    }

    fn forget(&mut self) {
        self.core.reset();
        self.lossless.iter_mut().for_each(Lossless::reset);
        self.express.iter_mut().for_each(Express::reset);
        (self.was_lossless, self.had_core) = (false, false);
    }

    /// The next frame, or `None` if it needs more bytes. (Whether a frame has more after its core is told by what follows: it waits for
    /// that, or for [`Self::finish`].)
    ///
    /// # Errors
    /// If there is no memory for its sound. The frame is gone then.
    pub fn frame(&mut self) -> Result<Option<Frame<'_>>, OutOfMemory> {
        let Some(found) = self.stream.next() else { return Ok(None) };
        let mut plain = std::mem::take(&mut self.plain);
        let stream = std::mem::replace(&mut self.stream, Stream::new());
        let data = stream.of(&found);
        let own = match found.form.plain(data, &mut plain) {
            Ok(is_other) => self.whole(if is_other { &plain } else { data }),
            Err(own) => Err(own),
        };
        (self.plain, self.stream) = (plain, stream);
        let is_lossless = own?;
        Ok(Some(Frame {
            at: found.at,
            places: &self.places,
            rate: self.rate,
            depth: self.depth,
            samples: &self.own,
            is_lossless: is_lossless.unwrap_or(false),
            is_damaged: is_lossless.is_none(),
        }))
    }

    /// Makes the sound of a frame, or silence if it is not what it was.
    fn whole(&mut self, frame: &[u8]) -> Result<Option<bool>, OutOfMemory> {
        let is_lossless = self.packet(frame)?;
        if is_lossless.is_none() {
            self.forget();
            self.silence(frame)?;
        }
        Ok(is_lossless)
    }

    /// As much silence as a damaged packet has sound, if that is known.
    fn silence(&mut self, packet: &[u8]) -> Result<(), OutOfMemory> {
        self.own.clear();
        self.places.clear();
        self.count = 0;
        let Some(head) = head::Head::read(&mut bits::Bits::new(packet)) else {
            // (One of few bytes says nothing of itself outside of what is damaged: it is taken to be as the one before.)
            let own = self.express.pop_if(|_| self.is_express);
            (self.rate, self.depth) = (own.as_ref().map_or(0, Express::rate), DEPTH);
            let Some(own) = own else { return Ok(()) };
            own.speakers().for_each(|own| self.slot(0, 0, own));
            let samples = own.samples();
            self.express.push(own);
            return self.arrange(samples);
        };
        (self.rate, self.depth) = (head.rate, DEPTH);
        let low = (head.low > 0).then_some(core::LOW);
        for own in core::speakers(head.mode).iter().copied().chain(low) {
            self.slot(0, 0, own);
        }
        self.arrange(head.times.saturating_mul(filter::BANDS))
    }

    /// Has a channel played.
    fn slot(&mut self, set: usize, channel: usize, speaker: u32) {
        let mut place = Place::of(speaker);
        if self.slots.iter().take(self.count).any(|own| own.place == place) {
            place = Place::Other(u8::try_from(speaker).unwrap_or(u8::MAX));
        }
        if let Some(to) = self.slots.get_mut(self.count) {
            *to = Slot { place, set, channel, speaker };
            self.count = self.count.saturating_add(1);
        }
    }

    /// Puts the channels in order, and makes room for so many samples of each.
    fn arrange(&mut self, samples: usize) -> Result<(), OutOfMemory> {
        let slots = self.slots.get_mut(..self.count).unwrap_or_default();
        // (Each goes to its place among those before it: there are few.)
        for last in 1..self.count {
            for at in (1..=last).rev() {
                let two = slots.get_disjoint_mut([at.wrapping_sub(1), at]);
                let Some([one, other]) = two.ok().filter(|own| own[0].place > own[1].place) else {
                    break;
                };
                std::mem::swap(one, other);
            }
        }
        self.places.clear();
        self.places.extend(slots.iter().map(|own| own.place));
        self.own.clear();
        grow(&mut self.own, samples.saturating_mul(self.count), 0)
    }

    /// Makes the sound of a packet, and says whether it is without loss. `None` if there is none.
    fn packet(&mut self, packet: &[u8]) -> Result<Option<bool>, OutOfMemory> {
        let (was_lossless, had_core) = (self.was_lossless, self.had_core);
        (self.was_lossless, self.had_core) = (false, false);
        let mut rest = packet;
        let mut frame = None;
        if core::begins(packet) {
            let Some(size) = self.core.read(packet) else { return Ok(None) };
            frame = packet.get(..size);
            rest = packet.get(aligned(size)..).unwrap_or_default();
        }
        let parts = substream::read(rest).unwrap_or_default();
        let part = |own: &Option<Range<usize>>| own.clone().and_then(|own| rest.get(own));

        // Sound without loss: it is read, or that of the next packets is on its way, and the core is played as long.
        let mut is_new = false;
        let mut is_lossless = false;
        if let Some(own) = &parts.lossless
            && let Some(data) = rest.get(own.bytes.clone())
        {
            if self.lossless.is_empty() {
                self.lossless.try_reserve_exact(1).map_err(|_unavailable| OutOfMemory)?;
                self.lossless.push(Lossless::new());
            }
            if let Some(all) = self.lossless.first_mut() {
                let end = all.packet(data, own, parts.has_speakers)?;
                is_new = matches!(end, End::Read(_));
                is_lossless = is_new || end == End::NoFrame && was_lossless && frame.is_some();
            }
        }
        if let Some(frame) = frame {
            let more = core::More {
                channels: part(&parts.channels),
                finer: part(&parts.finer),
                higher: part(&parts.higher),
            };
            self.core.more(frame, more, is_lossless)?;
        }
        self.was_lossless = is_lossless;
        if is_lossless && let Some(is_whole) = self.exact(frame.is_some(), is_new, had_core)? {
            return Ok(Some(is_whole));
        }
        self.was_lossless = false;
        if frame.is_none() {
            let Some(own) = part(&parts.express) else { return Ok(None) };
            return self.few(own);
        }
        if !is_lossless {
            self.core.sound(false)?;
            self.had_core = true;
        }
        self.core.part();
        self.is_express = false;
        self.count = 0;
        for at in 0..32 {
            if self.core.all().any(|own| own == at) {
                self.slot(0, 0, at);
            }
        }
        (self.rate, self.depth) = (self.core.rate(), DEPTH);
        self.arrange(self.core.samples())?;
        let step = self.count.max(1);
        for (first, slot) in self.slots.iter().enumerate().take(self.count) {
            let to = self.own.iter_mut().skip(first).step_by(step);
            for (to, own) in to.zip(self.core.of(slot.speaker).unwrap_or_default()) {
                *to = fit(*own);
            }
        }
        Ok(Some(false))
    }

    /// Makes the sound of a packet of few bytes. `None` if there is none.
    fn few(&mut self, data: &[u8]) -> Result<Option<bool>, OutOfMemory> {
        if self.express.is_empty() {
            self.express.try_reserve_exact(1).map_err(|_unavailable| OutOfMemory)?;
            self.express.push(Express::new());
        }
        let Some(mut own) = self.express.pop() else { return Ok(None) };
        let is_there = self.played(&mut own, data);
        self.express.push(own);
        is_there
    }

    fn played(&mut self, own: &mut Express, data: &[u8]) -> Result<Option<bool>, OutOfMemory> {
        if own.packet(data)?.is_none() {
            return Ok(None);
        }
        self.is_express = true;
        self.count = 0;
        for (speaker, channel) in own.speakers().zip(0..usize::MAX) {
            self.slot(0, channel, speaker);
        }
        (self.rate, self.depth) = (own.rate(), DEPTH);
        self.arrange(own.samples())?;
        let step = self.count.max(1);
        let each = own.samples();
        for (first, slot) in self.slots.iter().enumerate().take(self.count) {
            let from = slot.channel.wrapping_mul(each);
            let from = own.sound.get(from..from.wrapping_add(each)).unwrap_or_default();
            for (to, own) in self.own.iter_mut().skip(first).step_by(step).zip(from) {
                *to = whole(*own);
            }
        }
        Ok(Some(false))
    }

    /// Makes sound without loss, and says whether it is that. It is the core instead if nothing new was read; or if there was no core
    /// before: the first sound of one lacks what came before it, and channels that are in others would be heard in them. `None` if it does
    /// not fit the core.
    fn exact(
        &mut self,
        has_core: bool,
        is_new: bool,
        goes_on: bool,
    ) -> Result<Option<bool>, OutOfMemory> {
        let Some(all) = self.lossless.first_mut() else { return Ok(None) };
        let rate = all.sets[0].rate;
        if has_core {
            self.core.sound(rate == 96_000 && self.core.rate_told() == 48_000)?;
            self.had_core = true;
        }
        let core = has_core.then_some(&self.core);
        let is_whole = !has_core || is_new && (goes_on || !all.is_tied());
        if !is_whole {
            all.play_core(&self.core);
        }
        if all.undo(core).is_none() {
            return Ok(None);
        }
        let first = all.sets[0];
        self.is_express = false;
        let double = u32::from(first.halves > 1);
        let samples = all.head.samples.wrapping_shl(double);
        (self.rate, self.depth) = (rate.wrapping_shl(double), first.output());
        self.count = 0;
        for at in 0..SETS {
            let own = self.lossless.first().and_then(|own| own.used().get(at).copied());
            let Some(own) = own else { break };
            for (channel, speaker) in own.speakers.into_iter().enumerate().take(own.channels) {
                self.slot(at, channel, speaker);
            }
        }
        self.arrange(samples)?;
        let step = self.count.max(1);
        let Some(all) = self.lossless.first_mut() else { return Ok(None) };
        for (first, slot) in self.slots.iter().enumerate().take(self.count) {
            let to = self.own.iter_mut().skip(first).step_by(step);
            if all.write((slot.set, slot.channel), to).is_none() {
                return Ok(None);
            }
        }
        Ok(Some(is_whole))
    }
}

#[cfg(test)]
mod made;
#[cfg(test)]
mod made_exact;
#[cfg(test)]
mod made_more;
#[cfg(test)]
mod tests;
