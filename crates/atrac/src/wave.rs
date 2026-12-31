//! What all kinds of ATRAC make sound with: a transform for each band, and a filter that joins two bands to one of twice the rate.

use crate::OutOfMemory;
use std::f64::consts::PI;

/// The first half of the filter that joins two bands: the second is the same backwards. Measured from what `FFmpeg` 8.0.1 makes of single lines (tools of
/// 2026-12-31, docs/plan.md), to about 1 in 10 million.
const HALF: [f32; 24] = [
    -0.000_029_24,
    -0.000_184_111,
    -0.000_112_315,
    0.000_602_346,
    0.000_484_504,
    -0.001_705_878,
    -0.001_041_114,
    0.004_068_037,
    0.001_566_68,
    -0.008_430_773,
    -0.001_512_302,
    0.015_680_587,
    -0.000_122_34,
    -0.026_883_24,
    0.004_925_363,
    0.043_472_18,
    -0.015_603_341,
    -0.068_180_44,
    0.037_618_98,
    0.108_652_02,
    -0.087_192_76,
    -0.198_768_73,
    0.264_158_2,
    0.928_483_2,
];

/// To the nearest number of 32 bits.
pub(crate) fn single(own: f64) -> f32 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "to the nearest")]
    let own = own as f32;
    own
}

/// How loud a line is by the number of its level, 0 to 63: three of them make it twice as loud. The loudest sound there is is 1.
pub(crate) fn level(number: u16) -> f32 {
    /// The level whose lines are as their numbers say, which are of 16 bits.
    const PLAIN: f64 = 15.0;
    single(((f64::from(number) - PLAIN) / 3.0).exp2() / 32768.0)
}

/// The transform of N lines of a band: what each adds to the N samples in the middle of its 2 N, from which the others follow.
#[derive(Clone, Debug)]
pub(crate) struct Waves<const N: usize> {
    all: Vec<[f32; N]>,
}

impl<const N: usize> Waves<N> {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let count = u32::try_from(N).unwrap_or(0);
        // (Turns come again after 8 N parts of half of one: so all numbers that are needed are few.)
        let round = count.wrapping_mul(8);
        let part = PI / f64::from(count.wrapping_mul(4));
        let mut turns = Vec::new();
        turns.try_reserve_exact(N.saturating_mul(8)).map_err(|_unavailable| OutOfMemory)?;
        turns.extend((0..round).map(|own| single((f64::from(own) * part).cos())));
        let mut all = Vec::new();
        all.try_reserve_exact(N).map_err(|_unavailable| OutOfMemory)?;
        for line in (0..count).map(|own| own.wrapping_mul(2).wrapping_add(1)) {
            let mut own = [0.0; N];
            for (to, at) in own.iter_mut().zip(count..) {
                let turn =
                    at.wrapping_mul(2).wrapping_add(1).wrapping_mul(line) & round.wrapping_sub(1);
                *to = usize::try_from(turn)
                    .ok()
                    .and_then(|own| turns.get(own))
                    .copied()
                    .unwrap_or(0.0);
            }
            all.push(own);
        }
        Ok(Self { all })
    }

    /// The middle of what lines make. The quarter before it is its first half backwards and with the other sign, and the quarter after it its
    /// second half backwards.
    pub(crate) fn middle<'a>(&self, lines: impl Iterator<Item = &'a f32>) -> [f32; N] {
        let mut to = [0.0; N];
        for (line, wave) in lines.zip(&self.all) {
            if *line != 0.0 {
                for (to, own) in to.iter_mut().zip(wave) {
                    *to += line * own;
                }
            }
        }
        to
    }
}

/// The most samples of a band that is joined to another.
const MOST: usize = 512;
/// How many samples of both bands the filter goes back, but for the newest.
const BACK: usize = 23;

/// Joins two bands.
#[derive(Clone, Debug)]
pub(crate) struct Join {
    /// The last samples of both together, and of the lower one less the higher.
    both: [f32; BACK],
    less: [f32; BACK],
}

impl Join {
    /// Before any sound.
    pub(crate) const NEW: Self = Self { both: [0.0; BACK], less: [0.0; BACK] };

    /// Two bands of N samples, 512 at the most, as one of 2 N.
    pub(crate) fn join<'a>(
        &mut self,
        low: &[f32],
        high: impl Iterator<Item = &'a f32>,
        to: &mut [f32],
    ) {
        let mut both = [0f32; BACK + MOST];
        let mut less = [0f32; BACK + MOST];
        for (to, own) in both.iter_mut().zip(&self.both).chain(less.iter_mut().zip(&self.less)) {
            *to = *own;
        }
        let news = both.iter_mut().skip(BACK).zip(less.iter_mut().skip(BACK));
        for ((both, less), (low, high)) in news.zip(low.iter().zip(high)) {
            (*both, *less) = (low + high, low - high);
        }
        let mut first = [0f32; MOST];
        let mut second = [0f32; MOST];
        // (All samples for one tap, and then the next: so a machine makes many at once.)
        let taps = HALF.iter().chain(HALF.iter().rev());
        let (even, odd) = (taps.clone().step_by(2), taps.skip(1).step_by(2));
        for ((even, odd), at) in even.zip(odd).zip(0usize..=BACK) {
            for (to, own) in second.iter_mut().zip(both.get(at..).unwrap_or_default()) {
                *to += own * even;
            }
            for (to, own) in first.iter_mut().zip(less.get(at..).unwrap_or_default()) {
                *to += own * odd;
            }
        }
        for ([one, two], (first, second)) in
            to.as_chunks_mut().0.iter_mut().zip(first.iter().zip(&second))
        {
            (*one, *two) = (*first, *second);
        }
        let count = low.len();
        for (to, own) in self.both.iter_mut().zip(both.iter().skip(count)) {
            *to = *own;
        }
        for (to, own) in self.less.iter_mut().zip(less.iter().skip(count)) {
            *to = *own;
        }
    }
}
