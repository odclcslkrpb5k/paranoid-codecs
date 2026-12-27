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
//! A decoder of FLAC sound, as of music files and films, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and every sample
//! as it was.
//!
//! Numbers in parentheses are sections of RFC 9639.

mod bits;
mod head;
mod parts;

pub use head::Info;

use bits::Bits;
use head::{Head, Pair};
use parts::Sample;
use std::fmt;

/// Channels at the most.
const CHANNELS: usize = 8;

/// Why there is no decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// What is said of the sound is not what it was.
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
    BackCenter,
    SideLeft,
    SideRight,
}

/// Where the speakers of so many channels are (9.1.3).
fn places(count: usize) -> &'static [Place] {
    use Place::{BackCenter, BackLeft, BackRight, Center, Left, Low, Right, SideLeft, SideRight};
    match count {
        1 => &[Center],
        2 => &[Left, Right],
        3 => &[Left, Right, Center],
        4 => &[Left, Right, BackLeft, BackRight],
        5 => &[Left, Right, Center, BackLeft, BackRight],
        6 => &[Left, Right, Center, Low, BackLeft, BackRight],
        7 => &[Left, Right, Center, Low, BackCenter, SideLeft, SideRight],
        8 => &[Left, Right, Center, Low, BackLeft, BackRight, SideLeft, SideRight],
        _ => &[],
    }
}

/// The sound of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    /// Where the speakers of its channels are, in the order in which they have samples. (A file may have a comment that says otherwise.)
    pub places: &'a [Place],
    /// Samples a second.
    pub rate: u32,
    /// Bits a sample.
    pub depth: u32,
    /// Those of all channels for a time, and then those for the next: from -2^(depth - 1) on, and less than 2^(depth - 1).
    pub samples: &'a [i32],
    /// The number of the first of these in the stream, if the frame says it, or if all frames are as long and `Info` is known.
    pub first: Option<u64>,
    /// How many bytes it was, for one who has a file and not packets: 0 if there is no frame.
    pub bytes: usize,
    /// It is not what it was: it is silent.
    pub is_damaged: bool,
}

/// Decodes frames, as a file has them.
#[derive(Clone, Debug, Default)]
pub struct Decoder {
    info: Option<Info>,
    /// The channels of a frame, one after the other.
    own: Vec<i32>,
    /// How two channels of 32 bits differ.
    side: Vec<i64>,
    sound: Vec<i32>,
    last: Option<Head>,
}

fn grow<T: Clone + Default>(to: &mut Vec<T>, count: usize) -> Option<&mut [T]> {
    if to.len() < count {
        to.try_reserve_exact(count.wrapping_sub(to.len())).ok()?;
        to.resize(count, T::default());
    }
    to.get_mut(..count)
}

/// A checksum of 16 bits (9.3).
fn sum(own: &[u8]) -> u16 {
    own.iter().fold(0, |sum, own| {
        let [high, low] = sum.to_be_bytes();
        let step = SUMS.get(usize::from(high ^ own)).copied().unwrap_or(0);
        u16::from_be_bytes([low, 0]) ^ step
    })
}

/// What each first byte does to it.
static SUMS: [u16; 256] = sums();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn sums() -> [u16; 256] {
    let mut all = [0u16; 256];
    let mut i = 0;
    let mut first = 0u16;
    while i < 256 {
        let mut own = first;
        let mut bit = 0;
        while bit < 8 {
            own = (own << 1) ^ if own & 0x8000 > 0 { 0x8005 } else { 0 };
            bit += 1;
        }
        all[i] = own;
        first = first.wrapping_add(0x100);
        i += 1;
    }
    all
}

impl Decoder {
    /// Of a stream as its file describes it: with its first bytes from `fLaC` on, as a file and Matroska have them, or with what is in the `dfLa` of an MP4.
    ///
    /// # Errors
    /// If that is not what it was.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let info = Info::read(head).ok_or(Error::Unknown)?;
        Ok(Self { info: Some(info), ..Self::default() })
    }

    /// Of a stream of which nothing is known. (Nearly all frames say all that is needed; those that do not are damaged for it.)
    #[must_use]
    pub fn plain() -> Self {
        Self::default()
    }

    /// What the file says of all its sound.
    #[must_use]
    pub fn info(&self) -> Option<&Info> {
        self.info.as_ref()
    }

    /// Makes the sound of a frame. There may be more after it. (No frame needs another, so none has to be decoded before one that is to be heard.)
    ///
    /// # Errors
    /// If there is no memory for it.
    pub fn frame(&mut self, bytes: &[u8]) -> Result<Frame<'_>, Error> {
        let head = Head::read(bytes, self.info.as_ref());
        let is_there = head.is_some();
        // (One that is missing is as long as the last.)
        let Some(head) = head.or(self.last) else {
            let (rate, depth) = self.info.map_or((0, 0), |own| (own.rate, own.depth));
            return Ok(Frame {
                places: &[],
                rate,
                depth,
                samples: &[],
                first: None,
                bytes: 0,
                is_damaged: true,
            });
        };
        self.last = Some(head);
        let all = head.count.saturating_mul(head.channels);
        grow(&mut self.sound, all).ok_or(Error::OutOfMemory)?;
        grow(&mut self.own, all).ok_or(Error::OutOfMemory)?;
        if head.depth == 32 && head.pair != Pair::Apart {
            grow(&mut self.side, head.count).ok_or(Error::OutOfMemory)?;
        }
        let long = if is_there { self.read(bytes, &head) } else { None };
        let sound = self.sound.get_mut(..all).unwrap_or_default();
        if long.is_none() {
            sound.fill(0);
        }
        let first = if head.is_sample {
            Some(head.number)
        } else {
            self.info.and_then(|own| head.number.checked_mul(own.sizes.1.into()))
        };
        Ok(Frame {
            places: places(head.channels),
            rate: head.rate,
            depth: head.depth,
            samples: sound,
            first: first.filter(|_| long.is_some()),
            bytes: long.unwrap_or(0),
            is_damaged: long.is_none(),
        })
    }

    /// Reads all channels; how many bytes that was. `None` if anything is not what it was.
    fn read(&mut self, bytes: &[u8], head: &Head) -> Option<usize> {
        let mut bits = Bits::new(bytes.get(head.long..)?);
        let count = head.count;
        let all = self.own.get_mut(..count.checked_mul(head.channels)?)?;
        // Which channel is how the two differ, that has a bit more.
        let side = match head.pair {
            Pair::Apart => CHANNELS,
            Pair::SideRight => 0,
            Pair::LeftSide | Pair::MiddleSide => 1,
        };
        for (at, own) in (0..CHANNELS).zip(all.chunks_exact_mut(count.max(1))) {
            if at != side {
                parts::read(&mut bits, head.depth, own)?;
            } else if head.depth < 32 {
                parts::read(&mut bits, head.depth.wrapping_add(1), own)?;
            } else {
                parts::read(&mut bits, 33, self.side.get_mut(..count)?)?;
            }
        }
        bits.align();
        let long = head.long.checked_add(bits.read())?;
        let end = long.checked_add(2)?;
        if sum(bytes.get(..end)?) != 0 {
            return None;
        }
        let sound = self.sound.get_mut(..all.len())?;
        if head.pair == Pair::Apart {
            apart(all, head.channels, count, sound);
            return Some(end);
        }
        let (one, two) = all.split_at_checked(count)?;
        if head.depth == 32 {
            let side = self.side.get(..count)?;
            let own = if head.pair == Pair::SideRight { two } else { one };
            let wide = own.iter().map(|own| i64::from(*own)).zip(side.iter().copied());
            join(wide, head.pair, sound);
        } else if head.pair == Pair::SideRight {
            join(two.iter().copied().zip(one.iter().copied()), head.pair, sound);
        } else {
            join(one.iter().copied().zip(two.iter().copied()), head.pair, sound);
        }
        Some(end)
    }
}

/// Channels that are stored as they are, each sample beside those of the others.
fn apart(all: &[i32], channels: usize, count: usize, to: &mut [i32]) {
    if let (2, Some((one, two))) = (channels, all.split_at_checked(count)) {
        for (to, (one, two)) in to.as_chunks_mut::<2>().0.iter_mut().zip(one.iter().zip(two)) {
            *to = [*one, *two];
        }
        return;
    }
    for (at, own) in (0..CHANNELS).zip(all.chunks_exact(count.max(1))) {
        for (to, own) in to.iter_mut().skip(at).step_by(channels.max(1)).zip(own) {
            *to = *own;
        }
    }
}

/// Left and right, of one of them or their mean, and by how much the left one is above the right (4.2).
fn join<T: Sample>(own: impl Iterator<Item = (T, T)>, pair: Pair, to: &mut [i32]) {
    let slots = to.as_chunks_mut::<2>().0.iter_mut();
    match pair {
        Pair::SideRight => {
            for (to, (right, side)) in slots.zip(own) {
                *to = [right.plus(side).low(), right.low()];
            }
        }
        Pair::LeftSide | Pair::Apart => {
            for (to, (left, side)) in slots.zip(own) {
                *to = [left.low(), left.minus(side).low()];
            }
        }
        Pair::MiddleSide => {
            for (to, (middle, side)) in slots.zip(own) {
                // (The mean lost its lowest bit, which is the difference's too.)
                let right = middle.minus(side.half());
                *to = [right.plus(side).low(), right.low()];
            }
        }
    }
}
