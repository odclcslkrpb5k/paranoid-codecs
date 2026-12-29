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
//! A decoder of Monkey's Audio (`.ape`), held to the Paranoid standard (docs/plan.md): no `unsafe`, no panics, and every sample as it was.

mod channel;
mod filter;
mod numbers;

use channel::Channel;
use filter::Way;
use numbers::{Coder, Size};
use std::fmt;

/// Channels at the most, as in the format's own program.
const CHANNELS: usize = 32;
/// The most samples that a frame has of each channel, in all versions of that program.
const LONGEST: u32 = 73_728 * 16;
/// So many of them are made at once, at the most.
const PIECE: u32 = 4096;
/// Files of versions before 3.93, of 2001, are made in other ways.
const OLDEST: u16 = 3930;

/// Why there is no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// What is said of the sound makes no sense, or it is of a kind that is not known.
    Unknown,
    /// It was made by a version of before 2001.
    Old,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
            Self::Old => "sound of a version that is too old",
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
    /// The version of the format, times a thousand.
    pub version: u16,
    /// How long it took to make it as small: 1000 to 5000.
    pub level: u16,
    pub channels: usize,
    /// Samples a second.
    pub rate: u32,
    /// Bits a sample: 8, 16, 24 or 32.
    pub depth: u32,
    /// Samples are numbers with a fraction.
    pub is_real: bool,
    /// How many samples each channel has in a frame, but for the last.
    pub long: u32,
}

/// Two bytes of a head.
fn two(own: &[u8], at: usize) -> Option<u16> {
    own.get(at..)?.first_chunk().map(|own| u16::from_le_bytes(*own))
}

fn four(own: &[u8], at: usize) -> Option<u32> {
    own.get(at..)?.first_chunk().map(|own| u32::from_le_bytes(*own))
}

impl Info {
    fn read(head: &[u8]) -> Option<Self> {
        if !head.starts_with(b"MAC ") && !head.starts_with(b"MACF") {
            return None;
        }
        let version = two(head, 4)?;
        if version < 3980 {
            let level = two(head, 6)?;
            let flags = two(head, 8)?;
            return Some(Self {
                version,
                level,
                channels: two(head, 10)?.into(),
                rate: four(head, 12)?,
                depth: match flags & 9 {
                    0 => 16,
                    8 => 24,
                    _ => 8,
                },
                is_real: false,
                // (Before 3.95 they were shorter still.)
                long: if version < 3950 { 73_728 } else { 73_728 * 4 },
            });
        }
        let own = head.get(usize::try_from(four(head, 8)?).ok()?..)?;
        let flags = two(own, 2)?;
        Some(Self {
            version,
            level: two(own, 0)?,
            long: four(own, 4)?,
            depth: two(own, 16)?.into(),
            channels: two(own, 18)?.into(),
            rate: four(own, 20)?,
            is_real: flags & 1 << 12 > 0,
        })
    }

    fn is_known(&self) -> bool {
        (1..=CHANNELS).contains(&self.channels)
            && matches!(self.depth, 8 | 16 | 24 | 32)
            && (!self.is_real || self.depth == 32)
            && (1..=LONGEST).contains(&self.long)
            && self.rate > 0
            // (Those of more than 24 bits, or two channels, came later than that.)
            && (self.version >= 3950 || self.channels <= 2)
    }
}

/// Samples: those of all channels for a time, and then those for the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Samples<'a> {
    /// From -2^([`Info::depth`] - 1) on, and less than 2^([`Info::depth`] - 1).
    Whole(&'a [i32]),
    Real(&'a [f32]),
}

/// A part of the sound of a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece<'a> {
    /// Where the speakers of its channels are, in the order in which they have samples. Of more than eight channels that is not known, and there are none.
    pub places: &'a [Place],
    pub samples: Samples<'a>,
    /// The frame is not what it was. This part of it is silent, and so are those that follow. What came before may be right or not: only the end of a frame
    /// tells.
    pub is_damaged: bool,
}

/// How the numbers of a file of 24 bits are to be counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Known {
    Way(Way),
    /// Not yet, and it did not matter.
    Not,
    /// Of this frame only, whose end does not tell it.
    Guess(Way),
}

/// What a frame says before its numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Silent,
    /// Both channels are the same.
    Twin,
    Usual,
}

/// Where in a frame its sound is made.
#[derive(Clone, Copy, Debug)]
struct Point {
    coder: Coder,
    kind: Kind,
    /// The sum that it should have, and that of what was made.
    told: u32,
    sum: u32,
    left: u32,
    /// The first channel's last sample.
    last: i32,
}

impl Point {
    /// The sum is what it should be, if this is the end.
    fn is_right(self) -> bool {
        self.left > 0 || (!self.sum).wrapping_shr(1) == self.told
    }
}

/// Decodes frames, as a file has them, in pieces.
#[derive(Clone, Debug)]
pub struct Decoder {
    info: Info,
    known: Known,
    channels: Vec<Channel>,
    sizes: [Size; CHANNELS],
    /// `None` before the first piece of a frame.
    place: Option<Point>,
    long: u32,
    done: u32,
    is_damaged: bool,
    whole: Vec<i32>,
    real: Vec<f32>,
}

/// What each byte does to a checksum of 32 bits, as in ZIP and PNG.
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

/// The sum, after a sample more, as WAV files have it.
#[inline]
fn add(sum: u32, own: i32, depth: u32) -> u32 {
    let own = if depth == 8 { own.wrapping_add(128) } else { own };
    let bytes = usize::try_from(depth.wrapping_div(8)).unwrap_or(0);
    own.to_le_bytes().iter().take(bytes).fold(sum, |sum, own| {
        let [first, ..] = sum.to_le_bytes();
        let step = SUMS.get(usize::from(first ^ own)).copied().unwrap_or(0);
        sum.wrapping_shr(8) ^ step
    })
}

/// A sample with a fraction, that was moved so that it is small where it is.
fn real(own: i32) -> f32 {
    let own = own.cast_unsigned() ^ 0x3C00_0000;
    f32::from_bits(if own >> 31 == 1 { !own | 1 << 31 } else { own })
}

/// Two channels that were told by their mean and by how far the second is above the first.
#[inline]
fn apart(both: &mut [i32]) {
    if let [first, second] = both {
        *first = first.wrapping_sub(second.wrapping_div(2));
        *second = second.wrapping_add(*first);
    }
}

fn reserve<T: Copy + Default>(own: &mut Vec<T>, count: usize) -> Result<(), Error> {
    let more = count.saturating_sub(own.len());
    own.try_reserve_exact(more).map_err(|_unavailable| Error::OutOfMemory)?;
    own.resize(count.max(own.len()), T::default());
    Ok(())
}

impl Decoder {
    /// Of a file that begins with this, up to its table of frames: that is less than 100 bytes. (`paranoid-film` gives it as a track's setup.)
    ///
    /// # Errors
    /// If it is of a kind that is not known, or there is no memory.
    pub fn new(head: &[u8]) -> Result<Self, Error> {
        let info = Info::read(head).ok_or(Error::Unknown)?;
        if info.version < OLDEST {
            return Err(Error::Old);
        }
        if !info.is_known() {
            return Err(Error::Unknown);
        }
        let mut channels = Vec::new();
        channels.try_reserve_exact(info.channels).map_err(|_unavailable| Error::OutOfMemory)?;
        for _ in 0..info.channels {
            channels.push(Channel::new(info.version, info.level, info.depth == 32)?);
        }
        let known = match info.depth {
            24 => Known::Not,
            32 => Known::Way(Way::Wide),
            _ => Known::Way(Way::Narrow),
        };
        Ok(Self {
            info,
            known,
            channels,
            sizes: [Size::NEW; CHANNELS],
            place: None,
            long: 0,
            done: 0,
            is_damaged: false,
            whole: Vec::new(),
            real: Vec::new(),
        })
    }

    /// What the file says of all its sound.
    #[must_use]
    pub fn info(&self) -> &Info {
        &self.info
    }

    /// From here on a frame is decoded that has so many samples of each channel: [`Info::long`], or fewer if it is the last. No frame needs another. One that
    /// was not decoded to its end is left.
    pub fn begin(&mut self, long: u32) {
        self.long = long.min(self.info.long);
        (self.place, self.done, self.is_damaged) = (None, 0, false);
        if matches!(self.known, Known::Guess(_)) {
            self.known = Known::Not;
        }
    }

    /// Makes the next piece of the frame, of up to 4,096 samples of each channel, or says that there are no more. `bytes` are always all of the frame, from
    /// its first on (which may be within a group of four of the file, that are stored with the last first: `paranoid-film` puts them right); some more that
    /// follow it do no harm.
    ///
    /// # Errors
    /// If there is no memory for it.
    pub fn next(&mut self, bytes: &[u8]) -> Result<Option<Piece<'_>>, Error> {
        let count = self.long.saturating_sub(self.done).min(PIECE);
        if count == 0 {
            return Ok(None);
        }
        let all = usize::try_from(count).unwrap_or(0).saturating_mul(self.info.channels);
        reserve(&mut self.whole, all)?;
        if self.info.is_real {
            reserve(&mut self.real, all)?;
        }
        if !self.is_damaged {
            self.is_damaged = !self.piece(bytes, count);
        }
        self.done = self.done.saturating_add(count);
        let whole = self.whole.get_mut(..all).unwrap_or_default();
        if self.is_damaged {
            whole.fill(0);
        }
        let samples = if self.info.is_real {
            let own = self.real.get_mut(..all).unwrap_or_default();
            for (to, own) in own.iter_mut().zip(&*whole) {
                *to = if self.is_damaged { 0.0 } else { real(*own) };
            }
            Samples::Real(own)
        } else {
            Samples::Whole(whole)
        };
        let places = places(self.info.channels);
        Ok(Some(Piece { places, samples, is_damaged: self.is_damaged }))
    }

    /// Whether so many samples were made, and are right as far as that can be told.
    fn piece(&mut self, bytes: &[u8], count: u32) -> bool {
        let place = self.place.take().or_else(|| self.first(bytes));
        let Some(place) = place else { return false };
        let (way, is_known) = match self.known {
            Known::Way(way) | Known::Guess(way) => (way, true),
            Known::Not => (Way::Narrow, false),
        };
        let made = self.make(bytes, place, count, way);
        self.place = match made {
            Some((place, is_apart)) if is_known || !is_apart => Some(place),
            _ if is_known => None,
            // The two ways do not lead to the same from here on.
            _ => {
                let up_to = self.done.saturating_add(count);
                let way = self.which(bytes);
                self.run(bytes, up_to, way).ok()
            }
        };
        self.place.is_some_and(Point::is_right)
    }

    /// Which way of 24 bits it is: that is right whose sum is, which only the end of the frame tells. This is done once in a file. Where neither is, it is
    /// taken that goes further, for this frame.
    fn which(&mut self, bytes: &[u8]) -> Way {
        let mut far = [0; 2];
        for (way, far) in [Way::Narrow, Way::Between].into_iter().zip(&mut far) {
            match self.run(bytes, self.long, way) {
                Ok(own) if own.is_right() => {
                    self.known = Known::Way(way);
                    return way;
                }
                Ok(_) => *far = self.long,
                Err(done) => *far = done,
            }
        }
        let way = if far[1] > far[0] { Way::Between } else { Way::Narrow };
        self.known = Known::Guess(way);
        way
    }

    /// Makes a frame from its beginning up to there, and keeps the last piece. If that is not possible, it says how far it came.
    fn run(&mut self, bytes: &[u8], up_to: u32, way: Way) -> Result<Point, u32> {
        let mut place = self.first(bytes).ok_or(0u32)?;
        let mut done = 0u32;
        while done < up_to {
            let count = up_to.saturating_sub(done).min(PIECE);
            (place, _) = self.make(bytes, place, count, way).ok_or(done)?;
            done = done.saturating_add(count);
        }
        Ok(place)
    }

    /// Reads what a frame says before its numbers.
    fn first(&mut self, bytes: &[u8]) -> Option<Point> {
        let (told, rest) = bytes.split_first_chunk::<4>()?;
        let told = u32::from_be_bytes(*told);
        let (said, at) = if told >> 31 == 1 {
            // (There is a byte of no use before the numbers.)
            (u32::from_be_bytes(*rest.first_chunk()?), 9)
        } else {
            (0, 5)
        };
        let kind = match (self.info.channels, said) {
            (1, said) if said & 1 == 1 => Kind::Silent,
            (2, said) if said & 3 == 3 => Kind::Silent,
            (2, said) if said & 4 == 4 => Kind::Twin,
            _ => Kind::Usual,
        };
        for own in &mut self.channels {
            own.clear();
        }
        self.sizes = [Size::NEW; CHANNELS];
        Some(Point {
            coder: Coder::new(bytes, at, self.info.version >= 3990),
            kind,
            told: told & !(1 << 31),
            sum: u32::MAX,
            left: self.long,
            last: 0,
        })
    }

    /// Makes so many samples, and says whether another way would have made others. `None` if they are not what they were.
    fn make(
        &mut self,
        bytes: &[u8],
        mut place: Point,
        count: u32,
        way: Way,
    ) -> Option<(Point, bool)> {
        let depth = self.info.depth;
        let up = 32u32.wrapping_sub(depth);
        let is_new = self.info.version >= 3950;
        let mut is_apart = false;
        let mut done = 0u32;
        for to in self.whole.chunks_exact_mut(self.info.channels.max(1)) {
            if done == count {
                break;
            }
            done = done.wrapping_add(1);
            match (place.kind, &mut *to, self.channels.as_mut_slice(), &mut self.sizes) {
                (Kind::Silent, to, ..) => to.fill(0),
                (Kind::Twin, [first, second], [own, _], [size, ..]) => {
                    let number = place.coder.next(bytes, size).ok()?;
                    let (made, other) = own.next(number, 0, way);
                    is_apart |= other;
                    (*first, *second) = (made, 0);
                }
                (_, [first, second], [one, two], [size, size_two, ..]) if is_new => {
                    let number_two = place.coder.next(bytes, size_two).ok()?;
                    let number = place.coder.next(bytes, size).ok()?;
                    let (made, other) = two.next(number_two, place.last, way);
                    *second = made;
                    let (made, other_one) = one.next(number, made, way);
                    *first = made;
                    place.last = made;
                    is_apart |= other | other_one;
                }
                (_, to, channels, sizes) => {
                    for ((to, own), size) in to.iter_mut().zip(channels).zip(sizes) {
                        let number = place.coder.next(bytes, size).ok()?;
                        let (made, other) = own.next(number, 0, way);
                        *to = made;
                        is_apart |= other;
                    }
                }
            }
            pairs(to, depth);
            for own in &*to {
                // (More than there is room for is no sample of any file.)
                if own.wrapping_shl(up).wrapping_shr(up) != *own {
                    return None;
                }
                place.sum = add(place.sum, *own, depth);
            }
        }
        place.left = place.left.saturating_sub(count);
        Some((place, is_apart))
    }
}

/// Two channels go together, and of more than two some do.
fn pairs(all: &mut [i32], depth: u32) {
    let count = all.len();
    let are_told = count == 2 || matches!(depth, 16 | 24) && (count == 4 || count > 5);
    if !are_told {
        return;
    }
    for (both, number) in all.as_chunks_mut::<2>().0.iter_mut().zip(0u32..4) {
        // (The second pair of six or more is the middle, and low sounds.)
        if count == 4 || number != 1 {
            apart(both);
        }
    }
}
