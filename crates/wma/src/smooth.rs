//! What makes a voice of few bits smooth: turns are made more alike, and what is between the tones of a filter is made softer.

use crate::transform::{real, single};
use crate::voice::{BLOCK, ORDER, Of};
use crate::{Error, grow, heard};
use std::f64::consts::{LN_10, PI};

/// Frequencies that how loud a filter is is looked at, but the lowest: half of a turn.
const HALF: usize = 64;
/// And with the lowest.
const ALL: usize = HALF + 1;
/// Steps of a whole turn.
const WHOLE: usize = HALF * 2;
/// Samples that the filter which makes it softer has. (With those of a block that is one less than a whole turn has steps.)
const TAPS: usize = 47;
/// How strong it can be.
const STRONGEST: u32 = 11;
/// How much louder a step of the softer filter is than the last, and how loud the 128th is.
const STEP: f64 = 1.033_166_3;
const LOUD: f64 = 1.071_575_6;
/// Such steps in ten times as loud, and what is taken off before they are counted.
const STEPS: f32 = 70.570_526;
const LESS: f32 = 0.0295;
/// How much of what there is between the loudest and the softest frequency is taken: where noise was told, and else.
const NOISY: f32 = 5.0 / 13.0;
const CLEAR: f32 = 5.0 / 14.7;
/// Steps of a quarter turn, in which the phase is told.
const QUARTER: f32 = 256.0;
/// How far a turn can be from what was told.
const NEAR: usize = 3;
/// How much of how loud it is comes from the samples before.
const SLOW: f32 = 0.99;
/// Above this level the lowest sounds are taken away.
const LOW: u32 = 8;
/// How: the filter that G.729 (ITU-T, 4.2.5) has for it.
const LOW_GAIN: f32 = 0.939_805_8;
const LOW_ZERO: (f32, f32) = (-1.999_97, 1.0);
const LOW_POLE: (f32, f32) = (-1.933_073_5, 0.935_892);

#[derive(Clone, Debug)]
pub(crate) struct Smooth {
    order: usize,
    /// How long a turn can be.
    turns: (usize, usize),
    is_level: bool,
    is_low: bool,
    /// How loud a frequency is by how loud the filter is there, from the loudest on.
    softer: [f32; HALF],
    /// The cosine of each step of a turn.
    waves: [f32; WHOLE],
    /// What the sound was fed with: as much as the longest turn has, and a block.
    fed: Vec<f32>,
    /// The end of the sound of the last block.
    before: [f32; ORDER],
    /// What goes on after the last block.
    after: [f32; TAPS],
    /// How much louder the last sample was made.
    louder: f32,
    low: (f32, f32),
}

fn dot(one: &[f32], two: &[f32]) -> f32 {
    one.iter().zip(two).fold(0.0, |all, (one, two)| all + one * two)
}

/// How much louder what is low is in a filter than what is high.
fn slant(own: &[f32]) -> f32 {
    let next = own.get(1..).unwrap_or_default();
    (own.first().copied().unwrap_or(0.0) + dot(own, next)) / (1.0 + dot(own, own))
}

/// Takes off so much of the value before each.
fn straighten(own: &mut [f32], by: f32) {
    let mut before = 0.0;
    for own in own {
        (*own, before) = (*own - by * before, *own);
    }
}

impl Smooth {
    pub(crate) fn new(flags: u32, order: usize, turns: (usize, usize)) -> Result<Self, Error> {
        let strength = flags.wrapping_shr(2) & 15;
        if strength > STRONGEST {
            return Err(Error::Unknown);
        }
        let mut own = Self {
            order,
            turns,
            is_level: flags & 0x40 != 0,
            is_low: flags.wrapping_shr(7) & 15 > LOW,
            softer: [0.0; HALF],
            waves: [0.0; WHOLE],
            fed: Vec::new(),
            before: [0.0; ORDER],
            after: [0.0; TAPS],
            louder: 0.0,
            low: (0.0, 0.0),
        };
        for (to, at) in own.softer.iter_mut().zip(0..HALF) {
            let part = (real(at) + 6.9) / real(HALF);
            *to = single(part.powf(0.025 * (f64::from(strength) + 1.0)));
        }
        for (to, at) in own.waves.iter_mut().zip(0..WHOLE) {
            *to = single((2.0 * PI * real(at) / real(WHOLE)).cos());
        }
        grow(&mut own.fed, turns.1.saturating_add(BLOCK), 0.0)?;
        Ok(own)
    }

    pub(crate) fn forget(&mut self) {
        self.fed.fill(0.0);
        self.before = [0.0; ORDER];
        self.after = [0.0; TAPS];
        self.louder = 0.0;
        self.low = (0.0, 0.0);
    }

    /// The cosine of so many steps, and the sine of them.
    #[inline]
    fn turn(&self, steps: usize) -> (f32, f32) {
        let of = |own: usize| self.waves.get(own & (WHOLE - 1)).copied().unwrap_or(0.0);
        // (A sine is a cosine that is a quarter of a turn behind.)
        (of(steps), of(steps.wrapping_add(WHOLE - WHOLE / 4)))
    }

    /// These frequencies but the lowest and the highest, at a place: as cosines, and as sines.
    fn sum(&self, own: &[f32; ALL], at: usize) -> (f32, f32) {
        let own = own.iter().zip(0..usize::MAX).take(HALF).skip(1);
        own.fold((0.0, 0.0), |all, (own, line)| {
            let (cosine, sine) = self.turn(at.wrapping_mul(line));
            (all.0 + own * cosine, all.1 + own * sine)
        })
    }

    /// Makes a block smooth, which comes after the samples that its filter needs.
    pub(crate) fn block(
        &mut self,
        from: &[f32],
        to: &mut [f32],
        filter: &[f32; ORDER],
        of: Of,
        turn: usize,
    ) {
        // What it was fed with, by the filter of its middle or its end.
        forward(&mut self.fed, BLOCK);
        let place = self.turns.1;
        for (to, own) in self.fed.iter_mut().skip(place).zip(from.windows(ORDER.saturating_add(1)))
        {
            if let Some((own, before)) = own.split_last() {
                *to = before.iter().rev().zip(filter).fold(*own, |all, (own, by)| all + own * by);
            }
        }
        let mut fed = [0.0; BLOCK];
        for (to, own) in fed.iter_mut().zip(self.fed.iter().skip(place)) {
            *to = *own;
        }
        if matches!(of, Of::Turns | Of::Pulses) {
            self.alike(&mut fed, turn);
        }
        // The same filter again, but the samples before it are those that are smooth.
        let mut sound = [0.0; ORDER + BLOCK];
        for (to, own) in sound.iter_mut().zip(self.before) {
            *to = own;
        }
        for (at, fed) in (0..).zip(fed) {
            if let Some((to, before)) =
                sound.get_mut(at..=ORDER.saturating_add(at)).and_then(<[f32]>::split_last_mut)
            {
                *to = before.iter().rev().zip(filter).fold(fed, |all, (own, by)| all - own * by);
            }
        }
        for (to, own) in self.before.iter_mut().zip(sound.iter().skip(BLOCK)) {
            *to = heard(*own);
        }
        let mut own = [0.0; BLOCK];
        for (to, own) in own.iter_mut().zip(sound.iter().skip(ORDER)) {
            *to = *own;
        }
        self.soften(&mut own, filter, of);
        self.level(&own, from.get(ORDER..).unwrap_or_default(), to);
        if self.is_low {
            for own in to {
                let (one, two) = self.low;
                let new = LOW_GAIN * *own - LOW_POLE.0 * one - LOW_POLE.1 * two;
                *own = new + LOW_ZERO.0 * one + LOW_ZERO.1 * two;
                self.low = (heard(new), one);
            }
        }
    }

    /// Makes a block more like the turn before it that it is most like.
    fn alike(&self, own: &mut [f32; BLOCK], turn: usize) {
        let place = self.turns.1;
        let (least, most) =
            (turn.saturating_sub(NEAR).max(self.turns.0), turn.saturating_add(NEAR).min(place));
        let (mut best, mut most_alike) = (None, 0.0);
        for back in least..=most {
            let before = self.fed.get(place.saturating_sub(back)..).unwrap_or_default();
            let alike = dot(own, before);
            if alike > most_alike {
                (best, most_alike) = (Some(before), alike);
            }
        }
        let Some(best) = best else { return };
        let all = dot(best, best.get(..BLOCK).unwrap_or(best));
        if all <= 0.0 {
            return;
        }
        let by = if most_alike <= all { all / (all + 0.6 * most_alike) } else { 0.625 };
        for (own, before) in own.iter_mut().zip(best) {
            *own = before + by * (*own - before);
        }
    }

    /// Makes softer what is between the tones of this filter.
    fn soften(&mut self, own: &mut [f32; BLOCK], filter: &[f32; ORDER], of: Of) {
        let mut after = [0.0; TAPS];
        if of != Of::Still {
            let taps = self.softer(filter, of);
            let mut all = [0.0; BLOCK + TAPS];
            for (at, own) in (0..).zip(own.iter()) {
                for (to, by) in all.iter_mut().skip(at).zip(taps) {
                    *to += own * by;
                }
            }
            for (to, from) in own.iter_mut().zip(all) {
                *to = from;
            }
            for (to, from) in after.iter_mut().zip(all.iter().skip(BLOCK)) {
                *to = heard(*from);
            }
        }
        for (to, own) in own.iter_mut().zip(self.after) {
            *to += own;
        }
        self.after = after;
    }

    /// The filter that does it.
    fn softer(&self, filter: &[f32; ORDER], of: Of) -> [f32; TAPS] {
        // How loud each frequency is in the filter: made more level first, and turned round.
        let mut own = [0.0; ORDER + 2];
        own[0] = 1.0;
        let filter = filter.get(..self.order).unwrap_or(filter);
        for (to, from) in own.iter_mut().skip(1).zip(filter) {
            *to = *from;
        }
        let count = filter.len().saturating_add(2);
        straighten(own.get_mut(..count).unwrap_or_default(), 0.7 * slant(filter));
        let mut loud = [0.0f32; ALL];
        // (From a thousand million million times softer to as much louder, if a filter is all of that.)
        let (mut least, mut most) = (15.0f32, -15.0f32);
        for (to, at) in loud.iter_mut().zip(0..usize::MAX) {
            let (mut one, mut two) = (0.0, 0.0);
            for (own, tap) in own.iter().zip(0..usize::MAX).take(count) {
                let (cosine, sine) = self.turn(at.wrapping_mul(tap));
                one += own * cosine;
                two += own * sine;
            }
            *to = (one * one + two * two).log10();
            (least, most) = (least.min(*to), most.max(*to));
        }
        let range = most - least;
        let part = range * if of == Of::Noise { NOISY } else { CLEAR };
        let each = real(HALF) / f64::from(range);
        // How loud each is to be, and that as a wave: by it the phase is told that has no delay.
        let angle = part * single(8.0 * LN_10 / PI);
        let mut gains = [0.0; ALL];
        for (loud, gain) in loud.iter_mut().zip(&mut gains) {
            let at = place(f64::from(most - *loud) * each - 1.0, HALF.saturating_sub(1));
            let soft = self.softer.get(at).copied().unwrap_or(0.0);
            let steps = ((soft * part - LESS) * STEPS).max(0.0).trunc();
            *gain = single(LOUD * STEP.powf(f64::from(steps) - 127.0));
            *loud = angle * soft;
        }
        let ends = (loud[0] * 0.5, loud[HALF] * 0.5);
        let mut waves = [0.0; ALL];
        for (to, at) in waves.iter_mut().zip(0..usize::MAX) {
            *to = ends.0 + turned(at, ends.1) + self.sum(&loud, at).0;
        }
        let mut lines = [(0.0, 0.0); ALL];
        for ((to, at), gain) in lines.iter_mut().zip(0..usize::MAX).zip(gains) {
            let steps = turned(at, waves[HALF]) - 2.0 * self.sum(&waves, at).1;
            let steps = steps.trunc().clamp(1.0 - QUARTER, QUARTER - 1.0);
            let angle = f64::from((steps.abs() + 0.5) / QUARTER) * PI / 2.0;
            // (0 is one that is more than nothing, whatever its sign.)
            let way = if steps < 0.0 { -gain } else { gain };
            *to = (gain * single(angle.cos()), way * single(angle.sin()));
        }
        let (plain, turning) = (lines.map(|own| own.0), lines.map(|own| own.1));
        let mut taps = [0.0; TAPS];
        for (to, at) in taps.iter_mut().zip(0..usize::MAX) {
            let all = self.sum(&plain, at).0 - self.sum(&turning, at).1;
            *to = f32::midpoint(plain[0], turned(at, plain[HALF])) + all;
        }
        if self.is_level {
            let [own @ .., end] = &mut taps;
            *end = 0.0;
            let by = -1.8 * slant(own);
            straighten(&mut taps, by);
        }
        let by = 1.0 / dot(&taps, &taps).sqrt();
        taps.map(|own| heard(own * by))
    }

    /// Makes it as loud as it was, slowly.
    fn level(&mut self, own: &[f32; BLOCK], was: &[f32], to: &mut [f32]) {
        let loud = |own: &[f32]| own.iter().fold(0.0f32, |all, own| all + own.abs());
        let (now, was) = (loud(own), loud(was));
        let by = if now == 0.0 { 0.0 } else { (1.0 - SLOW) * was / now };
        for (to, own) in to.iter_mut().zip(own) {
            self.louder = SLOW * self.louder + by;
            *to = own * self.louder;
        }
        self.louder = heard(self.louder);
    }
}

/// The highest frequency: each second sample is the other way round.
fn turned(at: usize, own: f32) -> f32 {
    if at & 1 == 0 { own } else { -own }
}

/// The nearest whole number, from 0 to the last.
fn place(own: f64, last: usize) -> usize {
    (0..last)
        .take_while(|at| own.round_ties_even() > real(*at))
        .last()
        .map_or(0, |own| own.saturating_add(1))
}

/// Moves all so many places to the front. What was at the end stays there too.
pub(crate) fn forward(own: &mut [f32], by: usize) {
    for at in 0..own.len().saturating_sub(by) {
        let next = own.get(at.wrapping_add(by)).copied().unwrap_or(0.0);
        if let Some(to) = own.get_mut(at) {
            *to = next;
        }
    }
}
