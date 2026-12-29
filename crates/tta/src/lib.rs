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
//! A decoder of TTA sound (True Audio), as of music files and films, held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and every
//! sample as it was.

mod bits;
mod channel;

use bits::Bits;
use channel::{Channel, Shifts};
use std::fmt;

/// Channels at the most.
const CHANNELS: usize = 8;
/// The most samples a second: with it a frame has less than a million samples of each channel.
const FASTEST: u32 = 768_000;

/// Why there is no decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// What is said of the sound is not what it was, or it is of a kind that is not known.
    Unknown,
    /// It can only be read by one who has the password.
    Secret,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
            Self::Secret => "sound that is kept secret by a password",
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

/// Where the speakers of so many channels are: as in WAV files, of which these were made.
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

/// What a file says of all its sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub channels: usize,
    /// Samples a second.
    pub rate: u32,
    /// Bits a sample: 8 to 24.
    pub depth: u32,
}

impl Info {
    /// How many samples each channel has in a frame, but for the last: those of 1.04489795918 seconds.
    #[must_use]
    pub fn long(&self) -> u32 {
        let all = u64::from(self.rate).saturating_mul(256).checked_div(245);
        all.and_then(|own| u32::try_from(own).ok()).unwrap_or(0)
    }
}

/// The sound of a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Those of all channels for a time, and then those for the next: from -2^(depth - 1) on, and less than 2^(depth - 1).
    pub samples: &'a [i32],
    /// It is not what it was: it is silent.
    pub is_damaged: bool,
}

/// Decodes frames, as a file has them.
#[derive(Clone, Debug)]
pub struct Decoder {
    info: Info,
    sound: Vec<i32>,
}

/// The lowest 32 bits.
fn low(own: i64) -> i32 {
    let [a, b, c, d, ..] = own.to_le_bytes();
    i32::from_le_bytes([a, b, c, d])
}

/// A checksum of 32 bits, as in ZIP and PNG.
fn sum(own: &[u8]) -> u32 {
    !own.iter().fold(u32::MAX, |sum, own| {
        let [first, ..] = sum.to_le_bytes();
        let step = SUMS.get(usize::from(first ^ own)).copied().unwrap_or(0);
        sum.wrapping_shr(8) ^ step
    })
}

/// What each lowest byte does to it.
static SUMS: [u32; 256] = sums();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn sums() -> [u32; 256] {
    let mut all = [0u32; 256];
    let mut i = 0;
    let mut first = 0u32;
    while i < 256 {
        let mut own = first;
        let mut bit = 0;
        while bit < 8 {
            own = (own >> 1) ^ if own & 1 > 0 { 0xEDB8_8320 } else { 0 };
            bit += 1;
        }
        all[i] = own;
        first += 1;
        i += 1;
    }
    all
}

impl Decoder {
    /// Of a file, that begins with `TTA1`: its first 22 bytes.
    ///
    /// # Errors
    /// If that is not what it was, or it is secret.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let head = head.first_chunk::<22>().ok_or(Error::Unknown)?;
        let [b'T', b'T', b'A', b'1', own @ ..] = *head else { return Err(Error::Unknown) };
        let [f0, f1, c0, c1, d0, d1, r0, r1, r2, r3, _, _, _, _, own @ ..] = own;
        let told = head.first_chunk::<18>().map(|own| sum(own));
        if told != Some(u32::from_le_bytes(own)) {
            return Err(Error::Unknown);
        }
        match [f0, f1] {
            [1, 0] => {}
            [2, 0] => return Err(Error::Secret),
            _ => return Err(Error::Unknown),
        }
        Self::of(Info {
            channels: u16::from_le_bytes([c0, c1]).into(),
            rate: u32::from_le_bytes([r0, r1, r2, r3]),
            depth: u16::from_le_bytes([d0, d1]).into(),
        })
    }

    /// Of a stream without that, as a Matroska has it, whose track says the same.
    ///
    /// # Errors
    /// If there is no such sound.
    pub fn of(info: Info) -> Result<Self, Error> {
        let is_known = (1..=CHANNELS).contains(&info.channels)
            && (8..=24).contains(&info.depth)
            && (1..=FASTEST).contains(&info.rate)
            && info.long() > 0;
        if is_known { Ok(Self { info, sound: Vec::new() }) } else { Err(Error::Unknown) }
    }

    /// What the file says of all its sound.
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// Makes the sound of a frame. The last one of a stream is shorter: how many samples each channel has is `long`, and if that is not told, as many as the
    /// frame has bits for. (That may be up to seven too many, all of them 0, where the stream ends in silence.) No frame needs another, so none has to be
    /// decoded before one that is to be heard.
    ///
    /// # Errors
    /// If there is no memory for it.
    pub fn frame(&mut self, bytes: &[u8], long: Option<u32>) -> Result<Frame<'_>, Error> {
        let most = self.info.long();
        let count = usize::try_from(long.unwrap_or(most).min(most)).unwrap_or(0);
        let all = count.saturating_mul(self.info.channels);
        if self.sound.len() < all {
            let more = all.wrapping_sub(self.sound.len());
            self.sound.try_reserve_exact(more).ok().ok_or(Error::OutOfMemory)?;
            self.sound.resize(all, 0);
        }
        let read = self.read(bytes, all, long.is_some());
        let samples = self.sound.get_mut(..read.unwrap_or(all)).unwrap_or_default();
        if read.is_none() {
            samples.fill(0);
        }
        let places = places(self.info.channels);
        Ok(Frame { places, samples, is_damaged: read.is_none() })
    }

    /// How many samples there are, of all channels. `None` if they are not what they were.
    fn read(&mut self, bytes: &[u8], all: usize, is_told: bool) -> Option<usize> {
        let (own, told) = bytes.split_last_chunk::<4>()?;
        if sum(own) != u32::from_le_bytes(*told) {
            return None;
        }
        let sound = self.sound.get_mut(..all)?;
        let mut bits = Bits::new(own);
        match self.info.channels {
            1 => make::<1>(&mut bits, self.info.depth, sound, is_told),
            2 => make::<2>(&mut bits, self.info.depth, sound, is_told),
            3 => make::<3>(&mut bits, self.info.depth, sound, is_told),
            4 => make::<4>(&mut bits, self.info.depth, sound, is_told),
            5 => make::<5>(&mut bits, self.info.depth, sound, is_told),
            6 => make::<6>(&mut bits, self.info.depth, sound, is_told),
            7 => make::<7>(&mut bits, self.info.depth, sound, is_told),
            _ => make::<8>(&mut bits, self.info.depth, sound, is_told),
        }
    }
}

fn make<const N: usize>(
    bits: &mut Bits<'_>,
    depth: u32,
    to: &mut [i32],
    is_told: bool,
) -> Option<usize> {
    let shifts = Shifts::new(depth.div_ceil(8));
    let up = 32u32.wrapping_sub(depth);
    let mut channels = [Channel::NEW; N];
    let mut count = 0usize;
    for to in to.as_chunks_mut::<N>().0 {
        // (What is left of the last byte is less than a sample of each channel, or nothing.)
        let is_last = !is_told && bits.left() < 8;
        if is_last && bits.left() < i64::try_from(N).unwrap_or(0) {
            break;
        }
        for (to, own) in to.iter_mut().zip(&mut channels) {
            *to = own.next(bits, shifts);
        }
        if bits.left() < 0 {
            // (Or it is less than the next ones would have, where it is loud.)
            if is_last {
                break;
            }
            return None;
        }
        // Each is told by how far the next one is above it, and the last by the mean of both.
        let mut others = to.iter_mut().rev();
        if let Some(last) = others.next() {
            let mut after = *last;
            let mut is_first = true;
            for own in others {
                if is_first {
                    after = after.wrapping_add(own.wrapping_div(2));
                    *last = after;
                    is_first = false;
                }
                after = after.wrapping_sub(*own);
                *own = after;
            }
        }
        // (More than there is room for is no sample of any file.)
        if !to.iter().all(|own| own.wrapping_shl(up).wrapping_shr(up) == *own) {
            return None;
        }
        count = count.wrapping_add(N);
    }
    Some(count)
}
