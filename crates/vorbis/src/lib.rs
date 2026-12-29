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
//! A decoder of Vorbis sound, as of Ogg files, of `WebM` and of many games, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics,
//! and any packet from the one before it on.
//!
//! Numbers in parentheses are sections of the specification, <https://xiph.org/vorbis/doc/Vorbis_I_spec.html>.

mod bits;
mod book;
mod curve;
mod fine;
mod numbers;
mod setup;
mod transform;

/// The transform of this crate, for a sibling that needs the same one. Not for others: it changes as this crate needs.
#[doc(hidden)]
pub mod parts {
    pub use crate::transform::{Cosines, real, single};
}

use bits::Bits;
use book::Book;
use curve::Told;
use fine::{Fine, Work};
use setup::Setup;
use std::f64::consts::PI;
use std::fmt;
use transform::{Cosines, real, single};

/// Packets that a decoder must be given before those that are to be heard, where it does not begin at the start: each needs the one before.
pub const LEAD: u32 = 1;

/// What is louder is not what it was: a million times as loud as is meant. It is silent instead, as is what is no number.
const LOUDEST: f32 = 1e6;

/// Channels at the most.
const CHANNELS: usize = 255;

/// Why there is no decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// It would take more memory than any stream has that was made to be heard.
    TooLarge,
    /// What is said of the sound is not what it was, or it is of a kind that is not known.
    Unknown,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::TooLarge => "sound that takes too much memory",
            Self::Unknown => "sound of a kind that is not known",
        })
    }
}

impl std::error::Error for Error {}

/// Where a channel's speaker is. They are in the order in which players have them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Left,
    Right,
    Center,
    /// Low sounds only: the ".1" of 5.1.
    Low,
    BackLeft,
    BackRight,
    BackCenter,
    SideLeft,
    SideRight,
    /// It is not known where they are: the channels are counted from 0, in the order in which the stream has them.
    Further(u8),
}

/// Where the speakers of so many channels are, in the order of the stream (4.3.9).
fn places(count: usize) -> &'static [Place] {
    use Place::{BackCenter, BackLeft, BackRight, Center, Left, Low, Right, SideLeft, SideRight};
    match count {
        1 => &[Center],
        2 => &[Left, Right],
        3 => &[Left, Center, Right],
        4 => &[Left, Right, BackLeft, BackRight],
        5 => &[Left, Center, Right, BackLeft, BackRight],
        6 => &[Left, Center, Right, BackLeft, BackRight, Low],
        7 => &[Left, Center, Right, SideLeft, SideRight, BackCenter, Low],
        8 => &[Left, Center, Right, SideLeft, SideRight, BackLeft, BackRight, Low],
        _ => &[],
    }
}

/// Makes room for so many more.
pub(crate) fn room<T>(to: &mut Vec<T>, count: usize) -> Result<(), Error> {
    to.try_reserve_exact(count).ok().ok_or(Error::OutOfMemory)
}

/// Makes a list as long as it is to be, once.
pub(crate) fn grow<T: Clone>(to: &mut Vec<T>, count: usize, own: T) -> Result<(), Error> {
    room(to, count.saturating_sub(to.len()))?;
    to.resize(count, own);
    Ok(())
}

/// The sound of a packet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Those of all channels for a time, and then those for the next: from -1 to 1, or a little beyond. The first packet has none, nor has the
    /// first after [`Decoder::reset`].
    pub samples: &'a [f32],
    /// The packet is not what it was: it is as if it were silent, and as long as the one before.
    pub is_damaged: bool,
}

/// What there is of a channel.
#[derive(Clone, Debug)]
struct Channel {
    told: Told,
    is_heard: bool,
    lines: Vec<f32>,
    /// Half of what the block before had in common with this one: the other half is the same backwards.
    kept: Vec<f32>,
}

/// Decodes packets, as a file has them.
#[derive(Clone, Debug)]
pub struct Decoder {
    setup: Setup,
    places: Vec<Place>,
    /// Which place has each channel of the stream.
    order: Vec<usize>,
    turns: [Cosines; 2],
    /// How each block begins, where it has as many lines in common with another as a short one or a long one has.
    rises: [Vec<f32>; 2],
    channels: Vec<Channel>,
    work: Work,
    /// The sound of a channel.
    own: Vec<f32>,
    sound: Vec<f32>,
    /// Lines of the block before, if there was one.
    before: Option<usize>,
}

/// How a block begins (4.3.1).
fn rise_of(size: usize) -> Result<Vec<f32>, Error> {
    let mut own = Vec::new();
    grow(&mut own, size, 0.0)?;
    for (to, at) in own.iter_mut().zip(0..usize::MAX) {
        let wave = (PI / 2.0 * (real(at) + 0.5) / real(size)).sin();
        *to = single((PI / 2.0 * wave * wave).sin());
    }
    Ok(own)
}

impl Decoder {
    /// Of a stream as Matroska, MP4 and others describe it: with the three packets of its head stored as one.
    ///
    /// # Errors
    /// If that is not what it was or takes too much memory, or there is none.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let [first, _, third] = setup::packets(head).ok_or(Error::Unknown)?;
        Self::of(first, third)
    }

    /// Of a stream that has its head as its first and its third packet, as in Ogg. (What the second one says is not heard.)
    ///
    /// # Errors
    /// If that is not what it was or takes too much memory, or there is none.
    pub fn of(first: &[u8], third: &[u8]) -> Result<Self, Error> {
        let setup = Setup::read(first, third)?;
        let (count, [short, long]) = (setup.channels, setup.sizes);
        // (What stands beside each place is which channel it is.)
        let mut sorted = Vec::new();
        room(&mut sorted, count)?;
        let known = places(count);
        sorted.extend(
            (0..count).zip(0..=u8::MAX).map(|(at, further)| {
                (known.get(at).copied().unwrap_or(Place::Further(further)), at)
            }),
        );
        sorted.sort_unstable();
        let (mut places, mut order) = (Vec::new(), Vec::new());
        room(&mut places, count)?;
        places.extend(sorted.iter().map(|own| own.0));
        grow(&mut order, count, 0)?;
        for (at, own) in (0..count).zip(&sorted) {
            if let Some(to) = order.get_mut(own.1) {
                *to = at;
            }
        }
        let mut channels = Vec::new();
        room(&mut channels, count)?;
        for _ in 0..count {
            let (mut lines, mut kept) = (Vec::new(), Vec::new());
            grow(&mut lines, long, 0.0)?;
            grow(&mut kept, long >> 1, 0.0)?;
            channels.push(Channel { told: Told::new(), is_heard: false, lines, kept });
        }
        let (mut own, mut sound, mut work) = (Vec::new(), Vec::new(), Work::default());
        let all = long.saturating_mul(count);
        grow(&mut own, long, 0.0)?;
        grow(&mut sound, all, 0.0)?;
        grow(&mut work.lines, all, 0.0)?;
        grow(&mut work.classes, all, 0)?;
        Ok(Self {
            turns: [Cosines::new(short)?, Cosines::new(long)?],
            rises: [rise_of(short)?, rise_of(long)?],
            setup,
            places,
            order,
            channels,
            work,
            own,
            sound,
            before: None,
        })
    }

    /// Where the speakers of its channels are.
    #[must_use]
    pub fn places(&self) -> &[Place] {
        &self.places
    }

    /// Samples of each channel a second.
    #[must_use]
    pub fn rate(&self) -> u32 {
        self.setup.rate
    }

    /// Forgets all sound: for a packet that does not follow the last one.
    pub fn reset(&mut self) {
        self.before = None;
    }

    /// How long a packet is, without decoding it: `None` if it is not one of sound.
    ///
    /// It brings as many samples as half of this and half of what the one before has.
    #[must_use]
    pub fn length(&self, packet: &[u8]) -> Option<usize> {
        self.setup.block(&mut Bits::new(packet)).map(|own| own.0)
    }

    /// Makes the sound of a packet.
    pub fn frame(&mut self, packet: &[u8]) -> Frame<'_> {
        let own = self.lines(packet);
        let is_damaged = own.is_none();
        let size = own.or(self.before).unwrap_or(self.setup.sizes[0]);
        let is_long = size == self.setup.sizes[1];
        let count = self.before.map_or(0, |own| own.wrapping_add(size) >> 1);
        let every = self.channels.len().max(1);
        let [short, long] = &self.turns;
        let turn = if is_long { long } else { short };
        // (What they have in common is as long as the shorter one.)
        let [short, long] = &self.rises;
        let common = self.before.unwrap_or(size).min(size);
        let rise = if common == long.len() { long } else { short };
        for (channel, at) in self.channels.iter_mut().zip(&self.order) {
            let lines = channel.lines.get_mut(..size).unwrap_or_default();
            if is_damaged || !channel.is_heard {
                lines.fill(0.0);
            } else {
                turn.turn(lines);
            }
            let (low, high) = lines.split_at_mut_checked(size >> 1).unwrap_or_default();
            let kept = channel.kept.get_mut(..self.before.unwrap_or(0) >> 1).unwrap_or_default();
            let own = self.own.get_mut(..count).unwrap_or_default();
            join(kept, high, rise, own);
            for (to, own) in self.sound.iter_mut().skip(*at).step_by(every).zip(own) {
                // (What is no number is not less than anything.)
                *to = if own.abs() < LOUDEST { *own } else { 0.0 };
            }
            for (to, own) in channel.kept.iter_mut().zip(low) {
                *to = *own;
            }
        }
        self.before = Some(size);
        let samples = self.sound.get(..count.saturating_mul(every)).unwrap_or_default();
        Frame { places: &self.places, samples, is_damaged }
    }

    /// Reads the lines of all channels; how many there are of each. `None` if the packet is none of sound.
    fn lines(&mut self, packet: &[u8]) -> Option<usize> {
        let Self { setup, channels, work, .. } = self;
        let mut bits = Bits::new(packet);
        let (size, is_long, way) = setup.block(&mut bits)?;
        let curve = |part: &u8| {
            let with = way.with.get(usize::from(*part))?;
            setup.curves.get(usize::from(with.0))
        };
        // (Of what ends before all is read, the rest is silent.)
        for (own, part) in channels.iter_mut().zip(&way.parts) {
            let told = curve(part)?.told(&mut bits, &setup.books, &mut own.told);
            own.is_heard = told.is_some();
            own.lines.get_mut(..size)?.fill(0.0);
        }
        // Which curves there are: for of a pair, the other is read too.
        let mut has = [false; CHANNELS];
        for (to, own) in has.iter_mut().zip(channels.iter()) {
            *to = own.is_heard;
        }
        for &(sum, off) in &way.pairs {
            let is_heard = |own: usize| channels.get(own).is_some_and(|own| own.is_heard);
            if is_heard(sum) || is_heard(off) {
                for own in [sum, off] {
                    channels.get_mut(own)?.is_heard = true;
                }
            }
        }
        for (part, with) in (0..u8::MAX).zip(&way.with) {
            let fine = setup.fines.get(usize::from(with.1))?;
            fill(fine, &mut bits, &setup.books, (channels, &way.parts, part), size, work)?;
        }
        for &(sum, off) in way.pairs.iter().rev() {
            let [sum, off] = channels.get_disjoint_mut([sum, off]).ok()?;
            // (Where neither is heard there is nothing to do.)
            if sum.is_heard || off.is_heard {
                let lines = sum.lines.iter_mut().zip(&mut off.lines).take(size);
                for (sum, off) in lines {
                    (*sum, *off) = apart(*sum, *off);
                }
            }
        }
        for ((own, part), has) in channels.iter_mut().zip(&way.parts).zip(has) {
            own.is_heard = has;
            if has {
                curve(part)?.draw(&own.told, is_long, own.lines.get_mut(..size)?);
            }
        }
        Some(size)
    }
}

/// Reads the lines of the channels of one part.
fn fill(
    fine: &Fine,
    bits: &mut Bits<'_>,
    books: &[Book],
    (channels, parts, part): (&mut [Channel], &[u8], u8),
    size: usize,
    work: &mut Work,
) -> Option<()> {
    let is_mixed = fine.is_mixed();
    let of_part = || (0..CHANNELS).zip(parts).filter(|own| *own.1 == part).map(|own| own.0);
    let is_heard = |at: usize| channels.get(at).is_some_and(|own| own.is_heard);
    if !of_part().any(is_heard) {
        return Some(());
    }
    let is_read = |at: &usize| is_mixed || is_heard(*at);
    let count = of_part().filter(is_read).fold(0usize, |all, _| all.wrapping_add(1));
    let all = count.checked_mul(size)?;
    work.lines.get_mut(..all)?.fill(0.0);
    // (What ends early is as it is up to there.)
    let _whole = fine.lines(bits, books, (count, size), work);
    let lines = work.lines.get(..all)?;
    for (own, i) in channels
        .iter_mut()
        .zip(parts)
        .filter(|(own, of)| **of == part && (is_mixed || own.is_heard))
        .map(|own| own.0)
        .zip(0..CHANNELS)
    {
        let to = own.lines.get_mut(..size)?.iter_mut();
        if is_mixed {
            for (to, own) in to.zip(lines.iter().skip(i).step_by(count.max(1))) {
                *to = *own;
            }
        } else {
            for (to, own) in to.zip(lines.get(i.wrapping_mul(size)..)?) {
                *to = *own;
            }
        }
    }
    Some(())
}

/// A pair of lines, of their sum and how they differ (4.3.5).
#[inline]
fn apart(sum: f32, off: f32) -> (f32, f32) {
    // As the specification has it: the larger one, and by how much the other is less in the direction of its sign.
    let by = if sum > 0.0 { off } else { -off };
    if off > 0.0 { (sum, sum - by) } else { (sum + by, sum) }
}

/// Joins what is kept of a block with the next one, `high` being the second half of its transform (4.3.8).
///
/// Of both, only one half was ever different: `kept` is the end of the block before, from its middle on, and both `kept` and `high` stand for
/// twice as many samples, that are the same backwards, or the same but for the sign.
fn join(kept: &[f32], high: &[f32], rise: &[f32], to: &mut [f32]) {
    let half = rise.len() >> 1;
    // Before what they have in common there is only the one, after it only the other.
    let alone = kept.len().saturating_sub(half);
    let (common, later) = kept.split_at_checked(half).unwrap_or_default();
    let (first, rest) = to.split_at_mut_checked(alone).unwrap_or_default();
    for (to, own) in first.iter_mut().zip(later.iter().rev()) {
        *to = -own;
    }
    let (both, last) = rest.split_at_mut_checked(rise.len()).unwrap_or_default();
    let (before, after) =
        high.split_at_checked(high.len().saturating_sub(half)).unwrap_or_default();
    let (left, right) = both.split_at_mut_checked(half).unwrap_or_default();
    let ends = left.iter_mut().zip(right.iter_mut().rev());
    let values = common.iter().rev().zip(after);
    let rises = rise.iter().zip(rise.iter().rev());
    for (((left, right), (old, new)), (low, high)) in ends.zip(values).zip(rises) {
        *left = new * low - old * high;
        *right = -(old * low + new * high);
    }
    for (to, own) in last.iter_mut().zip(before.iter().rev()) {
        *to = -own;
    }
}
