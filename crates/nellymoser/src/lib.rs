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
//! Nellymoser Asao, the sound that Flash recorded from microphones, and that many of its early films have. Held to the Paranoid standard
//! (docs/plan.md): no `unsafe` and no panics.
//!
//! A block is 64 bytes for 256 samples of one channel, whatever is in it: how loud 23 bands are, and then twice 124 lines of a spectrum, whose bits are given
//! out by that. Lines that got none are noise.

mod share;
mod tables;

use share::{ALL, share};
use std::f64::consts::{FRAC_1_SQRT_2, PI};
use std::fmt;
use tables::{BANDS, FIRST, NEXT};

/// Bytes of a block.
pub const BLOCK: usize = 64;
/// Samples of a block.
pub const SAMPLES: usize = 256;
/// Samples of half a block, which has a spectrum of its own.
const HALF: usize = 128;
/// Lines of a spectrum that are told: the last four are silent.
const LINES: usize = 124;
/// Where the lines begin, in bits: after 6 for the first band, and 5 for each of the others.
const HEAD: usize = 6 + 22 * 5;
/// What a line is multiplied with, so that the loudest sound is 1: numbers of 16 bits, and 8 more for how a spectrum is counted.
const UNIT: f64 = 1.0 / (32768.0 * 8.0);
/// No band is louder than 2 to this: 2^18 is the loudest sound there is, and so all samples stay numbers, whatever a block says.
const LOUDEST: f64 = 40.0;
/// What noise begins with: any number but 0 would do.
const SEED: u32 = 0x2545_F491;

/// Why there is no sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no memory for it.
    OutOfMemory,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no memory for the sound")
    }
}

impl std::error::Error for Error {}

/// Reads packets of whole blocks.
#[derive(Clone, Debug)]
pub struct Decoder {
    /// Waves, one for each line: what it adds to each sample.
    waves: Vec<[f32; HALF]>,
    /// How much of each sample is taken where two halves lie over each other.
    slope: [f32; HALF],
    /// The second half of the last spectrum's sound.
    last: [f32; HALF],
    noise: u32,
    own: Vec<f32>,
}

/// The sound of a packet, of one channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame<'a> {
    /// From -1 to 1, or a little more.
    pub samples: &'a [f32],
    /// The last block was not whole. It is left out.
    pub is_damaged: bool,
}

/// To the nearest number of 32 bits.
fn single(own: f64) -> f32 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "to the nearest")]
    let own = own as f32;
    own
}

/// Bits of a block, the first of a byte being its lowest: 0 to 8 of them, from a place on.
fn read(block: &[u8; BLOCK], at: usize, bits: u32) -> usize {
    let mut two = [0u8; 2];
    for (to, own) in two.iter_mut().zip(block.iter().skip(at.wrapping_shr(3))) {
        *to = *own;
    }
    let own = u32::from(u16::from_le_bytes(two));
    let own = own.wrapping_shr(u32::try_from(at & 7).unwrap_or(0));
    usize::try_from(own & 1u32.wrapping_shl(bits).wrapping_sub(1)).unwrap_or(0)
}

/// Noise of the loudness of its band, one way or the other.
fn noise(last: &mut u32) -> f32 {
    // (Marsaglia's: every number of 32 bits but 0 comes once.)
    let mut own = *last;
    own ^= own.wrapping_shl(13);
    own ^= own.wrapping_shr(17);
    own ^= own.wrapping_shl(5);
    *last = own;
    let size = single(FRAC_1_SQRT_2);
    if own.wrapping_shr(31) == 0 { size } else { -size }
}

impl Decoder {
    /// # Errors
    /// [`Error::OutOfMemory`]: it takes some 60 KB.
    pub fn new() -> Result<Self, Error> {
        let mut waves = Vec::new();
        waves.try_reserve_exact(LINES).map_err(|_e| Error::OutOfMemory)?;
        for line in (0u32..).take(LINES) {
            let mut own = [0.0; HALF];
            for (to, at) in own.iter_mut().zip(0u32..) {
                // (Turns come again after 8 times 128 parts of half of one: so the sum is of small numbers.)
                let turn = at.wrapping_mul(2).wrapping_add(1);
                let turn = turn.wrapping_mul(line.wrapping_mul(2).wrapping_add(1)) & 1023;
                *to = single((f64::from(turn) * PI / 512.0).cos());
            }
            waves.push(own);
        }
        let mut slope = [0.0; HALF];
        for (to, at) in slope.iter_mut().zip(0u32..) {
            *to = single(((f64::from(at) + 0.5) * PI / 256.0).sin());
        }
        Ok(Self { waves, slope, last: [0.0; HALF], noise: SEED, own: Vec::new() })
    }

    /// Forgets all sound that came before, for what comes after a jump. The first half of a block is only right with the one before it: so one who goes
    /// to a place begins a block earlier.
    pub fn reset(&mut self) {
        (self.last, self.noise) = ([0.0; HALF], SEED);
    }

    /// The sound of a packet of any number of blocks.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub fn frame(&mut self, packet: &[u8]) -> Result<Frame<'_>, Error> {
        let (blocks, rest) = packet.as_chunks::<BLOCK>();
        self.own.clear();
        let all = blocks.len().saturating_mul(SAMPLES);
        self.own.try_reserve_exact(all).map_err(|_e| Error::OutOfMemory)?;
        for block in blocks {
            self.block(block);
        }
        Ok(Frame { samples: &self.own, is_damaged: !rest.is_empty() })
    }

    fn block(&mut self, block: &[u8; BLOCK]) {
        // How loud each line's band is, 2048 for twice as loud: and as a factor.
        let (mut loud, mut size) = ([0i32; LINES], [0f32; LINES]);
        let mut lines = loud.iter_mut().zip(&mut size);
        let mut own = FIRST.get(read(block, 0, 6)).copied().unwrap_or(0);
        for (band, number) in BANDS.iter().zip(0usize..) {
            if let Some(before) = number.checked_sub(1) {
                let at = before.wrapping_mul(5).wrapping_add(6);
                own = own.wrapping_add(NEXT.get(read(block, at, 5)).copied().unwrap_or(0));
            }
            let by = single((f64::from(own) / 2048.0).min(LOUDEST).exp2() * UNIT);
            for (loud, size) in lines.by_ref().take(*band) {
                (*loud, *size) = (own, by);
            }
        }
        let bits = share(&loud);
        for half in 0..2usize {
            let mut at = HEAD.wrapping_add(half.wrapping_mul(usize::try_from(ALL).unwrap_or(0)));
            let mut sound = [0f32; HALF];
            for ((bits, size), wave) in bits.iter().zip(&size).zip(&self.waves) {
                let bits = bits.unsigned_abs();
                let line = if bits == 0 {
                    noise(&mut self.noise)
                } else {
                    let own = read(block, at, bits);
                    at = at.wrapping_add(usize::try_from(bits).unwrap_or(0));
                    let first = 1usize.wrapping_shl(bits).wrapping_sub(1);
                    tables::LINES.get(first.wrapping_add(own)).copied().unwrap_or(0.0)
                };
                let line = line * size;
                for (to, wave) in sound.iter_mut().zip(wave) {
                    *to += line * wave;
                }
            }
            self.join(&sound);
        }
    }

    /// Adds the sound of a spectrum: it is as long as two halves of a block, and each lies over the next. What is given is the part from which all
    /// of it follows: turned round at its ends, once with the other sign.
    fn join(&mut self, sound: &[f32; HALF]) {
        let (first, second) = sound.split_at(HALF / 2);
        // What this adds to the half that is finished now: the second quarter, and the same backwards.
        let own = second.iter().copied().chain(second.iter().rev().map(|own| -own));
        let slopes = self.slope.iter().zip(self.slope.iter().rev());
        for ((own, last), (up, down)) in own.zip(&self.last).zip(slopes) {
            if self.own.len() < self.own.capacity() {
                self.own.push(own * up + last * down);
            }
        }
        let next = first.iter().rev().chain(first).map(|own| -own);
        for (to, own) in self.last.iter_mut().zip(next) {
            *to = own;
        }
    }
}
