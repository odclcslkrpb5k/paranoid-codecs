//! From a spectrum to a wave.

use std::f64::consts::PI;

/// Samples of a wave, and lines of a spectrum, of which the upper half is not used.
pub(crate) const SIZE: usize = 512;
/// Half as many.
const HALF: usize = SIZE / 2;

/// A line: its two parts.
pub(crate) type Line = (f32, f32);

/// To the nearest number of 32 bits.
pub(crate) fn single(own: f64) -> f32 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "to the nearest")]
    let own = own as f32;
    own
}

/// The turns of a round of 512 parts: the first half.
#[derive(Clone, Debug)]
pub(crate) struct Turns {
    all: [Line; HALF],
}

impl Turns {
    pub(crate) fn new() -> Self {
        let mut all = [(0.0, 0.0); HALF];
        for (to, at) in all.iter_mut().zip(0u16..256) {
            let (sine, cosine) = (f64::from(at) * PI / 256.0).sin_cos();
            *to = (single(cosine), single(sine));
        }
        Self { all }
    }

    /// The turn by so many parts of a round.
    pub(crate) fn turn(&self, by: i32) -> Line {
        let by = usize::try_from(by & 511).unwrap_or(0);
        let (cosine, sine) = self.all.get(by & 255).copied().unwrap_or_default();
        if by < HALF { (cosine, sine) } else { (-cosine, -sine) }
    }

    /// Makes the lines the wave that they are: the first part of each number is the wave.
    pub(crate) fn wave(&self, lines: &mut [Line; SIZE]) {
        // First all in the order of their numbers read backwards, nine bits each.
        let from = *lines;
        for (to, at) in lines.iter_mut().zip(0u16..512) {
            let back = usize::from(at.reverse_bits().wrapping_shr(7));
            *to = from.get(back).copied().unwrap_or_default();
        }
        // Then pairs of waves become one, of twice the length.
        let mut half = 1usize;
        while half < SIZE {
            let step = HALF.checked_div(half).unwrap_or(1).max(1);
            for both in lines.chunks_exact_mut(half.wrapping_mul(2).max(1)) {
                let Some((one, two)) = both.split_at_mut_checked(half) else { break };
                let turns = self.all.iter().step_by(step);
                for ((one, two), (cosine, sine)) in one.iter_mut().zip(two).zip(turns) {
                    let turned = (two.0 * cosine - two.1 * sine, two.0 * sine + two.1 * cosine);
                    *two = (one.0 - turned.0, one.1 - turned.1);
                    *one = (one.0 + turned.0, one.1 + turned.1);
                }
            }
            half = half.wrapping_mul(2);
        }
    }
}
