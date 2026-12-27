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
//! A decoder of Apple Lossless sound (ALAC), as of music in MP4 files and of films, held to the Paranoid standard (docs/plan.md): no `unsafe`, no
//! panics, and every sample as it was.
//!
//! What the format is stands nowhere but in Apple's own program, <https://github.com/macosforge/alac>: names in parentheses are those of its parts.

mod bits;
mod parts;

use bits::Bits;
use parts::{Guess, ORDER, Pace};
use std::fmt;

/// Channels at the most.
const CHANNELS: usize = 8;
/// The most samples of each channel in a frame. (Nearly all have 4,096: Apple's program makes no others by itself.)
const LONGEST: u32 = 1 << 16;

/// Why there is no decoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// What is said of the sound is not what it was, or it is of a kind that is not known.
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
    /// Between the left one and the center.
    NearLeft,
    NearRight,
    BackCenter,
}

/// Where the speakers of so many channels are, and at which of these places each is that a frame has, in its order (`ALACChannelLayoutTag`).
fn places(count: usize) -> (&'static [Place], &'static [usize]) {
    use Place::{BackCenter, BackLeft, BackRight, Center, Left, Low, NearLeft, NearRight, Right};
    match count {
        1 => (&[Center], &[0]),
        2 => (&[Left, Right], &[0, 1]),
        3 => (&[Left, Right, Center], &[2, 0, 1]),
        4 => (&[Left, Right, Center, BackCenter], &[2, 0, 1, 3]),
        5 => (&[Left, Right, Center, BackLeft, BackRight], &[2, 0, 1, 3, 4]),
        6 => (&[Left, Right, Center, Low, BackLeft, BackRight], &[2, 0, 1, 4, 5, 3]),
        7 => (&[Left, Right, Center, Low, BackLeft, BackRight, BackCenter], &[2, 0, 1, 4, 5, 6, 3]),
        8 => (
            &[Left, Right, Center, Low, BackLeft, BackRight, NearLeft, NearRight],
            &[2, 6, 7, 0, 1, 4, 5, 3],
        ),
        _ => (&[], &[]),
    }
}

/// What a file says of all its sound (`ALACSpecificConfig`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    /// Samples of each channel in a frame, but for the last one.
    pub long: u32,
    /// Samples a second.
    pub rate: u32,
    pub channels: usize,
    /// Bits a sample.
    pub depth: u32,
    pace: Pace,
}

impl Info {
    /// Of what is in the `alac` box of an MP4 with its version before it, or without that as Matroska has it; or in boxes, as older files do.
    fn read(own: &[u8]) -> Option<Self> {
        /// How long it is, and a box's head.
        const LONG: usize = 24;
        const HEAD: usize = 12;
        let mut own = own;
        for name in [b"frma", b"alac"] {
            if own.get(4..8) == Some(name) {
                own = own.get(HEAD..)?;
            }
        }
        // (Of what has a version before it, that is 0, as no frame's length is.)
        if own.len() >= LONG.wrapping_add(4) {
            own = own.strip_prefix(&[0; 4]).unwrap_or(own);
        }
        let [l0, l1, l2, l3, version, depth, follow, start, low, channels, _, _, own @ ..] =
            own.first_chunk::<LONG>()?;
        let [_, _, _, _, _, _, _, _, r0, r1, r2, r3] = *own;
        let own = Self {
            long: u32::from_be_bytes([*l0, *l1, *l2, *l3]),
            rate: u32::from_be_bytes([r0, r1, r2, r3]),
            channels: usize::from(*channels),
            depth: u32::from(*depth),
            pace: Pace { follow: (*follow).into(), start: (*start).into(), low: (*low).into() },
        };
        let is_known = *version == 0
            && (1..=LONGEST).contains(&own.long)
            && (1..=CHANNELS).contains(&own.channels)
            && [16, 20, 24, 32].contains(&own.depth)
            && own.pace.low <= 16;
        is_known.then_some(own)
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
    /// The samples of a pair of channels, or of one.
    own: [Vec<i32>; 2],
    sound: Vec<i32>,
}

fn grow<T: Clone + Default>(to: &mut Vec<T>, count: usize) -> Result<(), Error> {
    if to.len() < count {
        to.try_reserve_exact(count.wrapping_sub(to.len())).ok().ok_or(Error::OutOfMemory)?;
        to.resize(count, T::default());
    }
    Ok(())
}

/// What a part of a frame begins with.
struct Head {
    count: usize,
    /// Bits of each sample that are stored by themselves.
    low: u32,
    is_plain: bool,
}

impl Head {
    fn read(bits: &mut Bits<'_>, most: usize) -> Option<Self> {
        // (Which channels it is, that hangs on nothing; and then 12 bits that are 0.)
        bits.get(4);
        if bits.get(12) != 0 {
            return None;
        }
        let is_short = bits.flag();
        let low = bits.get(2).wrapping_mul(8);
        let is_plain = bits.flag();
        let count = if is_short { usize::try_from(bits.get(32)).ok()? } else { most };
        (low <= 16 && count <= most).then_some(Self { count, low, is_plain })
    }
}

impl Decoder {
    /// Of a stream as its file describes it: with what is in the `alac` box of an MP4, or what Matroska has for it.
    ///
    /// # Errors
    /// If that is not what it was, or there is no memory.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let info = Info::read(head).ok_or(Error::Unknown)?;
        let mut own = Self { info, own: [Vec::new(), Vec::new()], sound: Vec::new() };
        let long = usize::try_from(info.long).ok().ok_or(Error::Unknown)?;
        grow(&mut own.own[0], long)?;
        if info.channels > 1 {
            grow(&mut own.own[1], long)?;
        }
        grow(&mut own.sound, long.saturating_mul(info.channels))?;
        Ok(own)
    }

    /// What the file says of all its sound.
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// Makes the sound of a frame. (No frame needs another, so none has to be decoded before one that is to be heard.)
    pub fn frame(&mut self, bytes: &[u8]) -> Frame<'_> {
        let count = self.read(bytes);
        let is_damaged = count.is_none();
        let count = count.unwrap_or(usize::try_from(self.info.long).unwrap_or(0));
        let all = count.saturating_mul(self.info.channels);
        let samples = self.sound.get_mut(..all).unwrap_or_default();
        if is_damaged {
            samples.fill(0);
        }
        Frame { places: places(self.info.channels).0, samples, is_damaged }
    }

    /// Reads all channels; how many samples each has. `None` if anything is not what it was.
    fn read(&mut self, bytes: &[u8]) -> Option<usize> {
        let mut bits = Bits::new(bytes);
        let places = places(self.info.channels).1;
        let mut count = None;
        let mut channel = 0usize;
        while channel < places.len() {
            // (`ID_SCE` and so on)
            match bits.get(3) {
                own @ (0 | 1 | 3) => {
                    let pair = own == 1;
                    let to = match places.get(channel..) {
                        Some([one, two, ..]) if pair => [*one, *two],
                        Some([one, ..]) if !pair => [*one, *one],
                        _ => return None,
                    };
                    channel = channel.wrapping_add(if pair { 2 } else { 1 });
                    let own = self.part(&mut bits, pair, to)?;
                    // (All are as long.)
                    if count.is_some_and(|count| count != own) {
                        return None;
                    }
                    count = Some(own);
                }
                // Something else that is stored beside it, and something to fill it up.
                4 => {
                    bits.get(4);
                    let is_whole = bits.flag();
                    let own = bits.get(8);
                    let own = if own == 255 { own.wrapping_add(bits.get(8)) } else { own };
                    if is_whole {
                        bits.align();
                    }
                    bits.skip(usize::try_from(own).unwrap_or(0).wrapping_mul(8));
                }
                6 => {
                    let own = bits.get(4);
                    let more = if own == 15 { bits.get(8).wrapping_add(14) } else { own };
                    bits.skip(usize::try_from(more).unwrap_or(0).wrapping_mul(8));
                }
                _ => return None,
            }
            if bits.is_over() {
                return None;
            }
        }
        count
    }

    /// One channel, or two, that go to these places of each time's samples; how many each has.
    fn part(&mut self, bits: &mut Bits<'_>, pair: bool, to: [usize; 2]) -> Option<usize> {
        let head = Head::read(bits, usize::try_from(self.info.long).ok()?)?;
        self.fill(bits, &head, if pair { 2 } else { 1 }, to).map(|()| head.count)
    }

    fn fill(
        &mut self,
        bits: &mut Bits<'_>,
        head: &Head,
        channels: usize,
        to: [usize; 2],
    ) -> Option<()> {
        let depth = self.info.depth;
        let [one, two] = &mut self.own;
        let one = one.get_mut(..head.count)?;
        let two = two.get_mut(..if channels > 1 { head.count } else { 0 })?;
        let slots = self.sound.chunks_exact_mut(self.info.channels.max(1));
        if head.is_plain {
            for slots in slots.take(head.count) {
                for at in to.iter().take(channels) {
                    *slots.get_mut(*at)? = bits.signed(depth);
                }
            }
            return (!bits.is_over()).then_some(());
        }
        // (Two channels may be a sum and a difference, that have a bit more.)
        let depth = depth.checked_sub(head.low)?.checked_add(u32::from(channels > 1))?;
        if !(1..=32).contains(&depth) {
            return None;
        }
        let shift = bits.get(8);
        let part = bits.signed(8);
        let mut guesses = [Guess::default(); 2];
        let mut paces = [self.info.pace; 2];
        for (guess, pace) in guesses.iter_mut().zip(&mut paces).take(channels) {
            guess.is_twice = bits.get(4) > 0;
            guess.shift = bits.get(4);
            pace.follow = pace.follow.wrapping_mul(bits.get(3)) >> 2;
            guess.order = usize::try_from(bits.get(5)).ok()?;
            for slot in guess.by.iter_mut().rev().take(guess.order) {
                *slot = i16::try_from(bits.signed(16)).unwrap_or(0);
            }
        }
        let mut lows = bits.clone();
        let low = usize::try_from(head.low).ok()?;
        bits.skip(head.count.checked_mul(channels)?.checked_mul(low)?);
        for ((own, guess), pace) in [&mut *one, &mut *two].into_iter().zip(&guesses).zip(paces) {
            parts::read(bits, pace, depth, own)?;
            parts::guess(guess, depth, own);
        }
        if part != 0 {
            for (one, two) in one.iter_mut().zip(two.iter_mut()) {
                let more = part.wrapping_mul(*two).wrapping_shr(shift);
                *one = one.wrapping_add(*two).wrapping_sub(more);
                *two = one.wrapping_sub(*two);
            }
        }
        // (What is damaged could have more bits than there are.)
        let up = 32u32.saturating_sub(self.info.depth);
        let cut = |own: i32| own.wrapping_shl(up).wrapping_shr(up);
        let channels = to.into_iter().zip([one, two]).take(channels);
        if head.low == 0 {
            let every = self.info.channels.max(1);
            for (at, own) in channels {
                for (to, own) in self.sound.iter_mut().skip(at).step_by(every).zip(own) {
                    *to = cut(*own);
                }
            }
            return Some(());
        }
        let mut pairs = channels;
        let (first, second) = (pairs.next()?, pairs.next());
        let mut second = second.map(|(at, own)| (at, own.iter()));
        let mut lowest = |own: i32| {
            let low = lows.get(head.low).cast_signed();
            cut(own.wrapping_shl(head.low) | low)
        };
        for (slots, own) in slots.zip(first.1.iter()) {
            *slots.get_mut(first.0)? = lowest(*own);
            if let Some((at, own)) = &mut second {
                *slots.get_mut(*at)? = lowest(*own.next()?);
            }
        }
        Some(())
    }
}

/// (So that all of a prediction's numbers have a place.)
const _: () = assert!(ORDER > 31);
