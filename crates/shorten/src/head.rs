//! What a file says before its sound: how it is stored, and the head of the WAV or AIFF file that it was made of.

use crate::bits::{Bits, Stop};
use crate::{CHANNELS, Info};

/// The longest block that a file may have, as `FFmpeg` has it: 256 samples is what nearly all have.
const LONGEST: u32 = 65_535;
/// From so many samples before it a sample is told at the most, as in the program that all files were made with.
const ORDER: u32 = 64;
/// Of so many blocks the mean may be kept, as `FFmpeg` has it: 4 is what nearly all have.
const MEANS: u32 = 32_768;
/// So long can the first file's head be, as `FFmpeg` has it: nearly all have 44 bytes.
const HEAD: u32 = 16_384;
/// The most samples a second that a file may say.
const FASTEST: u32 = 768_000;

/// How samples were stored.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Head {
    pub(crate) info: Info,
    pub(crate) version: u8,
    /// Samples in a block.
    pub(crate) block: usize,
    /// How many samples before it are kept.
    pub(crate) before: usize,
    /// Of how many blocks the mean is kept; and what a mean is at first.
    pub(crate) means: usize,
    pub(crate) middle: i32,
    /// The two bytes of each sample are the other way round than what was stored took them for.
    pub(crate) is_swapped: bool,
}

/// A number whose count of lowest bits is told before it, but for the first version.
pub(crate) fn told(bits: &mut Bits<'_>, version: u8, low: u32) -> Result<u32, Stop> {
    let low = if version == 0 { low } else { bits.number(2)? };
    if low > 31 { Err(Stop::Wrong) } else { bits.number(low) }
}

fn size(own: u32) -> Result<usize, Stop> {
    usize::try_from(own).map_err(|_too_much| Stop::Wrong)
}

impl Head {
    /// Also how many bits it has.
    pub(crate) fn read(own: &[u8]) -> Result<(Self, usize), Stop> {
        let Some((begin, _)) = own.split_first_chunk::<5>() else {
            return Err(if b"ajkg".starts_with(own.get(..4).unwrap_or(own)) {
                Stop::Short
            } else {
                Stop::Wrong
            });
        };
        let [b'a', b'j', b'k', b'g', version @ 0..=3] = *begin else { return Err(Stop::Wrong) };
        let mut bits = Bits::new(own, 40);
        let kind = told(&mut bits, version, 4)?;
        let channels = size(told(&mut bits, version, 0)?)?;
        let (mut block, mut before, mut means) = (256, 0, 0);
        if version > 0 {
            block = told(&mut bits, version, 8)?;
            before = told(&mut bits, version, 2)?;
            means = told(&mut bits, version, 0)?;
            // (Bytes that say nothing.)
            for _ in 0..told(&mut bits, version, 1)?.min(HEAD) {
                bits.number(7)?;
            }
        }
        let is_known = (1..=CHANNELS).contains(&channels)
            && (1..=LONGEST).contains(&block)
            && before <= ORDER
            && means <= MEANS;
        // (Bytes with a sign and without, and pairs with one: the high one first, or the low one.)
        let (depth, middle, is_big) = match kind {
            1 => (8, 0, None),
            2 if version > 0 => (8, 128, None),
            3 => (16, 0, Some(true)),
            5 => (16, 0, Some(false)),
            _ => return Err(Stop::Wrong),
        };
        // (Bytes as they are, and how many.)
        if !is_known || bits.number(2)? != 9 {
            return Err(Stop::Wrong);
        }
        let long = bits.number(5)?;
        if long > HEAD {
            return Err(Stop::Wrong);
        }
        // (Read once to see that it is all there, and then as it is wanted.)
        let inner = Inner { bits, long: size(long)? };
        for _ in 0..long {
            bits.number(8)?;
        }
        let file = inner.file().ok_or(Stop::Wrong)?;
        if file.depth != depth || !(1..=FASTEST).contains(&file.rate) {
            return Err(Stop::Wrong);
        }
        let info = Info { channels, rate: file.rate, depth, samples: file.samples };
        let head = Self {
            info,
            version,
            block: size(block)?,
            before: size(before.max(3))?,
            means: size(means)?,
            middle,
            is_swapped: is_big.is_some_and(|own| own != file.is_big),
        };
        Ok((head, bits.at()))
    }
}

/// What the first file said of itself.
struct File {
    rate: u32,
    depth: u32,
    samples: Option<u64>,
    is_big: bool,
}

/// The head of the first file, whose bytes are numbers.
#[derive(Clone, Copy)]
struct Inner<'a> {
    bits: Bits<'a>,
    /// How many are left.
    long: usize,
}

impl Inner<'_> {
    fn byte(&mut self) -> Option<u8> {
        self.long = self.long.checked_sub(1)?;
        let [low, ..] = self.bits.number(8).ok()?.to_le_bytes();
        Some(low)
    }

    fn some<const N: usize>(&mut self) -> Option<[u8; N]> {
        let mut own = [0; N];
        for own in &mut own {
            *own = self.byte()?;
        }
        Some(own)
    }

    fn file(mut self) -> Option<File> {
        let [name, _, kind] = [self.some::<4>()?, self.some()?, self.some()?];
        match (&name, &kind) {
            (b"RIFF", b"WAVE") => self.wav(),
            (b"FORM", b"AIFF" | b"AIFC") => self.aiff(&kind == b"AIFC"),
            _ => None,
        }
    }

    /// Goes over a part that nobody wants, and the byte that makes it even.
    fn skip(&mut self, long: u32) -> Option<()> {
        let long = usize::try_from(long).ok()?;
        let long = long.checked_add(long & 1)?;
        // (No more than there are.)
        if long > self.long {
            return None;
        }
        for _ in 0..long {
            self.byte()?;
        }
        Some(())
    }

    fn wav(mut self) -> Option<File> {
        let mut found = None;
        while let Some(name) = self.some::<4>() {
            let long = u32::from_le_bytes(self.some()?);
            match (&name, found) {
                (b"fmt ", None) => {
                    let [1, 0, _, _, r0, r1, r2, r3, _, _, _, _, step, 0, bits, 0] = self.some()?
                    else {
                        return None;
                    };
                    self.skip(long.checked_sub(16)?)?;
                    found = Some((u32::from_le_bytes([r0, r1, r2, r3]), bits.into(), step));
                }
                (b"data", Some((rate, depth, step))) => {
                    // (Who wrote it before the end was known may have said nothing, or as much as there can be.)
                    let is_told = long > 0 && long < u32::MAX.wrapping_sub(255);
                    let samples = long.checked_div(step.into()).filter(|_| is_told);
                    return Some(File {
                        rate,
                        depth,
                        samples: samples.map(Into::into),
                        is_big: false,
                    });
                }
                _ => {
                    if self.skip(long).is_none() {
                        break;
                    }
                }
            }
        }
        found.map(|(rate, depth, _)| File { rate, depth, samples: None, is_big: false })
    }

    fn aiff(mut self, is_packed: bool) -> Option<File> {
        loop {
            let name = self.some::<4>()?;
            let long = u32::from_be_bytes(self.some()?);
            if &name != b"COMM" {
                self.skip(long)?;
                continue;
            }
            let [_, _, s0, s1, s2, s3, 0, bits, e0, e1, m0, m1, m2, m3, ..] = self.some::<18>()?
            else {
                return None;
            };
            // (A number with a point: how far it is moved, and its first 32 bits.)
            let down = 0x401Eu16.checked_sub(u16::from_be_bytes([e0, e1]))?;
            let rate = u32::from_be_bytes([m0, m1, m2, m3]).checked_shr(down.into())?;
            // (Two that are not packed at all: with the high byte first, or the low one.)
            let is_big = if is_packed {
                match &self.some::<4>()? {
                    b"NONE" | b"twos" => true,
                    b"sowt" => false,
                    _ => return None,
                }
            } else {
                true
            };
            let samples = u32::from_be_bytes([s0, s1, s2, s3]);
            return Some(File {
                rate,
                depth: bits.into(),
                samples: Some(samples.into()).filter(|own| *own > 0),
                is_big,
            });
        }
    }
}
