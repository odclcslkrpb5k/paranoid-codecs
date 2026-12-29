//! What one channel's frame has, and how loud that is.

use crate::{BANDS, TIMES};

/// How much louder one level is than the next, about 1.59 dB: 1 / 1.20050805774840750476, as Musepack's own program has it.
const STEP: f64 = 0.832_980_664_765_826_7;
/// A level that is not known, which is next to nothing: more than any that is told, and it stays that when a difference is added.
const UNKNOWN: i32 = 0x8080;
/// Levels above this are not told by any file; they are [`UNKNOWN`], as in Musepack's own program.
const MOST: i32 = 1024;

/// One channel's frame.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Side {
    /// How fine each band is: 0 is nothing, -1 noise, and from there up to 17 more steps for each.
    pub(crate) fine: [i8; BANDS],
    /// How loud each third of it is, where a higher number is less. The last is needed for the next frame.
    pub(crate) levels: [[i32; 3]; BANDS],
    /// Of version 8, the level of this band was told in the packet, and the next is a difference.
    pub(crate) is_told: [bool; BANDS],
    pub(crate) lines: [[i16; TIMES]; BANDS],
}

impl Side {
    pub(crate) fn new() -> Self {
        Self {
            fine: [0; BANDS],
            levels: [[0; 3]; BANDS],
            is_told: [false; BANDS],
            lines: [[0; TIMES]; BANDS],
        }
    }

    pub(crate) fn unknown() -> Self {
        Self { levels: [[UNKNOWN; 3]; BANDS], ..Self::new() }
    }

    /// Nothing is to be heard of it.
    pub(crate) fn hush(&mut self) {
        self.fine = [0; BANDS];
    }

    /// The numbers of the first `bands`, as loud as they are.
    pub(crate) fn scale(&self, loud: &Levels, bands: usize, to: &mut [[f32; BANDS]; TIMES]) {
        let own = self.fine.iter().zip(&self.levels).zip(&self.lines).take(bands);
        for (((fine, levels), lines), band) in own.zip(0usize..) {
            if *fine == 0 {
                continue;
            }
            let step = step(*fine);
            let parts = to.as_chunks_mut::<12>().0.iter_mut().zip(lines.as_chunks::<12>().0);
            for ((to, lines), level) in parts.zip(levels) {
                let by = step * loud.of(*level);
                for (to, line) in to.iter_mut().zip(lines) {
                    if let Some(to) = to.get_mut(band) {
                        *to = by * f32::from(*line);
                    }
                }
            }
        }
    }
}

/// A level that is so much more than another.
pub(crate) fn more(level: i32, by: i32) -> i32 {
    let own = level.saturating_add(by);
    if own > MOST { UNKNOWN } else { own }
}

/// The highest number that a line of a band can have, which has as many below 0: twice that and one are its steps.
pub(crate) fn high(fine: i8) -> i32 {
    match fine {
        ..=4 => fine.max(0).into(),
        5.. => 1i32.wrapping_shl(u32::from(fine.unsigned_abs()).wrapping_sub(2)).wrapping_sub(1),
    }
}

/// How much one step is, of 65536 for all.
fn step(fine: i8) -> f32 {
    if fine < 0 {
        // 32768 / 2 / 255 * sqrt(3): of noise that is the sum of four bytes, as loud as a band whose level is told.
        return 111.285_96;
    }
    let steps = high(fine).saturating_mul(2).saturating_add(1);
    65_536.0 / f32::from(u16::try_from(steps).unwrap_or(u16::MAX))
}

/// How loud each level is, of which only the lowest 8 bits count: those of 129 and more are -127 and more.
#[derive(Clone, Debug)]
pub(crate) struct Levels([f32; 256]);

impl Levels {
    pub(crate) fn new() -> Self {
        let mut all = [0.0; 256];
        let mut put = |level: u8, own: f64| {
            if let Some(to) = all.get_mut(usize::from(level)) {
                *to = narrow(own);
            }
        };
        // (One after the other from the level 1 on, both ways, as in Musepack's own program: so each is rounded as there.)
        let (mut down, mut up) = (1.0 / 32_768.0, 1.0 / 32_768.0);
        put(1, down);
        for far in 1..=128u8 {
            down *= STEP;
            up /= STEP;
            put(1u8.wrapping_add(far), down);
            put(1u8.wrapping_sub(far), up);
        }
        Self(all)
    }

    fn of(&self, level: i32) -> f32 {
        let own = usize::try_from(level & 255).unwrap_or(0);
        self.0.get(own).copied().unwrap_or(0.0)
    }
}

#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "the nearest is meant")]
fn narrow(own: f64) -> f32 {
    own as f32
}

/// Two rings of bits, turning against each other. Files are made with these numbers in mind, but only how loud they are matters.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Noise(u32, u32);

impl Noise {
    pub(crate) fn new() -> Self {
        Self(1, 1)
    }

    /// The sum of four bytes, less what that is on the average.
    pub(crate) fn next(&mut self) -> i16 {
        /// The bits of each ring that make its next one.
        const TAPS: (u32, u32) = (0xF5, 0x63 << 25);
        let one = (self.0 & TAPS.0).count_ones() & 1;
        let other = (self.1 & TAPS.1).count_ones() & 1;
        self.0 = self.0.wrapping_shr(1) | one.wrapping_shl(31);
        self.1 = self.1.wrapping_shl(1) | other;
        let bytes = (self.0 ^ self.1).to_be_bytes();
        bytes.iter().fold(-510i16, |sum, own| sum.wrapping_add(i16::from(*own)))
    }
}
