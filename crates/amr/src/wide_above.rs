//! From what is in the throat to what is heard: wide AMR makes 12800 samples a second and gives 16000, and has noise above 6.4 kHz.

use crate::ops::{
    by_root, high, less, low, more, mult, norm16, norm32, part, random, round, split, squared,
    twice, up, up32, upper,
};
use crate::wide::{Filter, HIGH, M2385, ORDER, PART, cosines, filter};
use crate::wide_numbers::{HIGH_BAND, LOUD, LOW_PASS, UP};

/// Samples of a part as they are heard.
const HEARD: usize = 80;

/// The sum of products, up as far as it can go; and how many bits it has before the point.
pub(crate) fn dot(one: &[i16], other: &[i16]) -> (i32, i16) {
    let sum = one.iter().zip(other).fold(1, |sum, (one, other)| more(sum, *one, *other));
    let by = norm32(sum);
    (up32(sum, by), 30i16.saturating_sub(by))
}

/// Takes away what is below a frequency: with two samples before, and the last two that it made, of 32 bits.
#[derive(Clone, Copy, Debug)]
struct Low {
    own: [i16; 2],
    made: [(i16, i16); 2],
}

impl Low {
    /// Before the first sample: silence.
    const NEW: Self = Self { own: [0; 2], made: [(0, 0); 2] };

    /// The next. `by` has how much of each it is made of: samples (the first and the third the same), and those that it made.
    fn next(&mut self, own: i16, [first, second]: [i16; 2], made: [i16; 2], bits: i16) -> i32 {
        let [one, two] = self.made;
        let sum = more(more(1 << 14, one.1, made[0]), two.1, made[1]).wrapping_shr(15);
        let sum = more(more(sum, one.0, made[0]), two.0, made[1]);
        let sum = more(more(more(sum, own, first), self.own[0], second), self.own[1], first);
        let sum = up32(sum, bits);
        self.own = [own, self.own[0]];
        self.made = [split(sum), one];
        sum
    }
}

/// Brings sound through the throat and to 16000 samples a second.
#[derive(Clone, Debug)]
pub(crate) struct Upward {
    /// The last samples in the throat, in two halves.
    held: [(i16, i16); ORDER],
    last: i16,
    low: Low,
    before: [i16; 24],
    /// The part at 12800 samples a second.
    pub(crate) own: [i16; PART],
}

impl Upward {
    /// Before the first part: silence.
    pub(crate) const NEW: Self =
        Self { held: [(0, 0); ORDER], last: 0, low: Low::NEW, before: [0; 24], own: [0; PART] };

    /// A part, which is up by so many bits.
    pub(crate) fn run(&mut self, by: &Filter, wave: &[i16; PART], bits: i16) -> [i16; HEARD] {
        /// How much of the last sample stays: what a sender took away of it (0.68, of 2^14).
        const STAYS: i16 = 11141;
        /// 50 Hz.
        const SAMPLES: [i16; 2] = [4053, -8106];
        const MADE: [i16; 2] = [16211, -8021];
        let room = norm16(by[0]).saturating_add(1);
        let first = up(by[0], (-4i16).saturating_sub(bits));
        for (to, wave) in self.own.iter_mut().zip(wave) {
            let taps = || self.held.iter().rev().zip(by.iter().skip(1));
            let sum = taps().fold(0, |sum, (own, by)| less(sum, own.1, *by)).wrapping_shr(12);
            let sum = taps().fold(more(sum, *wave, first), |sum, (own, by)| less(sum, own.0, *by));
            let sum = up32(sum, room);
            let one = high(sum);
            let other = low(less(sum.wrapping_shr(4), one, 2048));
            self.held.rotate_left(1);
            self.held[ORDER - 1] = (one, other);
            let sum = up32(more(upper(one), other, 8), 3);
            self.last = round(up32(more(sum, self.last, STAYS), 1));
            *to = round(up32(self.low.next(self.last, SAMPLES, MADE, 2), 1));
        }
        self.upward()
    }

    /// Five samples for four.
    fn upward(&mut self) -> [i16; HEARD] {
        let mut all = [0; 24 + PART];
        for (to, own) in all.iter_mut().zip(self.before.iter().chain(&self.own)) {
            *to = *own;
        }
        self.before = all.last_chunk().copied().unwrap_or([0; 24]);
        let mut to = [0; HEARD];
        for (to, at) in to.iter_mut().zip((0usize..4 * HEARD).step_by(4)) {
            let near = all.iter().skip((at / 5).saturating_add(1));
            let taps = UP.iter().skip(4usize.saturating_sub(at % 5)).step_by(5);
            let sum = near.zip(taps).fold(0, |sum, (own, by)| more(sum, *own, *by));
            *to = round(up32(sum, 1));
        }
        to
    }
}

/// What noise above is made from.
pub(crate) struct Below<'a> {
    pub(crate) mode: usize,
    /// The part before it is in the throat, and by how many bits that is up.
    pub(crate) wave: &'a [i16; PART],
    pub(crate) up: i16,
    /// The part as it is heard, at 12800 samples a second.
    pub(crate) own: &'a [i16; PART],
    pub(crate) is_quiet: bool,
    /// How loud what is above is, where that is told.
    pub(crate) loud: Option<usize>,
    pub(crate) filter: &'a Filter,
    /// The frequencies, in the slowest mode.
    pub(crate) lines: Option<&'a [i16; ORDER]>,
}

/// The noise above 6.4 kHz.
#[derive(Clone, Debug)]
pub(crate) struct Above {
    seed: i16,
    low: Low,
    held: [i16; HIGH],
    band: [i16; 30],
    pass: [i16; 30],
}

impl Above {
    /// Before the first part: silence, and the number that the noise begins with (TS 26.190, 6.3.1).
    pub(crate) const NEW: Self =
        Self { seed: 21845, low: Low::NEW, held: [0; HIGH], band: [0; 30], pass: [0; 30] };

    /// Only sixteen of the samples in the throat are there.
    pub(crate) fn shorten(&mut self) {
        for own in self.held.iter_mut().take(HIGH - ORDER) {
            *own = 0;
        }
    }

    /// Adds a part.
    pub(crate) fn add(&mut self, of: &Below<'_>, to: &mut [i16; HEARD]) {
        /// How much of a throat's peaks stays, of 2^15: 0.9 of those that are made for it, 0.6 of those from below.
        const OWN: i16 = 29491;
        const FROM_BELOW: i16 = 19661;
        let mut own = self.noise(of);
        let gain = self.gain(of);
        match of.loud.and_then(|at| LOUD.get(at)) {
            Some(gain) => own = own.map(|own| up(mult(own, *gain), 1)),
            None => own = own.map(|own| mult(own, gain)),
        }
        if let Some(lines) = of.lines {
            let all = flatter(&filter(&cosines(&higher(lines)), false), OWN, HIGH);
            self.throat(&all, HIGH, &mut own);
        } else {
            self.throat(&flatter(of.filter, FROM_BELOW, ORDER), ORDER, &mut own);
        }
        pass(&mut own.map(|own| own.wrapping_shr(2)), &mut self.band, &HIGH_BAND, &mut own);
        if of.mode == M2385 {
            let mut last = own;
            pass(&mut last, &mut self.pass, &LOW_PASS, &mut own);
        }
        for (to, own) in to.iter_mut().zip(own) {
            *to = to.saturating_add(own);
        }
    }

    /// Noise that is as loud as the part is before the throat.
    fn noise(&mut self, of: &Below<'_>) -> [i16; HEARD] {
        let mut own = [0; HEARD];
        own.fill_with(|| random(&mut self.seed).wrapping_shr(3));
        let wave = of.wave.map(|own| round(up32(upper(own), -3)));
        let (sum, by) = dot(&wave, &wave);
        let by = by.saturating_sub(of.up.saturating_sub(3).saturating_mul(2));
        let (own_sum, mut own_by) = dot(&own, &own);
        let (mut loud, most) = (high(own_sum), high(sum));
        if loud > most {
            loud = loud.wrapping_shr(1);
            own_by = own_by.saturating_add(1);
        }
        let (gain, by) = by_root(upper(part(loud, most)), own_by.saturating_sub(by));
        let gain = high(up32(gain, by.saturating_add(1)));
        own.map(|own| mult(own, gain))
    }

    /// How much of that is above: the less the more of the sound is low.
    fn gain(&mut self, of: &Below<'_>) -> i16 {
        /// 400 Hz.
        const SAMPLES: [i16; 2] = [915, -1830];
        const MADE: [i16; 2] = [29280, -14160];
        /// No less than a tenth. While nobody speaks, 1.25 times as much.
        const LEAST: i16 = 3277;
        const QUIET: i16 = 20480;
        let own = of.own.map(|own| round(self.low.next(own, SAMPLES, MADE, 1)));
        let sum = own.iter().fold(1, |sum, own| more(sum, *own, *own));
        let next = own.iter().zip(own.iter().skip(1));
        let next = next.fold(1, |sum, (own, next)| more(sum, *own, *next));
        let by = norm32(sum);
        let tilt = part(high(up32(next, by)), high(up32(sum, by)));
        let gain = i16::MAX.saturating_sub(tilt);
        let gain = if of.is_quiet { up(mult(gain, QUIET), 1) } else { gain };
        let gain = mult(i16::MAX, gain);
        if gain == 0 { LEAST } else { gain.saturating_add(1).max(LEAST) }
    }

    fn throat(&mut self, by: &Filter, order: usize, own: &mut [i16; HEARD]) {
        let room = norm16(by[0]).saturating_add(1);
        let first = by[0].wrapping_shr(1);
        for own in own {
            let taps = self.held.iter().rev().zip(by.iter().skip(1)).take(order);
            let sum = taps.fold(twice(*own, first), |sum, (own, by)| less(sum, *own, *by));
            *own = round(up32(sum, room));
            // (A shorter one leaves alone what only the longer one needs.)
            self.held
                .iter_mut()
                .skip(HIGH.saturating_sub(order))
                .rev()
                .fold(*own, |next, held| std::mem::replace(held, next));
        }
    }
}

/// Sound through a filter of 31 places.
fn pass(own: &mut [i16; HEARD], before: &mut [i16; 30], by: &[i16; 31], to: &mut [i16; HEARD]) {
    let mut all = [0; 30 + HEARD];
    for (to, own) in all.iter_mut().zip(before.iter().chain(own.iter())) {
        *to = *own;
    }
    *before = all.last_chunk().copied().unwrap_or([0; 30]);
    for (to, near) in to.iter_mut().zip(all.array_windows::<31>()) {
        *to = round(near.iter().zip(by).fold(0, |sum, (own, by)| more(sum, *own, *by)));
    }
}

/// A filter with its peaks less.
fn flatter(own: &Filter, by: i16, order: usize) -> Filter {
    let mut to = *own;
    let mut now = by;
    for to in to.iter_mut().skip(1).take(order) {
        *to = round(twice(*to, now));
        now = round(twice(now, by));
    }
    to
}

/// Twenty frequencies up to 8000 Hz, where sixteen up to 6400 are told: how far they are from each other goes on as it was.
fn higher(own: &[i16; ORDER]) -> [i16; HIGH] {
    /// One by twelve, of 2^15.
    const TWELFTH: i16 = 2731;
    /// The highest is where the first ones let expect, but not above 7600 Hz (of 6400 as 2^14).
    const EXPECTED: i16 = 20390;
    const HIGHEST: i16 = 19456;
    const SIXTH: i16 = 5461;
    /// Two of them are together so far from each other: 500 Hz.
    const GAP: i16 = 1280;
    /// From 6400 to 8000 Hz.
    const RATE: i16 = 26214;
    let mut to = [0; HIGH];
    for (to, own) in to.iter_mut().zip(own) {
        *to = *own;
    }
    to[HIGH - 1] = own[ORDER - 1];
    let mut far = [0i16; ORDER - 2];
    for (far, near) in far.iter_mut().zip(own.array_windows::<2>()) {
        *far = near[1].saturating_sub(near[0]);
    }
    let mean = round(far.iter().skip(2).fold(0, |sum, own| more(sum, *own, TWELFTH)));
    let by = norm16(far.iter().fold(0, |most, own| (*own).max(most)));
    let mean = up(mean, by);
    let far = far.map(|own| up(own, by).saturating_sub(mean));
    let like = |back: usize| {
        let before = far.iter().skip(7usize.saturating_sub(back));
        far.iter().skip(7).zip(before).fold(0i32, |sum, (own, before)| {
            sum.saturating_add(squared(split(twice(*own, *before))))
        })
    };
    let (two, three, four) = (like(2), like(3), like(4));
    let (back, most) = if two > three { (1, two) } else { (2, three) };
    let back = if four > most { 3 } else { back };
    let own = |to: &[i16; HIGH], at: usize| to.get(at).copied().unwrap_or(0);
    for at in ORDER - 1..HIGH - 1 {
        let before = at.saturating_sub(back);
        let step = own(&to, before.saturating_sub(1));
        let step = step.saturating_sub(own(&to, before.saturating_sub(2)));
        let new = own(&to, at.saturating_sub(1)).saturating_add(step);
        if let Some(to) = to.get_mut(at) {
            *to = new;
        }
    }
    let last = to[ORDER - 2];
    let most = mult(to[2].saturating_sub(to[4].saturating_add(to[3])), SIXTH);
    let most = most.saturating_add(EXPECTED).min(HIGHEST).saturating_sub(last);
    let now = to[HIGH - 2].saturating_sub(last);
    let (most_by, now_by) = (norm16(most).saturating_sub(1), norm16(now));
    let by = part(up(most, most_by), up(now, now_by));
    let bits = now_by.saturating_sub(most_by);
    let mut steps = [0i16; 4];
    for (step, near) in steps.iter_mut().zip(to.array_windows::<2>().skip(ORDER - 2)) {
        *step = up(mult(near[1].saturating_sub(near[0]), by), bits);
    }
    for at in 1..4usize {
        let before = at.saturating_sub(1);
        let own = |at: usize| steps.get(at).copied().unwrap_or(0);
        let (one, two) = (own(before), own(at));
        if two.saturating_add(one).saturating_sub(GAP) < 0 {
            let (at, own) = if two > one { (before, two) } else { (at, one) };
            if let Some(to) = steps.get_mut(at) {
                *to = GAP.saturating_sub(own);
            }
        }
    }
    let mut now = last;
    for (to, step) in to.iter_mut().skip(ORDER - 1).zip(steps) {
        now = now.saturating_add(step);
        *to = now;
    }
    for to in to.iter_mut().take(HIGH - 1) {
        *to = mult(*to, RATE);
    }
    to
}
