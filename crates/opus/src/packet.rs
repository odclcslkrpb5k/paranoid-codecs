//! What a packet is made of: its first byte, and the frames in it (RFC 6716, 3).

use std::ops::Range;

/// Samples a second that all sound is made with.
pub const RATE: u32 = 48_000;
/// Samples of 2.5 ms.
pub(crate) const SHORT: usize = 120;
/// Frames of a packet at the most: 120 ms of 2.5.
const FRAMES: usize = 48;
/// Samples of a packet at the most: 120 ms.
pub(crate) const LONGEST: usize = 5760;
/// Bytes of a frame at the most.
const BYTES: usize = 1275;

/// How a frame is made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Speech,
    /// Speech, and above 8 kHz music.
    Both,
    Music,
}

/// What the first byte says of all frames of a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Kind {
    pub(crate) mode: Mode,
    /// Samples of a frame.
    pub(crate) samples: usize,
    pub(crate) is_pair: bool,
    /// Thousands of samples a second of speech.
    pub(crate) speech: usize,
    /// How many bands of music there are.
    pub(crate) bands: usize,
}

impl Kind {
    pub(crate) fn new(first: u8) -> Self {
        let is_pair = first & 4 != 0;
        let length = usize::from((first >> 3) & 3);
        let times = |own: usize| own.wrapping_mul(SHORT);
        if first & 0x80 != 0 {
            let bands = match (first >> 5) & 3 {
                0 => 13,
                1 => 17,
                2 => 19,
                _ => 21,
            };
            let samples = times([1, 2, 4, 8].get(length).copied().unwrap_or(1));
            return Self { mode: Mode::Music, samples, is_pair, speech: 16, bands };
        }
        if first & 0x60 == 0x60 {
            let samples = times(if first & 8 != 0 { 8 } else { 4 });
            let bands = if first & 0x10 != 0 { 21 } else { 19 };
            return Self { mode: Mode::Both, samples, is_pair, speech: 16, bands };
        }
        let (speech, bands) = match (first >> 5) & 3 {
            0 => (8, 13),
            1 => (12, 17),
            _ => (16, 17),
        };
        let samples = times([4, 8, 16, 24].get(length).copied().unwrap_or(4));
        Self { mode: Mode::Speech, samples, is_pair, speech, bands }
    }
}

/// A packet's frames.
#[derive(Clone, Debug)]
pub(crate) struct Packet {
    pub(crate) kind: Kind,
    /// Where in the bytes each is.
    frames: [Range<usize>; FRAMES],
    count: usize,
    /// Bytes of the packet, with what fills it up.
    pub(crate) length: usize,
}

/// Bytes that are read one after another.
struct Bytes<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Bytes<'_> {
    fn next(&mut self) -> Option<usize> {
        let own = self.bytes.get(self.at).copied()?;
        self.at = self.at.saturating_add(1);
        Some(usize::from(own))
    }

    /// How long a frame is.
    fn size(&mut self) -> Option<usize> {
        let own = self.next()?;
        if own < 252 { Some(own) } else { Some(own.saturating_add(self.next()?.saturating_mul(4))) }
    }

    fn left(&self) -> usize {
        self.bytes.len().saturating_sub(self.at)
    }
}

impl Packet {
    /// The packet at the start of `bytes`, which are all its own unless it says itself how long it is.
    pub(crate) fn read(bytes: &[u8], says_length: bool) -> Option<Self> {
        let first = bytes.first().copied()?;
        let kind = Kind::new(first);
        let mut own = Bytes { bytes, at: 1 };
        let mut sizes = [0usize; FRAMES];
        let (mut count, mut filled) = (1usize, 0usize);
        let mut are_alike = true;
        match first & 3 {
            0 => {}
            1 => count = 2,
            2 => {
                count = 2;
                are_alike = false;
            }
            _ => {
                let how = own.next()?;
                count = how & 63;
                are_alike = how & 128 == 0;
                if count == 0 || count.saturating_mul(kind.samples) > LONGEST {
                    return None;
                }
                let mut is_filled = how & 64 != 0;
                while is_filled {
                    let more = own.next()?;
                    filled = filled.saturating_add(more.min(254));
                    is_filled = more == 255;
                }
            }
        }
        // (Of all but the last each has its size, if they are not alike.)
        let last = count.saturating_sub(1);
        let mut before = 0usize;
        if !are_alike {
            for size in sizes.iter_mut().take(last) {
                *size = own.size()?;
                before = before.saturating_add(*size);
            }
        }
        let each = if says_length {
            own.size()?
        } else {
            let left = own.left().checked_sub(filled)?;
            if are_alike {
                if left.checked_rem(count) != Some(0) {
                    return None;
                }
                left.checked_div(count)?
            } else {
                left.checked_sub(before)?
            }
        };
        if each > BYTES {
            return None;
        }
        if are_alike {
            sizes.fill(each);
        }
        *sizes.get_mut(last)? = each;
        let mut at = own.at;
        let frames = sizes.map(|size| {
            let from = at;
            at = at.saturating_add(size);
            from..at
        });
        let end = frames.get(last)?.end;
        let length = end.checked_add(filled).filter(|all| *all <= bytes.len())?;
        Some(Self { kind, frames, count, length })
    }

    /// Samples of all frames.
    pub(crate) fn samples(&self) -> usize {
        self.count.saturating_mul(self.kind.samples)
    }

    /// Where in the bytes each frame is.
    pub(crate) fn frames(&self) -> &[Range<usize>] {
        self.frames.get(..self.count).unwrap_or_default()
    }
}
