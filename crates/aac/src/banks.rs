//! Sound to 32 bands of it (or 24, or 16) and 64 bands to sound (ISO/IEC 14496-3, 4.6.18.4): each value of a band stands for as many samples as there
//! are bands.

use crate::OutOfMemory;
use crate::lots::WINDOW;
use crate::transform::{Cosines, Pair, real, single, times, turn};

/// Bands of the sound that is made; the sound that it is made of has half as many.
pub(crate) const BANDS: usize = 64;
/// Bands of the sound before, at the most: of USAC there are streams with 24 or 16.
pub(crate) const LOW_BANDS: usize = 32;
/// Numbers of the window.
const NUMBERS: usize = 640;
/// What is kept of the values that sound is made of.
const KEPT: usize = 2 * NUMBERS;
/// Parts of the window, each of two samples for a band, that are added up.
const PARTS: usize = 5;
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
    /// How many bands the sound before has; their window, transform and turns.
    pub(crate) low: usize,
    before: [f32; NUMBERS / 2],
    first: Cosines,
    turns: [Pair; LOW_BANDS],
    /// What puts sound of half as many bands where that of all is: a quarter of a sample.
    quarters: [Pair; LOW_BANDS],
}

/// So many numbers of a window that has others.
fn between(whole: &[f32; NUMBERS], count: usize, to: &mut [f32]) {
    for (at, to) in (0..count).zip(to) {
        let place = at.saturating_mul(NUMBERS);
        let own = place.checked_div(count).unwrap_or(0);
        let part = place.checked_rem(count).unwrap_or(0);
        let get = |at: usize| whole.get(at).copied().map_or(0.0, f64::from);
        let next = get(own.saturating_add(1)) - get(own);
        *to = single(get(own) + next * real(part) / real(count));
    }
}

impl Banks {
    /// Those for sound of so many bands before.
    pub(crate) fn new(low: usize) -> Result<Self, OutOfMemory> {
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
        // (Where the window has no number, it is between two of them.)
        let mut before = [0.0; NUMBERS / 2];
        between(&whole, low.saturating_mul(10), &mut before);
        let wide = 1.0 / (4.0 * real(low.max(1))) + 1.0 / 256.0;
        Ok(Self {
            whole,
            half,
            wide: Cosines::new(BANDS)?,
            narrow: Cosines::new(LOW_BANDS)?,
            low,
            before,
            first: Cosines::new(low)?,
            turns: std::array::from_fn(|at| turn(-(real(at) + 0.5) * wide)),
            quarters: std::array::from_fn(|at| turn(-(real(at) + 0.5) / 256.0)),
        })
    }

    /// The window of so many numbers.
    pub(crate) fn window(&self, count: usize, to: &mut [f32]) {
        between(&self.whole, count, to);
    }

    /// The sums of values with cosines, and those with sines, of the angles `pi / count * (n + 1/2) * (k + 1/2)`.
    fn both(own: &Cosines, cosines: &mut [f32], sines: &mut [f32]) {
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

    /// The bands of the next samples, of which there are as many.
    pub(crate) fn hear(&mut self, banks: &Banks, samples: &[f32], to: &mut [Pair]) {
        match banks.low {
            16 => self.sums::<32>(banks, samples, to),
            24 => self.sums::<48>(banks, samples, to),
            _ => self.sums::<64>(banks, samples, to),
        }
    }

    /// The same for half of `TWO` bands.
    fn sums<const TWO: usize>(&mut self, banks: &Banks, samples: &[f32], to: &mut [Pair]) {
        let count = TWO / 2;
        let half = count.saturating_mul(10);
        // (From the newest to the oldest.)
        self.from = self.from.checked_sub(count).unwrap_or(half.saturating_sub(count));
        for start in [self.from, self.from.wrapping_add(half)] {
            let to = self.last.iter_mut().skip(start);
            for (to, own) in to.zip(samples.iter().take(count).rev()) {
                *to = *own;
            }
        }
        let mut sums = [0.0f32; TWO];
        let all = self.last.get(self.from..).unwrap_or_default();
        let windows = banks.before.as_chunks::<TWO>().0.iter().take(PARTS);
        for (own, window) in all.as_chunks::<TWO>().0.iter().zip(windows) {
            for ((to, own), by) in sums.iter_mut().zip(own).zip(window) {
                *to += own * by;
            }
        }
        let (mut cosines, mut sines) = ([0.0; LOW_BANDS], [0.0; LOW_BANDS]);
        // (Fewer samples have to be as strong as more of them.)
        let by = 2.0 * LOUDEST * single(real(LOW_BANDS) / real(count.max(1)));
        let ends = sums.iter().zip(sums.iter().rev()).take(count);
        for ((cosine, sine), (one, other)) in cosines.iter_mut().zip(&mut sines).zip(ends) {
            *cosine = (one - other) * by;
            *sine = (one + other) * by;
        }
        let two = (cosines.get_mut(..count), sines.get_mut(..count));
        let (Some(cosines), Some(sines)) = two else { return };
        Banks::both(&banks.first, cosines, sines);
        let all = cosines.iter().zip(sines.iter()).zip(&banks.turns);
        for (to, ((cosine, sine), by)) in to.iter_mut().zip(all) {
            *to = times((*cosine, *sine), *by);
        }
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
        let bank = if count == BANDS { &banks.wide } else { &banks.narrow };
        Banks::both(bank, cosines, sines);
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
        let banks = Banks::new(LOW_BANDS).unwrap();
        for count in [LOW_BANDS, BANDS] {
            let (mut ear, mut mouth) = (Ear::NEW, Mouth::NEW);
            let step = count / LOW_BANDS;
            let wave = |at: f64| single((at * 0.2).sin() * 0.5);
            let mut far = 0.0f32;
            for slot in 0..60usize {
                let samples: [f32; LOW_BANDS] =
                    std::array::from_fn(|at| wave(real(slot * LOW_BANDS + at)));
                let mut values = [(0.0, 0.0); BANDS];
                ear.hear(&banks, &samples, &mut values);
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
