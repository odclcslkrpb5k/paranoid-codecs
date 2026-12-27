//! Sound to 32 bands of it and 64 bands to sound (ISO/IEC 14496-3, 4.6.18.4): each value of a band stands for as many samples as there
//! are bands.

use crate::OutOfMemory;
use crate::lots::WINDOW;
use crate::transform::{Cosines, Pair, real, single, times, turn};

/// Bands of the sound that is made; the sound that it is made of has half as many.
pub(crate) const BANDS: usize = 64;
/// Bands of the sound before.
pub(crate) const LOW_BANDS: usize = 32;
/// Numbers of the window.
const NUMBERS: usize = 640;
/// What is kept of the values that sound is made of.
const KEPT: usize = 2 * NUMBERS;
/// The loudest sound of 16 bits: levels are told for sound of such numbers, while the sound around has 1 for it.
const LOUDEST: f32 = 32_768.0;

/// Values of all bands at a time.
pub(crate) type Slot = [Pair; BANDS];

/// What the banks of all channels need.
#[derive(Clone, Debug)]
pub(crate) struct Banks {
    /// The window, and that of half as many bands.
    whole: [f32; NUMBERS],
    half: [f32; NUMBERS / 2],
    wide: Cosines,
    narrow: Cosines,
    turns: [Pair; LOW_BANDS],
    /// What puts sound of half as many bands where that of all is: a quarter of a sample.
    quarters: [Pair; LOW_BANDS],
}

impl Banks {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let back = WINDOW.iter().rev().skip(1);
        let mut whole = [0.0; NUMBERS];
        for (to, own) in whole.iter_mut().zip(WINDOW.iter().chain(back)) {
            *to = *own;
        }
        // (These two are not as those at their other side.)
        whole[384] = -whole[384];
        whole[512] = -whole[512];
        let mut half = [0.0; NUMBERS / 2];
        for (to, own) in half.iter_mut().zip(whole.iter().step_by(2)) {
            *to = *own;
        }
        Ok(Self {
            whole,
            half,
            wide: Cosines::new(BANDS)?,
            narrow: Cosines::new(LOW_BANDS)?,
            turns: std::array::from_fn(|at| turn(-3.0 * (real(at) + 0.5) / 256.0)),
            quarters: std::array::from_fn(|at| turn(-(real(at) + 0.5) / 256.0)),
        })
    }

    /// The bank for so many bands.
    fn cosines(&self, count: usize) -> &Cosines {
        if count == BANDS { &self.wide } else { &self.narrow }
    }

    /// The sums of values with cosines, and those with sines, of the angles `pi / count * (n + 1/2) * (k + 1/2)`.
    fn both(&self, cosines: &mut [f32], sines: &mut [f32]) {
        let own = self.cosines(cosines.len());
        own.turn(cosines);
        // (The sine is the cosine of what is as far from the other end, up and down in turns.)
        sines.reverse();
        own.turn(sines);
        for own in sines.as_chunks_mut::<2>().0 {
            own[1] = -own[1];
        }
    }
}

/// The samples of a channel that values are still made of.
#[derive(Clone, Debug)]
pub(crate) struct Ear {
    /// The last ones, twice, so that all are next to each other wherever they begin.
    last: [f32; NUMBERS],
    from: usize,
}

impl Ear {
    pub(crate) const NEW: Self = Self { last: [0.0; NUMBERS], from: 0 };

    /// The bands of the next 32 samples.
    pub(crate) fn hear(&mut self, banks: &Banks, samples: &[f32; LOW_BANDS]) -> [Pair; LOW_BANDS] {
        // (From the newest to the oldest.)
        self.from = self.from.checked_sub(LOW_BANDS).unwrap_or(NUMBERS / 2 - LOW_BANDS);
        for start in [self.from, self.from.wrapping_add(NUMBERS / 2)] {
            let to = self.last.iter_mut().skip(start);
            for (to, own) in to.zip(samples.iter().rev()) {
                *to = *own;
            }
        }
        let mut sums = [0.0f32; 2 * LOW_BANDS];
        let all = self.last.get(self.from..).unwrap_or_default();
        for (own, window) in all.as_chunks::<64>().0.iter().zip(banks.half.as_chunks::<64>().0) {
            for ((to, own), by) in sums.iter_mut().zip(own).zip(window) {
                *to += own * by;
            }
        }
        let (mut cosines, mut sines) = ([0.0; LOW_BANDS], [0.0; LOW_BANDS]);
        let ends = sums.iter().zip(sums.iter().rev());
        for ((cosine, sine), (one, other)) in cosines.iter_mut().zip(&mut sines).zip(ends) {
            *cosine = (one - other) * 2.0 * LOUDEST;
            *sine = (one + other) * 2.0 * LOUDEST;
        }
        banks.both(&mut cosines, &mut sines);
        let mut all = [(0.0, 0.0); LOW_BANDS];
        for ((to, own), by) in all.iter_mut().zip(cosines.into_iter().zip(sines)).zip(&banks.turns)
        {
            *to = times(own, *by);
        }
        all
    }
}

/// The values that a channel's sound is still made of.
#[derive(Clone, Debug)]
pub(crate) struct Mouth {
    last: [f32; KEPT],
    from: usize,
}

impl Mouth {
    pub(crate) const NEW: Self = Self { last: [0.0; KEPT], from: 0 };

    /// The next samples, as many as `to` has room for: 64 of all bands, or 32 of the lower half of them.
    pub(crate) fn speak(&mut self, banks: &Banks, values: &Slot, to: &mut [f32]) {
        let count = to.len();
        let (mut cosines, mut sines) = ([0.0; BANDS], [0.0; BANDS]);
        for ((cosine, sine), own) in cosines.iter_mut().zip(&mut sines).zip(values).take(count) {
            (*cosine, *sine) = *own;
        }
        if count == LOW_BANDS {
            for ((cosine, sine), by) in cosines.iter_mut().zip(&mut sines).zip(&banks.quarters) {
                (*cosine, *sine) = times((*cosine, *sine), *by);
            }
        }
        let two = (cosines.get_mut(..count), sines.get_mut(..count));
        let (Some(cosines), Some(sines)) = two else { return };
        banks.both(cosines, sines);
        let all = count.saturating_mul(20);
        let span = count.saturating_mul(2);
        self.from = self.from.checked_sub(span).unwrap_or(all.saturating_sub(span));
        if let Some(own) = self.last.get_mut(self.from..self.from.saturating_add(span)) {
            let (first, second) = own.split_at_mut_checked(count).unwrap_or_default();
            let second = second.iter_mut().rev();
            for (((first, second), cosine), sine) in
                first.iter_mut().zip(second).zip(cosines.iter()).zip(sines.iter())
            {
                *first = sine - cosine;
                *second = sine + cosine;
            }
        }
        to.fill(0.0);
        let window: &[f32] = if count == BANDS { &banks.whole } else { &banks.half };
        let window = window.chunks_exact(count.max(1));
        // Of each two parts of the last values the first of the newer and the second of the older one, five times.
        let starts = (0..5usize).flat_map(|at| {
            let own = at.saturating_mul(count).saturating_mul(4);
            [own, own.saturating_add(count.saturating_mul(3))]
        });
        for (start, window) in starts.zip(window) {
            let start = self.from.saturating_add(start);
            let start = if start >= all { start.saturating_sub(all) } else { start };
            let own = self.last.get(start..start.saturating_add(count)).unwrap_or_default();
            for ((to, own), by) in to.iter_mut().zip(own).zip(window) {
                *to += own * by;
            }
        }
        let by = single(1.0 / 64.0) / LOUDEST;
        for own in to {
            *own *= by;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What goes through both banks is what it was, some time later.
    #[test]
    fn sound_of_bands_is_the_sound_they_were_made_of() {
        let banks = Banks::new().unwrap();
        for count in [LOW_BANDS, BANDS] {
            let (mut ear, mut mouth) = (Ear::NEW, Mouth::NEW);
            let step = count / LOW_BANDS;
            let wave = |at: f64| single((at * 0.2).sin() * 0.5);
            let mut far = 0.0f32;
            for slot in 0..60usize {
                let samples = std::array::from_fn(|at| wave(real(slot * LOW_BANDS + at)));
                let mut values = [(0.0, 0.0); BANDS];
                for (to, own) in values.iter_mut().zip(ear.hear(&banks, &samples)) {
                    *to = own;
                }
                let mut to = [0.0; BANDS];
                let Some(to) = to.get_mut(..count) else { return };
                mouth.speak(&banks, &values, to);
                for (at, own) in to.iter().enumerate().filter(|_| slot > 25) {
                    // (The delay of both, in samples of the lower rate.)
                    let when = real(slot * count + at) / real(step) - DELAY;
                    far = far.max((own - wave(when)).abs());
                }
            }
            assert!(far < 1e-3, "{count}: {far}");
        }
    }

    /// By how many samples of the lower rate sound is later: half the window, less what is given at once.
    const DELAY: f64 = 320.0 - 31.0;
}
