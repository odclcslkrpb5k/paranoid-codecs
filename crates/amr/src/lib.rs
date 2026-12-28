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
//! Sound of mobile telephones (AMR, 3GPP TS 26.090 and 26.190), as .amr, 3GP and MP4 files have it: narrow, of 8000 samples a second, and wide,
//! of 16000. Held to the Paranoid standard (docs/plan.md): no `unsafe` and no panics.
//!
//! The standards say each step on whole numbers of 16 and 32 bits, so there is one right result. A frame is 20 ms. It tells what a voice sounds
//! like (its throat, as a filter), and for each quarter how far back the last sound is taken from, how much of it, and a few pulses that are
//! added. While nobody speaks, a sender tells of the noise only now and then, and a receiver makes it.

mod narrow;
mod narrow_numbers;
mod ops;
mod still;
mod wide;
mod wide_above;
mod wide_numbers;
mod wide_pulses;
mod wide_still;

use narrow::Narrow;
use std::fmt;
use wide::Wide;

/// Frames that a decoder must be given before those that are to be heard, where it does not begin at the start: 160 ms. Sound is made from what
/// came before, so that it is never quite the same, but of real speech the difference is mostly 30 dB below it by then, and becomes less.
pub const LEAD: u32 = 8;

/// The most frames of one packet: a minute of sound. (A frame that says that there is nothing is one byte, and 640 of sound.)
pub const MOST: usize = 3000;
/// Bytes of a frame after the first, by its kind, in narrow AMR (RFC 4867, and TS 26.101): eight modes, noise, and three that other telephones have
/// for noise. Those that are not known have none here.
const NARROW: [Option<usize>; 16] = [
    Some(12),
    Some(13),
    Some(15),
    Some(17),
    Some(19),
    Some(20),
    Some(26),
    Some(31),
    Some(5),
    Some(6),
    Some(5),
    Some(5),
    None,
    None,
    None,
    Some(0),
];
/// The same in wide AMR (TS 26.201): nine modes, noise, one that is lost, and nothing.
const WIDE: [Option<usize>; 16] = [
    Some(17),
    Some(23),
    Some(32),
    Some(36),
    Some(40),
    Some(46),
    Some(50),
    Some(58),
    Some(60),
    Some(5),
    None,
    None,
    None,
    None,
    Some(0),
    Some(0),
];
/// The kind of a frame of wide AMR that was lost on its way.
const LOST: usize = 14;

/// Why there is no decoder, or no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// It is of a kind that is not known.
    Unknown,
    /// A packet has more than [`MOST`] frames.
    TooLong,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OutOfMemory => "no memory for the sound",
            Self::Unknown => "sound of a kind that is not known",
            Self::TooLong => "more sound at once than a minute",
        })
    }
}

impl std::error::Error for Error {}

/// What a frame is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Speech.
    Good,
    /// Speech that a sender knows to be damaged.
    Bad,
    /// Nobody speaks from here on.
    First,
    /// How the noise is while nobody speaks.
    Update,
    /// The same, damaged.
    Damaged,
    /// Nothing was sent.
    Nothing,
    /// Something was sent, and it is lost.
    Lost,
}

/// Reads packets of whole frames, each with the byte before it that says what it is.
#[derive(Clone, Debug)]
pub struct Decoder {
    voice: Voice,
    own: Vec<i16>,
}

/// What one frame leaves for the next.
#[derive(Clone, Debug)]
enum Voice {
    Narrow(Narrow),
    Wide(Wide),
}

/// The sound of a packet, of one channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub samples: &'a [i16],
    /// A frame was not whole, or its sender says that it is damaged: its sound is made from what came before.
    pub is_damaged: bool,
}

/// One frame of a packet.
struct Own<'a> {
    kind: Kind,
    mode: Option<usize>,
    data: &'a [u8],
}

impl Voice {
    fn is_wide(&self) -> bool {
        matches!(self, Self::Wide(_))
    }

    /// The bytes of a frame, by its first. None: it is of a kind that is not known.
    fn long(&self, head: u8) -> Option<usize> {
        let all = if self.is_wide() { &WIDE } else { &NARROW };
        all.get(usize::from(kind_of(head))).copied().flatten()
    }

    /// What a frame is. (A mode that it does not tell is the last.)
    fn read<'a>(&self, head: u8, data: &'a [u8]) -> Own<'a> {
        let kind = usize::from(kind_of(head));
        let is_good = head & 4 != 0;
        let last = data.get(4).copied().unwrap_or(0);
        let noise = match (is_good, last & 0x10 != 0) {
            (false, _) => Kind::Damaged,
            (true, true) => Kind::Update,
            (true, false) => Kind::First,
        };
        let speech = if is_good { Kind::Good } else { Kind::Bad };
        let (kind, mode) = match (self.is_wide(), kind) {
            (false, 0..=7) | (true, 0..=8) => (speech, Some(kind)),
            // (The mode that comes next: its three bits have the lowest first.)
            (false, 8) => (noise, Some(usize::from((last & 0x0E).reverse_bits() >> 4))),
            (true, 9) => (noise, None),
            (true, LOST) => (Kind::Lost, None),
            _ => (Kind::Nothing, None),
        };
        Own { kind, mode, data }
    }

    /// Adds the sound of a frame.
    fn frame(&mut self, own: &Own<'_>, to: &mut Vec<i16>) {
        match self {
            Self::Narrow(voice) => {
                to.extend_from_slice(&voice.frame(own.kind, own.mode, own.data));
            }
            Self::Wide(voice) => to.extend_from_slice(&voice.frame(own.kind, own.mode, own.data)),
        }
    }
}

/// The kind of a frame, as its first byte says it.
fn kind_of(head: u8) -> u8 {
    head.wrapping_shr(3) & 15
}

impl Decoder {
    /// By the name a film has for its sound: `samr` (narrow) or `sawb` (wide).
    ///
    /// # Errors
    /// [`Error::Unknown`].
    pub fn new(codec: [u8; 4]) -> Result<Self, Error> {
        let voice = match &codec {
            b"samr" => Voice::Narrow(Narrow::NEW),
            b"sawb" => Voice::Wide(Wide::NEW),
            _ => return Err(Error::Unknown),
        };
        Ok(Self { voice, own: Vec::new() })
    }

    /// Samples of a second, whatever a file says.
    #[must_use]
    pub fn rate(&self) -> u32 {
        if self.voice.is_wide() { 16000 } else { 8000 }
    }

    /// Samples of a frame: 20 ms.
    #[must_use]
    pub fn samples(&self) -> usize {
        if self.voice.is_wide() { wide::HEARD } else { narrow::FRAME }
    }

    /// How many bytes a frame has, by its first: that one, and those after it. None where that is not known. (For those that read a file of nothing
    /// but frames.)
    #[must_use]
    pub fn long(&self, first: u8) -> Option<usize> {
        self.voice.long(first).map(|own| own.saturating_add(1))
    }

    /// Forgets all sound that came before, for what comes after a jump.
    pub fn reset(&mut self) {
        self.voice = match self.voice {
            Voice::Narrow(_) => Voice::Narrow(Narrow::NEW),
            Voice::Wide(_) => Voice::Wide(Wide::NEW),
        };
    }

    /// The sound of a packet: [`Self::samples`] of each frame.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`]; [`Error::TooLong`].
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        self.own.clear();
        let long = self.samples();
        let mut is_damaged = false;
        let mut rest = packet;
        let mut left = MOST;
        while let Some((head, after)) = rest.split_first() {
            left = left.checked_sub(1).ok_or(Error::TooLong)?;
            let data = self.voice.long(*head).and_then(|long| after.split_at_checked(long));
            // (Where a frame is not whole, or it is not known how long it is, there is no more to read.)
            let lost = Own { kind: Kind::Lost, mode: None, data: &[] };
            let (own, next) = match data {
                Some((data, next)) => (self.voice.read(*head, data), next),
                None => (lost, &[][..]),
            };
            is_damaged |= matches!(own.kind, Kind::Bad | Kind::Damaged | Kind::Lost);
            self.own.try_reserve(long).map_err(|_e| Error::OutOfMemory)?;
            self.voice.frame(&own, &mut self.own);
            rest = next;
        }
        Ok(Frame { samples: &self.own, is_damaged })
    }
}
