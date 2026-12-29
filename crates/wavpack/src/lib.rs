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
//! A decoder of `WavPack` sound, as of music files and films, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and every sample
//! as it was.
//!
//! What the format is stands nowhere in full but in its own program, <https://github.com/dbry/WavPack>: names in parentheses are those of its parts.

mod bits;
mod block;
mod dsd;
mod finish;
mod passes;
mod slow;
mod words;

use block::{Block, Head, LONGEST};
use slow::Past;
use std::fmt;

/// Channels at the most. (The format has room for 4,096. No film or music has so many, and a few bytes can ask for all of them.)
const CHANNELS: usize = 32;

/// Why there is no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
        })
    }
}

impl std::error::Error for Error {}

/// Where a channel's speaker is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Place {
    Left,
    Right,
    Center,
    /// Low sounds only: the ".1" of 5.1.
    Low,
    BackLeft,
    BackRight,
    /// Between the left one and the center.
    NearLeft,
    NearRight,
    BackCenter,
    SideLeft,
    SideRight,
    /// Somewhere else, or it is not known where: the channels are counted from 0, in the order in which the file has them.
    Further(u8),
}

/// The speakers that a file has a bit for, from the lowest on. (Those above are at the ceiling.)
const PLACES: [Place; 11] = [
    Place::Left,
    Place::Right,
    Place::Center,
    Place::Low,
    Place::BackLeft,
    Place::BackRight,
    Place::NearLeft,
    Place::NearRight,
    Place::BackCenter,
    Place::SideLeft,
    Place::SideRight,
];

/// The samples of all channels for a time, and then those for the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Samples<'a> {
    /// From -2^(depth - 1) on, and less than 2^(depth - 1).
    Whole { depth: u32, own: &'a [i32] },
    /// From -1 to 1, or beyond.
    Real(&'a [f32]),
}

/// The sound of a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Samples a second.
    pub rate: u32,
    pub samples: Samples<'a>,
    /// The number of the first of these in the stream, if the frame says it.
    pub first: Option<u64>,
    /// How many samples of each channel the whole stream has, if the frame says it.
    pub all: Option<u64>,
    /// How many bytes it was, for one who has a file and not packets: 0 if there is no frame.
    pub bytes: usize,
    /// The samples are not all that was recorded: something was lost, so that there was less to store. (The rest may be in a file beside it.)
    pub has_losses: bool,
    /// It was stored with one bit a sample, and 8 times as many of them: a filter made these.
    pub is_dsd: bool,
    /// It is not what it was: it is silent.
    pub is_damaged: bool,
}

/// What of a frame's sound is known.
#[derive(Clone, Copy, Debug, Default)]
struct Shape {
    count: usize,
    channels: usize,
    depth: u32,
    is_real: bool,
    is_dsd: bool,
    has_losses: bool,
}

/// Decodes frames, as a file has them.
#[derive(Clone, Debug)]
pub struct Decoder {
    /// Heads are as Matroska has them.
    is_short: bool,
    rate: u32,
    places: [Place; CHANNELS],
    /// What the last frame was like, for one that is missing.
    last: Shape,
    /// The samples of a block.
    own: Vec<i32>,
    whole: Vec<i32>,
    real: Vec<f32>,
    tables: dsd::Tables,
    /// What came before of sound with one bit a sample, and the number of the sample after that.
    past: [Past; CHANNELS],
    next: Option<u64>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

fn grow<T: Clone + Default>(to: &mut Vec<T>, count: usize) -> Result<&mut [T], Error> {
    if to.len() < count {
        to.try_reserve_exact(count.wrapping_sub(to.len())).ok().ok_or(Error::OutOfMemory)?;
        to.resize(count, T::default());
    }
    Ok(to.get_mut(..count).unwrap_or_default())
}

/// Two samples of each time beside each other.
fn pairs(own: &mut [i32]) -> &mut [[i32; 2]] {
    own.as_chunks_mut::<2>().0
}

fn short(own: [u8; 2]) -> i32 {
    i16::from_le_bytes(own).into()
}

fn long(own: [u8; 2]) -> i32 {
    u16::from_le_bytes(own).into()
}

fn size(own: u32) -> usize {
    usize::try_from(own).unwrap_or(usize::MAX)
}

/// How a frame ended: `None` in place of a shape if it is not what it was.
struct Read {
    shape: Option<Shape>,
    first: Option<u64>,
    all: Option<u64>,
    bytes: usize,
}

impl Decoder {
    /// Of a file, whose frames begin with `wvpk`. There is nothing to be known of it before.
    #[must_use]
    pub fn new() -> Self {
        Self {
            is_short: false,
            // (What nobody said is this.)
            rate: 44_100,
            places: [Place::Center; CHANNELS],
            last: Shape::default(),
            own: Vec::new(),
            whole: Vec::new(),
            real: Vec::new(),
            tables: dsd::Tables::default(),
            past: [Past::default(); CHANNELS],
            next: None,
        }
    }

    /// Of a Matroska, that leaves out most of each head. (What it has as the track's setup says nothing that is needed.)
    #[must_use]
    pub fn matroska() -> Self {
        Self { is_short: true, ..Self::new() }
    }

    /// Makes the sound of a frame, which is that of one block for each two channels or so. There may be more after it, but not of a Matroska. A frame can
    /// have no samples: a file may end with one that says something else.
    ///
    /// No frame needs another, so none has to be decoded before one that is to be heard. (Only the first seven samples of [`Frame::is_dsd`] have
    /// something of the last ones before.)
    ///
    /// # Errors
    /// If there is no memory for it.
    pub fn frame(&mut self, bytes: &[u8]) -> Result<Frame<'_>, Error> {
        let read = self.read(bytes)?;
        let is_damaged = read.shape.is_none();
        let shape = read.shape.unwrap_or(self.last);
        if shape.count > 0 {
            self.last = shape;
        }
        let all = shape.count.saturating_mul(shape.channels);
        if is_damaged {
            if shape.is_real {
                grow(&mut self.real, all)?.fill(0.0);
            } else {
                grow(&mut self.whole, all)?.fill(0);
            }
        }
        if is_damaged || !shape.is_dsd {
            self.next = None;
        }
        Ok(Frame {
            places: self.places.get(..shape.channels).unwrap_or_default(),
            rate: self.rate,
            samples: if shape.is_real {
                Samples::Real(self.real.get(..all).unwrap_or_default())
            } else {
                Samples::Whole {
                    depth: shape.depth,
                    own: self.whole.get(..all).unwrap_or_default(),
                }
            },
            first: read.first,
            all: read.all,
            bytes: read.bytes,
            has_losses: shape.has_losses,
            is_dsd: shape.is_dsd,
            is_damaged,
        })
    }

    /// Reads all blocks of a frame.
    fn read(&mut self, bytes: &[u8]) -> Result<Read, Error> {
        let mut rest = bytes;
        let mut read = Read { shape: None, first: None, all: None, bytes: 0 };
        let mut count = None;
        if self.is_short {
            let Some((own, after)) = bytes.split_first_chunk::<4>() else { return Ok(read) };
            count = usize::try_from(u32::from_le_bytes(*own)).ok().filter(|own| *own <= LONGEST);
            if count.is_none() {
                return Ok(read);
            }
            rest = after;
        }
        // How many channels there are is known at last, and so where each sample goes: this goes through all heads first.
        let mut shape = Shape::default();
        let mut mask = None;
        let mut is_right = true;
        let mut heads = rest;
        loop {
            let next = match count {
                Some(count) => Head::short(count, heads),
                None => Head::read(heads),
            };
            let Some((head, body, after)) = next else {
                is_right = false;
                break;
            };
            let is_begin = shape.channels == 0;
            if is_begin && head.count == 0 {
                // Nothing is heard of it: it only tells something, as what came after the sound in a file that this was made of.
                read.bytes = bytes.len().wrapping_sub(after.len());
                read.shape = Some(Shape { count: 0, ..self.last });
                return Ok(read);
            }
            if is_begin {
                (read.first, read.all) = (head.first, head.all);
                shape.count = head.count;
                shape.depth = if head.is_dsd() { 24 } else { head.bytes().wrapping_mul(8) };
                (shape.is_real, shape.is_dsd) = (head.is_real(), head.is_dsd());
            }
            // (Another frame's, if one of this is missing.)
            if !is_begin && (head.is_begin() || head.first != read.first) {
                is_right = false;
                break;
            }
            heads = after;
            read.bytes = bytes.len().wrapping_sub(after.len());
            shape.channels = shape.channels.wrapping_add(if head.is_mono() { 1 } else { 2 });
            is_right &= is_begin == head.is_begin()
                && shape.channels <= CHANNELS
                && shape.count == head.count
                && (shape.is_real, shape.is_dsd) == (head.is_real(), head.is_dsd());
            if let Some(own) = Block::read(&head, body) {
                self.rate = own.rate.unwrap_or(self.rate);
                mask = mask.or(own.mask);
                shape.has_losses |= head.has_loss() || own.is_short(&head);
            } else {
                is_right = false;
            }
            if head.is_end() {
                break;
            }
        }
        if !is_right {
            // (As long as it says, if it is like the last.)
            if shape.count > 0 && self.last.count > 0 {
                self.last.count = shape.count;
            }
            return Ok(read);
        }
        self.set_places(shape.channels, mask);
        // (Of what is a Matroska's it is not known whether it comes after the last.)
        let is_after = self.is_short || self.next.is_some() && self.next == read.first;
        if !(shape.is_dsd && is_after) {
            self.past = [Past::default(); CHANNELS];
        }
        let mut at = 0usize;
        while at < shape.channels {
            let next = match count {
                Some(count) => Head::short(count, rest),
                None => Head::read(rest),
            };
            let Some((head, body, after)) = next else { return Ok(read) };
            rest = after;
            let channels = if head.is_mono() { 1 } else { 2 };
            let Some(own) = Block::read(&head, body) else { return Ok(read) };
            if !self.block(&own, &head, &shape, at)? {
                self.last = shape;
                return Ok(read);
            }
            at = at.wrapping_add(channels);
        }
        self.next =
            read.first.and_then(|own| own.checked_add(u64::try_from(shape.count).unwrap_or(0)));
        read.shape = Some(shape);
        Ok(read)
    }

    /// Makes the samples of a block, that are from this channel on. Whether they are what they were.
    fn block(
        &mut self,
        own: &Block<'_>,
        head: &Head,
        shape: &Shape,
        at: usize,
    ) -> Result<bool, Error> {
        let is_one = head.is_one();
        let stored = shape.count.wrapping_mul(if is_one { 1 } else { 2 });
        let all = grow(&mut self.own, stored)?;
        if own.make(head, all, &mut self.tables).is_none() {
            return Ok(false);
        }
        let long = shape.count.saturating_mul(shape.channels);
        if shape.is_dsd {
            let Some([one, others @ ..]) = self.past.get_mut(at..) else { return Ok(false) };
            if is_one {
                for own in all.iter_mut() {
                    *own = one.sample(own.to_le_bytes()[0]);
                }
                if let (false, Some(two)) = (head.is_mono(), others.first_mut()) {
                    *two = *one;
                }
            } else if let Some(two) = others.first_mut() {
                for own in pairs(all) {
                    let [first, second] = own.map(|own| own.to_le_bytes()[0]);
                    *own = [one.sample(first), two.sample(second)];
                }
            }
        }
        // Which of the block's samples each channel has: of two that are the same, both have the one.
        let which: &[(usize, usize)] = match (head.is_mono(), is_one) {
            (true, _) => &[(at, 0)],
            (false, true) => &[(at, 0), (at.wrapping_add(1), 0)],
            (false, false) => &[(at, 0), (at.wrapping_add(1), 1)],
        };
        let every = if is_one { 1 } else { 2 };
        if shape.is_real {
            let to = grow(&mut self.real, long)?;
            for (at, from) in which {
                let own = all.iter().skip(*from).step_by(every);
                for (to, own) in to.iter_mut().skip(*at).step_by(shape.channels.max(1)).zip(own) {
                    *to = f32::from_bits(own.cast_unsigned());
                }
            }
            return Ok(true);
        }
        let to = grow(&mut self.whole, long)?;
        for (at, from) in which {
            let own = all.iter().skip(*from).step_by(every);
            for (to, own) in to.iter_mut().skip(*at).step_by(shape.channels.max(1)).zip(own) {
                *to = *own;
            }
        }
        Ok(true)
    }

    /// Where so many speakers are, by the bits that a file has for them. If it has none, one is before the hearer and two are left and right.
    fn set_places(&mut self, channels: usize, mask: Option<u32>) {
        let mut mask = mask.unwrap_or(match channels {
            1 => 4,
            2 => 3,
            _ => 0,
        });
        let mut known = PLACES.iter().filter(|_| {
            let is_there = mask & 1 == 1;
            mask >>= 1;
            is_there
        });
        for (to, at) in self.places.iter_mut().zip(0..=u8::MAX) {
            *to = known.next().map_or(Place::Further(at), |own| *own);
        }
    }
}
