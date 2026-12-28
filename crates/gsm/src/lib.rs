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
//! Sound of the first digital telephones (GSM full rate, ETSI EN 300 961, once called 06.10), as WAV, AVI and `QuickTime` files have it. Held to the
//! Paranoid standard (docs/plan.md): no `unsafe` and no panics.
//!
//! The standard says each step on whole numbers of 16 bits, so there is one right result. What a voice sounds like (its throat, as eight
//! numbers) is told every 20 ms; every 5 ms, how far back the last sound is taken from, how much of it, and 13 pulses that are added.

use std::fmt;

/// Samples of a frame, 20 ms of 8000 a second.
pub const SAMPLES: usize = 160;
/// Samples of each of the four parts of a frame.
const PART: usize = 40;
/// How far back sound can be taken from.
const PAST: usize = 120;
/// The nearest place it can be taken from.
const NEAREST: usize = 40;
/// Bytes of a frame of its own: four bits that are always the same, and 260.
const PLAIN: usize = 33;
/// Bytes of two frames as Microsoft packs them, the lowest bits first.
const PACKED: usize = 65;
/// What a frame of its own begins with.
const MARK: u32 = 0xD;
/// How many bits each of the eight numbers of the throat has (table 1.1).
const BITS: [u32; 8] = [6, 6, 5, 5, 4, 4, 3, 3];
/// The least each stands for (table 4.1, MIC).
const LEAST: [i16; 8] = [-32, -32, -16, -16, -8, -8, -4, -4];
/// What is taken off each (table 4.1, B), twice.
const OFF: [i16; 8] = [0, 0, 2048, -2560, 94, -1792, -341, -1144];
/// What each is multiplied with then: one by A, of 2^15 (table 4.2, INVA).
const BY: [i16; 8] = [13107, 13107, 13107, 13107, 19223, 17476, 31454, 29708];
/// How much of the earlier sound is taken, of 2^15 (table 4.3b, QLB).
const SHARES: [i16; 4] = [3277, 11469, 21299, 32767];
/// The sizes of pulses, but for a power of two (table 4.6, FAC).
const SIZES: [i16; 8] = [18431, 20479, 22527, 24575, 26623, 28671, 30719, 32767];
/// How much of the last sample stays in the next, 0.86 of 2^15 (§5.3.5).
const STAYS: i16 = 28180;

/// Why there is no decoder, or no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
    /// It is of a kind that is not known.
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

/// Reads packets of whole frames.
#[derive(Clone, Debug)]
pub struct Decoder {
    is_packed: bool,
    voice: Voice,
    own: Vec<i16>,
}

/// The sound of a packet, of one channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    pub samples: &'a [i16],
    /// The last frame was not whole, or one did not begin as it should. That is left out.
    pub is_damaged: bool,
}

/// What one frame leaves for the next.
#[derive(Clone, Copy, Debug)]
struct Voice {
    /// The last pulses and what was added to them.
    past: [i16; PAST],
    /// How far back the last was taken from.
    back: usize,
    throat: [i16; 8],
    /// What the throat holds.
    held: [i16; 8],
    last: i16,
}

/// Bits from the highest of each byte on, or from the lowest.
#[derive(Clone, Copy, Debug)]
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    is_low_first: bool,
}

impl Bits<'_> {
    fn read(&mut self, bits: u32) -> u32 {
        let mut own = 0u32;
        for place in 0..bits {
            let byte = self.data.get(self.at.wrapping_shr(3)).copied().unwrap_or(0);
            let at = u32::try_from(self.at & 7).unwrap_or(0);
            let shift = if self.is_low_first { at } else { 7u32.wrapping_sub(at) };
            let bit = u32::from(byte).wrapping_shr(shift) & 1;
            own = if self.is_low_first {
                own | bit.wrapping_shl(place)
            } else {
                own.wrapping_shl(1) | bit
            };
            self.at = self.at.saturating_add(1);
        }
        own
    }

    fn small(&mut self, bits: u32) -> i16 {
        i16::try_from(self.read(bits)).unwrap_or(0)
    }

    fn place(&mut self, bits: u32) -> usize {
        usize::try_from(self.read(bits)).unwrap_or(0)
    }
}

/// The product of two parts of 2^15, to the nearest.
fn part(a: i16, b: i16) -> i16 {
    let own = i32::from(a).wrapping_mul(b.into()).wrapping_add(1 << 14).wrapping_shr(15);
    i16::try_from(own).unwrap_or(i16::MAX)
}

/// From how a number of the throat is told to how it is used (§5.2.9.2).
fn straight(own: i16) -> i16 {
    let size = own.saturating_abs();
    let new = match size {
        ..11059 => size.wrapping_shl(1),
        11059..20070 => size.wrapping_add(11059),
        _ => size.wrapping_shr(2).saturating_add(26112),
    };
    if own < 0 { new.saturating_neg() } else { new }
}

impl Voice {
    /// Before the first frame: silence, as the standard has it (§4.6).
    const NEW: Self =
        Self { past: [0; PAST], back: NEAREST, throat: [0; 8], held: [0; 8], last: 0 };

    /// The 160 samples of a frame.
    fn frame(&mut self, bits: &mut Bits<'_>) -> [i16; SAMPLES] {
        let before = self.throat;
        let all = self.throat.iter_mut().zip(BITS).zip(LEAST).zip(OFF).zip(BY);
        for ((((to, long), least), off), by) in all {
            let own = bits.small(long).wrapping_add(least).wrapping_shl(10);
            let own = part(by, own.saturating_sub(off.wrapping_shl(1)));
            *to = own.saturating_add(own);
        }
        let mut out = [0; SAMPLES];
        for to in out.as_chunks_mut::<PART>().0 {
            *to = self.pulses(bits);
        }
        // (From the throat of the last frame to this one in four steps.)
        let now = self.throat;
        let mix = |by: fn(i16, i16) -> i16| {
            let mut own = [0; 8];
            for ((own, before), now) in own.iter_mut().zip(before).zip(now) {
                *own = straight(by(before, now));
            }
            own
        };
        let steps = [
            mix(|a, b| (a >> 2).saturating_add(b >> 2).saturating_add(a >> 1)),
            mix(|a, b| (a >> 1).saturating_add(b >> 1)),
            mix(|a, b| (a >> 2).saturating_add(b >> 2).saturating_add(b >> 1)),
            mix(|_, b| b),
        ];
        let [first, second, third, rest] = steps;
        for (own, at) in out.iter_mut().zip(0..usize::MAX) {
            let throat = match at {
                0..13 => &first,
                13..27 => &second,
                27..40 => &third,
                _ => &rest,
            };
            let through = self.through(throat, *own);
            self.last = through.saturating_add(part(self.last, STAYS));
            // (Of 13 bits.)
            *own = self.last.saturating_add(self.last) & !7;
        }
        out
    }

    /// The pulses of a quarter of a frame, and the earlier sound that is added to them.
    fn pulses(&mut self, bits: &mut Bits<'_>) -> [i16; PART] {
        let back = bits.place(7);
        if (NEAREST..=PAST).contains(&back) {
            self.back = back;
        }
        let share = SHARES.get(bits.place(2)).copied().unwrap_or(0);
        let first = bits.place(2);
        let (up, size) = size(bits.small(6));
        let mut own = [0i16; PART];
        for to in own.iter_mut().skip(first).step_by(3).take(13) {
            let pulse = bits.small(3).wrapping_mul(2).wrapping_sub(7).wrapping_shl(12);
            let half = 1i16.wrapping_shl(up.wrapping_sub(1));
            let half = if up == 0 { 0 } else { half };
            *to = part(size, pulse).saturating_add(half).wrapping_shr(up);
        }
        let from = PAST.saturating_sub(self.back);
        for (to, past) in own.iter_mut().zip(self.past.iter().skip(from)) {
            *to = to.saturating_add(part(share, *past));
        }
        self.past.rotate_left(PART);
        for (to, own) in self.past.iter_mut().rev().zip(own.iter().rev()) {
            *to = *own;
        }
        own
    }

    /// One sample through the throat (§5.3.2).
    fn through(&mut self, throat: &[i16; 8], own: i16) -> i16 {
        let mut own = own;
        let mut before = None;
        for (by, held) in throat.iter().zip(&mut self.held).rev() {
            own = own.saturating_sub(part(*by, *held));
            let new = held.saturating_add(part(*by, own));
            // (What each holds goes to the next.)
            if let Some(to) = before.replace(held) {
                *to = new;
            }
        }
        if let Some(to) = before {
            *to = own;
        }
        own
    }
}

/// How large pulses are: how far they are shifted down, and what they are multiplied with (§5.2.15).
fn size(own: i16) -> (u32, i16) {
    let mut up = if own > 15 { own.wrapping_shr(3).wrapping_sub(1) } else { 0 };
    let mut size = own.wrapping_sub(up.wrapping_shl(3));
    if size == 0 {
        (up, size) = (-4, 7);
    } else {
        while size <= 7 {
            size = size.wrapping_shl(1) | 1;
            up = up.wrapping_sub(1);
        }
        size = size.wrapping_sub(8);
    }
    let size = usize::try_from(size).ok().and_then(|own| SIZES.get(own)).copied().unwrap_or(0);
    (u32::try_from(6i16.wrapping_sub(up)).unwrap_or(0), size)
}

impl Decoder {
    /// By the name a film has for its sound: `agsm`, or `ms` and 0x31.
    ///
    /// # Errors
    /// [`Error::Unknown`].
    pub fn new(codec: [u8; 4]) -> Result<Self, Error> {
        let is_packed = match &codec {
            b"agsm" => false,
            b"ms\0\x31" => true,
            _ => return Err(Error::Unknown),
        };
        Ok(Self { is_packed, voice: Voice::NEW, own: Vec::new() })
    }

    /// Bytes that belong together, and how many samples they are.
    #[must_use]
    pub fn block(&self) -> (usize, usize) {
        if self.is_packed { (PACKED, SAMPLES.wrapping_mul(2)) } else { (PLAIN, SAMPLES) }
    }

    /// Forgets all sound that came before, for what comes after a jump.
    pub fn reset(&mut self) {
        self.voice = Voice::NEW;
    }

    /// The sound of a packet of any number of frames.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        let (long, samples) = self.block();
        let blocks = packet.len().checked_div(long).unwrap_or(0);
        self.own.clear();
        let all = blocks.saturating_mul(samples);
        self.own.try_reserve_exact(all).map_err(|_e| Error::OutOfMemory)?;
        let mut is_damaged = packet.len() > blocks.saturating_mul(long);
        for block in packet.chunks_exact(long.max(1)) {
            let mut bits = Bits { data: block, at: 0, is_low_first: self.is_packed };
            if !self.is_packed && bits.read(4) != MARK {
                is_damaged = true;
                continue;
            }
            let times = if self.is_packed { 2 } else { 1 };
            for _ in 0..times {
                let own = self.voice.frame(&mut bits);
                self.own.extend_from_slice(&own);
            }
        }
        Ok(Frame { samples: &self.own, is_damaged })
    }
}
