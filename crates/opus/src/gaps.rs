//! What is heard where frames of speech are missing: the last sound, ever quieter, and the noise that was behind it.
//!
//! No standard says how, but frames that say nothing are common: quiet is sent so, and a change from speech to music needs a little more of
//! the one. It is as the reference has it.

use crate::shape::{Filter, ORDER, duller_rounded, filter, gain};
use crate::voice::{CopyFrom, FULL, PARTS, Plan, Sort, TAPS, Voice, filter_on, leave};
use crate::whole::{clip, either, inverse, lot, loud, root, round, times, times_half};

/// What the last frame that was there leaves to those that are not.
#[derive(Clone, Debug, Default)]
pub(crate) struct Last {
    rate: usize,
    /// In 1/256 of a sample.
    lag: i32,
    taps: [i32; TAPS],
    filter: Filter,
    /// How loud its last two parts were.
    loud: [i32; 2],
    keep: i32,
    seed: i32,
    /// How much noise there is beside the pitch, in 1/16384.
    noise: i32,
    part: usize,
    parts: usize,
    /// How loud the sound made for the last missing frame was; and nothing, if it was there.
    made: Option<(i32, u32)>,
}

/// The noise behind the voice.
#[derive(Clone, Debug)]
pub(crate) struct Comfort {
    rate: usize,
    pulses: [i32; FULL],
    shape: [i32; ORDER],
    past: [i32; ORDER],
    loud: i32,
    seed: i32,
}

impl Default for Comfort {
    fn default() -> Self {
        /// Where the lot begins.
        const SEED: i32 = 3_176_576;
        Self {
            rate: 0,
            pulses: [0; FULL],
            shape: [0; ORDER],
            past: [0; ORDER],
            loud: 0,
            seed: SEED,
        }
    }
}

impl Voice {
    fn start_last(&mut self) {
        if self.last.rate != self.rate {
            self.last.rate = self.rate;
            self.last.lag = i32::try_from(self.count()).unwrap_or(0).wrapping_shl(7);
            self.last.loud = [1 << 16; 2];
            (self.last.part, self.last.parts) = (20, 2);
        }
    }

    /// Keeps what a frame leaves to one that is missing after it.
    pub(crate) fn remember(&mut self, sort: Sort, plan: &Plan) {
        /// The pitch filter is no weaker and no stronger than this: 0.7 and 0.95, in 1/16384.
        const LEAST: i32 = 11_469;
        const MOST: i32 = 15_565;
        self.start_last();
        self.sort = sort;
        let (part, parts) = (self.part(), self.parts);
        let last = &mut self.last;
        last.taps = [0; TAPS];
        if sort == Sort::Voiced {
            let size = i32::try_from(part).unwrap_or(0);
            let end = plan.lags.get(parts.wrapping_sub(1)).copied().unwrap_or(0);
            let mut best = 0;
            let mut before = 0;
            let own = plan.taps.iter().zip(&plan.lags).take(parts).rev();
            for (taps, lag) in own {
                if before >= end {
                    break;
                }
                before = before.wrapping_add(size);
                let sum = taps.iter().fold(0i32, |all, own| all.wrapping_add(*own));
                if sum > best {
                    (best, last.lag) = (sum, lag.wrapping_shl(8));
                }
            }
            let middle = &mut last.taps[TAPS / 2];
            *middle = if best < LEAST {
                let by = (LEAST << 10).checked_div(best.max(1)).unwrap_or(0);
                crate::whole::half(best).wrapping_mul(crate::whole::half(by)) >> 10
            } else if best > MOST {
                let by = (MOST << 14).checked_div(best).unwrap_or(0);
                best.wrapping_mul(by) >> 14
            } else {
                best
            };
        } else {
            last.lag = i32::try_from(self.rate).unwrap_or(0).wrapping_mul(18 << 8);
        }
        last.filter = plan.shapes[1];
        last.keep = plan.keep;
        let from = parts.saturating_sub(2);
        for (to, own) in last.loud.iter_mut().zip(plan.loud.iter().skip(from)) {
            *to = *own;
        }
        (last.part, last.parts) = (part, parts);
    }

    /// Makes the sound of a frame that is missing.
    pub(crate) fn conceal(&mut self, to: &mut [i32]) {
        /// Of how many samples pulses are drawn by lot.
        const DRAWN: usize = 128;
        /// How much duller the filter gets each time: 0.99, in 1/65536.
        const DULL: i32 = 64_881;
        /// How much of the pitch is left after each part, in 1/32768: the first time, and later.
        const PITCH_LEFT: [i32; 2] = [32_440, 31_130];
        /// How much of the noise, with a pitch and without.
        const NOISE_VOICED: [i32; 2] = [31_130, 26_214];
        const NOISE_LEFT: [i32; 2] = [32_440, 29_491];
        /// By how much the pitch falls with each part: 0.01, in 1/65536.
        const FALL: i32 = 655;
        self.start_last();
        let (part, kept, count) = (self.part(), self.kept(), self.count());
        let order = self.book().order;
        let is_voiced = self.sort == Sort::Voiced;
        let is_later = self.lost > 0;
        let last = &mut self.last;
        let tens = last.loud.map(|own| own >> 6);
        if self.is_new {
            last.filter = [0; ORDER];
        }
        // (Pulses are those of the quieter of its last two parts.)
        let level = |part_at: usize, by: i32| {
            let mut own = [0i32; FULL / PARTS];
            let from = part_at.saturating_mul(part);
            let pulses = self.pulses.get(from..).unwrap_or_default();
            for (to, own) in own.iter_mut().zip(pulses).take(part) {
                *to = clip(times(*own, by) >> 8);
            }
            loud(own.get(..part).unwrap_or_default())
        };
        let first = level(self.parts.saturating_sub(2), tens[0]);
        let second = level(self.parts.saturating_sub(1), tens[1]);
        let is_first = first.0.wrapping_shr(second.1) < second.0.wrapping_shr(first.1);
        let end = last.parts.saturating_sub(usize::from(is_first)).saturating_mul(last.part);
        let drawn = self.pulses.get(end.saturating_sub(DRAWN)..).unwrap_or_default();
        let pitch_left = *either(is_later, &PITCH_LEFT);
        let mut noise_left = *either(is_later, if is_voiced { &NOISE_VOICED } else { &NOISE_LEFT });
        duller_rounded(last.filter.get_mut(..order).unwrap_or_default(), DULL);
        let own_filter = last.filter;
        if self.lost == 0 {
            last.noise = 1 << 14;
            if is_voiced {
                let all = last.taps.iter().fold(last.noise, |all, own| all.wrapping_sub(*own));
                // (No less than a fifth.)
                last.noise = all.max(3277).wrapping_mul(last.keep) >> 14;
            } else {
                // (Less of it, the more the filter makes of it: to an eighth at most, and by 32 times at most.)
                let by = gain(&own_filter, order).clamp(1 << 22, 1 << 27).wrapping_shl(3);
                noise_left = times_half(by, noise_left) >> 14;
            }
        }
        let mut lag = round(last.lag, 8);
        let mut pitch = [0i32; 2 * FULL];
        let by = inverse(last.loud[1], 46).min(i32::MAX >> 1);
        let back = usize::try_from(lag).unwrap_or(0).saturating_add(TAPS / 2);
        let memory = pitch.get_mut(kept.saturating_sub(back)..kept).unwrap_or_default();
        let sound = self.sound.get(..kept).unwrap_or_default();
        leave(sound, &own_filter, order, |own| times_half(by, own), memory);
        let most = i32::try_from(self.rate).unwrap_or(0).wrapping_mul(18 << 8);
        for at in 0..self.parts {
            let from = kept.saturating_add(at.saturating_mul(part));
            let back = usize::try_from(lag).unwrap_or(0).saturating_add(TAPS / 2);
            for at in from..from.saturating_add(part) {
                let start = at.saturating_sub(back);
                let before = pitch.get(start..start.saturating_add(TAPS)).unwrap_or_default();
                let sum = before
                    .iter()
                    .rev()
                    .zip(&last.taps)
                    .fold(2i32, |all, (own, by)| all.wrapping_add(times_half(*own, *by)));
                last.seed = lot(last.seed);
                let pulse = usize::try_from((last.seed >> 25) & 127).unwrap_or(0);
                let pulse = drawn.get(pulse).copied().unwrap_or(0);
                let own = sum.wrapping_add(times_half(pulse, last.noise)).wrapping_shl(2);
                if let Some(to) = pitch.get_mut(at) {
                    *to = own;
                }
            }
            for own in &mut last.taps {
                *own = pitch_left.wrapping_mul(*own) >> 15;
            }
            last.noise = last.noise.wrapping_mul(noise_left) >> 15;
            last.lag = last.lag.wrapping_add(times_half(last.lag, FALL)).min(most);
            lag = round(last.lag, 8);
        }
        let from = kept.saturating_sub(ORDER);
        let all = pitch.get_mut(from..).unwrap_or_default();
        all.copy_from(&self.past);
        filter_on(all, &own_filter, order, count);
        for (to, own) in to.iter_mut().zip(all.iter().skip(ORDER)).take(count) {
            *to = clip(round(times(*own, tens[1]), 8));
        }
        self.past.copy_from(all.get(count..).unwrap_or_default());
        self.lag = lag;
        self.lost = self.lost.saturating_add(1);
        self.keep(to.get(..count).unwrap_or_default());
    }

    /// Learns the noise behind the voice, or adds it to a sound that is made for a missing frame.
    pub(crate) fn comfort(&mut self, plan: &Plan, to: &mut [i32]) {
        /// How fast it follows the shape, and the loudness: a quarter and a fourteenth, in 1/65536.
        const SHAPE: i32 = 16_348;
        const LOUD: i32 = 4634;
        /// It is no louder than the frame by more than 3 dB: 0.708, in 1/65536.
        const NEAR: i32 = 46_396;
        let order = self.book().order;
        let (part, parts, count) = (self.part(), self.parts, self.count());
        let own = &mut self.comfort;
        if own.rate != self.rate {
            let step = 32_767i32.checked_div(i32::try_from(order).unwrap_or(0).wrapping_add(1));
            for (to, at) in own.shape.iter_mut().zip(1..=ORDER).take(order) {
                *to = step.unwrap_or(0).wrapping_mul(i32::try_from(at).unwrap_or(0));
            }
            (own.loud, own.seed, own.rate) = (0, Self::default_seed(), self.rate);
        }
        if self.lost == 0 {
            // (Of the shorter filter the last six stay, which only the reference knows why; so the sound can be held against its.)
            own.past.iter_mut().take(order).for_each(|own| *own = 0);
            if self.sort != Sort::Quiet {
                return;
            }
            for (to, shape) in own.shape.iter_mut().zip(&self.shape).take(order) {
                *to = to.wrapping_add(times_half(shape.wrapping_sub(*to), SHAPE));
            }
            let mut loudest = (0, 0usize);
            for (at, loud) in (0..parts).zip(plan.loud) {
                if loud > loudest.0 {
                    loudest = (loud, at);
                }
            }
            let kept = part.saturating_mul(parts);
            let all = own.pulses.get_mut(..kept).unwrap_or_default();
            for at in (part..kept).rev() {
                let own = all.get(at.saturating_sub(part)).copied().unwrap_or(0);
                if let Some(to) = all.get_mut(at) {
                    *to = own;
                }
            }
            let from = loudest.1.saturating_mul(part);
            let new = self.pulses.get(from..from.saturating_add(part)).unwrap_or_default();
            all.copy_from(new);
            for loud in plan.loud.iter().take(parts) {
                own.loud = own.loud.wrapping_add(times_half(loud.wrapping_sub(own.loud), LOUD));
                if times(own.loud, NEAR) > *loud {
                    own.loud = *loud;
                }
            }
            return;
        }
        let heard = times(self.last.noise, self.last.loud[1]);
        // (What is left of its loudness beside that of the sound made.)
        let level = if heard >= 1 << 21 || own.loud > 1 << 23 {
            let square = |own: i32| (own >> 16).wrapping_mul(own >> 16);
            root(square(own.loud).wrapping_sub(square(heard).wrapping_shl(5))).wrapping_shl(16)
        } else {
            let square = |own: i32| times(own, own);
            root(square(own.loud).wrapping_sub(square(heard).wrapping_shl(5))).wrapping_shl(8)
        };
        // (Of so many pulses as are there, a power of two.)
        let mask = match count {
            0..127 => 63,
            127..255 => 127,
            _ => 255,
        };
        let mut all = [0i32; ORDER + FULL];
        all.copy_from(&own.past);
        for to in all.iter_mut().skip(ORDER).take(count) {
            own.seed = lot(own.seed);
            let at = usize::try_from((own.seed >> 24) & mask).unwrap_or(0);
            *to = own.pulses.get(at).copied().unwrap_or(0);
        }
        filter_on(&mut all, &filter(&own.shape, order), order, count);
        for (to, noise) in to.iter_mut().zip(all.iter().skip(ORDER)).take(count) {
            *to = clip(to.wrapping_add(clip(round(times(*noise, level >> 6), 8))));
        }
        own.past.copy_from(all.get(count..).unwrap_or_default());
    }

    fn default_seed() -> i32 {
        Comfort::default().seed
    }

    /// Lets the first frame after a gap begin as loud as what was made for the gap ended.
    pub(crate) fn join(&mut self, to: &mut [i32]) {
        if self.lost > 0 {
            self.last.made = Some(loud(to));
            return;
        }
        let Some((made, made_bits)) = self.last.made.take() else { return };
        let (mut own, bits) = loud(to);
        let made = made.wrapping_shr(bits.saturating_sub(made_bits));
        own = own.wrapping_shr(made_bits.saturating_sub(bits));
        if own <= made {
            return;
        }
        let empty = made.leading_zeros().saturating_sub(1);
        let above = made.wrapping_shl(empty);
        let below = own.wrapping_shr(24u32.saturating_sub(empty)).max(1);
        let mut by = root(above.checked_div(below).unwrap_or(0)).wrapping_shl(4);
        let count = i32::try_from(to.len()).unwrap_or(0);
        let step = (1i32 << 16).wrapping_sub(by).checked_div(count).unwrap_or(0).wrapping_shl(2);
        for to in to {
            *to = times_half(by, *to);
            by = by.wrapping_add(step);
            if by > 1 << 16 {
                break;
            }
        }
    }
}
