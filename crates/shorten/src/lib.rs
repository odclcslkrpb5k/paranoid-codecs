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
//! A decoder of Shorten sound (`.shn`), held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and every sample as it was.

mod bits;
mod channel;
mod head;

use bits::{Bits, Stop};
use channel::{Block, Channel, Way};
use head::Head;
use std::fmt;

/// Channels at the most, as `FFmpeg` has it.
const CHANNELS: usize = 8;
/// A channel's block that has not ended after this and 8 bytes a sample is none: a quarter of a megabyte. Real samples have two bytes at the most, but where
/// it was very quiet, a single loud one may have some thousands.
const ROOM: usize = 1 << 18;

/// Why there is no decoder, or no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// The file is of a kind that is not known.
    Unknown,
    /// These bytes are not enough: with more of the same it may be possible.
    Short,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
            Self::Short => "too few bytes to begin",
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
    /// Bits a sample: 8 or 16.
    pub depth: u32,
    /// How many samples each channel should have, if that is told. It may be wrong: the head of the file that this one was made of says it.
    pub samples: Option<u64>,
}

/// Some sound: that of a block, which nearly always has 256 samples of each channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    /// How many samples each channel has before this.
    pub time: u64,
    /// Where the speakers of its channels are, in the order in which they have samples.
    pub places: &'a [Place],
    /// Those of all channels for a time, and then those for the next: from -2^(depth - 1) on, and less than 2^(depth - 1).
    pub samples: &'a [i32],
}

/// What some bytes gave.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step<'a> {
    Sound(Frame<'a>),
    /// There is none in these bytes yet: more are wanted, from [`Decoder::at`] on.
    More,
    /// There is no more. It is whole if the file itself said that it ends; if not, it was cut off or damaged, and all that came before was right as far as
    /// can be known.
    End {
        is_whole: bool,
    },
}

/// Decodes a file, whose bytes it is given as they come. A copy of it is a place to go back to: it goes on from where it was made.
#[derive(Clone, Debug)]
pub struct Decoder {
    head: Head,
    channels: Vec<Channel>,
    sound: Vec<i32>,
    block: Block,
    /// Which channel's block comes next.
    next: usize,
    /// How many bits of the file were read; and how many samples each channel had.
    at: u64,
    time: u64,
    /// It has ended, and whether as it should.
    end: Option<bool>,
}

/// What comes next in a file.
enum Found {
    /// The last channel's block: there is sound.
    Sound,
    /// Something else.
    Other,
    End,
}

impl Decoder {
    /// Of a file's first bytes. Nearly always 100 are enough, and always 32,768.
    ///
    /// # Errors
    /// If there are too few bytes, or it is no such file.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let (head, at) = Head::read(head).map_err(|own| match own {
            Stop::Short => Error::Short,
            Stop::Wrong => Error::Unknown,
        })?;
        let count = head.info.channels;
        let mut channels = Vec::new();
        channels.try_reserve_exact(count).ok().ok_or(Error::OutOfMemory)?;
        for _ in 0..count {
            channels.push(Channel::new(&head)?);
        }
        let all = head.block.saturating_mul(count);
        let mut sound = Vec::new();
        sound.try_reserve_exact(all).ok().ok_or(Error::OutOfMemory)?;
        sound.resize(all, 0);
        let block = Block { version: head.version, long: head.block, up: 0 };
        let at = u64::try_from(at).unwrap_or(u64::MAX);
        Ok(Self { head, channels, sound, block, next: 0, at, time: 0, end: None })
    }

    /// What the file says of all its sound.
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.head.info
    }

    /// From which byte of the file on it wants the next ones.
    #[must_use]
    pub fn at(&self) -> u64 {
        self.at.wrapping_shr(3)
    }

    /// So many bytes are always enough for the next step, and nearly always some thousands are.
    #[must_use]
    pub fn most(&self) -> usize {
        self.head.block.saturating_mul(8).saturating_add(ROOM)
    }

    /// Makes the next sound out of the file's bytes from [`Decoder::at`] on, of which only as many are read as it takes: ask again, with what `at` says
    /// then, until more are wanted. `is_all` says that the file ends with these bytes.
    pub fn step(&mut self, bytes: &[u8], is_all: bool) -> Step<'_> {
        let mut rest = bytes;
        while self.end.is_none() {
            let begin = self.at();
            let own = rest.get(..self.most()).unwrap_or(rest);
            let [low, ..] = self.at.to_le_bytes();
            let mut bits = Bits::new(own, usize::from(low & 7));
            match self.read(&mut bits) {
                Ok(found) => {
                    let all = begin.wrapping_mul(8);
                    self.at = all.saturating_add(u64::try_from(bits.at()).unwrap_or(0));
                    match found {
                        Found::Sound => return self.sound(),
                        Found::Other => {
                            let read = bits.at().wrapping_shr(3);
                            rest = rest.get(read..).unwrap_or_default();
                        }
                        Found::End => self.end = Some(true),
                    }
                }
                Err(Stop::Short) if !is_all && own.len() < self.most() => return Step::More,
                Err(_) => self.end = Some(false),
            }
        }
        Step::End { is_whole: self.end == Some(true) }
    }

    /// The sound of a block that all channels have.
    fn sound(&mut self) -> Step<'_> {
        let time = self.time;
        self.time = time.saturating_add(u64::try_from(self.block.long).unwrap_or(0));
        self.next = 0;
        let count = self.channels.len();
        let samples = self.sound.get(..self.block.long.saturating_mul(count)).unwrap_or_default();
        Step::Sound(Frame { time, places: places(count), samples })
    }

    /// Reads what comes next. Nothing has changed if it is not all there.
    fn read(&mut self, bits: &mut Bits<'_>) -> Result<Found, Stop> {
        let way = match bits.number(2)? {
            0 => Way::Mean,
            1 => Way::One,
            2 => Way::Two,
            3 => Way::Three,
            7 => Way::Sum,
            8 => Way::Silent,
            4 => return Ok(Found::End),
            5 => {
                let low = usize::BITS.wrapping_sub(self.block.long.leading_zeros());
                let long = head::told(bits, self.head.version, low.saturating_sub(1))?;
                let long = usize::try_from(long).map_err(|_too_much| Stop::Wrong)?;
                // (All channels have as many samples.)
                if self.next > 0 || !(1..=self.head.block).contains(&long) {
                    return Err(Stop::Wrong);
                }
                self.block.long = long;
                return Ok(Found::Other);
            }
            6 => {
                self.block.up =
                    Some(bits.number(2)?).filter(|own| *own <= 32).ok_or(Stop::Wrong)?;
                return Ok(Found::Other);
            }
            // (Bytes of the first file that are no sound, as those after it.)
            9 => {
                for _ in 0..bits.number(5)? {
                    bits.number(8)?;
                }
                return Ok(Found::Other);
            }
            _ => return Err(Stop::Wrong),
        };
        let count = self.channels.len();
        let own = self.channels.get_mut(self.next).ok_or(Stop::Wrong)?;
        own.read(bits, self.block, way)?;
        own.go_on(self.block);
        let most = if self.head.info.depth == 8 { 0x7F } else { 0x7FFF };
        let to = self.sound.get_mut(self.next..).unwrap_or_default();
        own.hand(self.block, count, to, most);
        if self.head.is_swapped {
            for own in to.iter_mut().step_by(count.max(1)).take(self.block.long) {
                let [low, high, ..] = own.to_le_bytes();
                *own = i16::from_be_bytes([low, high]).into();
            }
        }
        own.keep(self.block);
        self.next = self.next.wrapping_add(1);
        Ok(if self.next < count { Found::Other } else { Found::Sound })
    }
}
