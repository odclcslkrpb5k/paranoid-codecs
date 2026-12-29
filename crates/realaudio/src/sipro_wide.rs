//! The kind of Sipro's sound that has 16,000 samples a second: 20 bytes for a hundredth of one, in two parts.

use crate::sipro::{
    BEFORE, Bits, FAINT, GAP, UNIT, echo, factor, faded, half, move_on, power, sound,
};
use crate::sipro_numbers::{
    WIDE_1, WIDE_2, WIDE_3, WIDE_4, WIDE_5, WIDE_GAINS, WIDE_MEAN, WIDE_THIRDS,
};
use crate::{LOUDEST, narrow};
use std::f64::consts::PI;
use std::mem::replace;

/// Bytes of a frame.
pub(crate) const SIZE: usize = 20;
/// Coefficients of a filter, and lines.
const ORDER: usize = 16;
/// Samples of a part.
const PART: usize = 80;
/// Samples of a frame.
const LONG: usize = 2 * PART;
/// Samples before a part that an echo can reach: 282, and ten for what lies between two samples.
const PAST: usize = 292;
/// Those with the part.
const HELD: usize = PAST + PART;
/// How much of what the frame before had is in its lines: a bit says which.
const KEEP: [f64; 2] = [0.12, 0.5];
/// How much of the echo a part has.
const ECHOES: [f64; 16] =
    [0.0, 0.2, 0.4, 0.5, 0.6, 0.7, 0.75, 0.8, 0.85, 0.9, 0.95, 1.0, 1.05, 1.1, 1.15, 1.2];
/// How loud the last two parts were, the newest first: what each counts for the next.
const EXPECT: [f64; 2] = [0.8, 0.6];
/// How loud pulses are if nothing is expected, in decibels.
const LOUD: f64 = 19.0;
/// The echo that a part has before the first, in samples.
const LAG: usize = 180;
/// Coefficients of the filter after the sound are smaller by this, once more than the one before.
const AFTER: f64 = 0.5;
/// Samples in which one such filter takes over from the last.
const CHANGE: usize = 30;

/// The coefficients of the lines' cosines.
fn filter(lines: &[f64; ORDER]) -> [f64; ORDER] {
    let (even, odd) = (half(lines.iter()), half(lines.iter().skip(1)));
    let mut own = [0.0; ORDER];
    let mut to = own.iter_mut();
    let sums = even.iter().skip(1).zip(&even).map(|(own, last)| own + last);
    let less = odd.iter().skip(1).zip(&odd).map(|(own, last)| own - last);
    for (sum, less) in sums.zip(less) {
        if let (Some(low), Some(high)) = (to.next(), to.next_back()) {
            (*low, *high) = (f64::midpoint(sum, less), 0.5 * (sum - less));
        }
    }
    own
}

#[derive(Clone, Debug)]
pub(crate) struct Wide {
    /// What the last frame's lines had without what was before it.
    near: [f64; ORDER],
    /// The cosines of its lines.
    lines: [f64; ORDER],
    /// Pulses and echoes, the newest last.
    held: [f64; HELD],
    lag: usize,
    expect: [f64; 2],
    past: [f64; ORDER],
    /// The filters after the sound, of the last frame but one and of the last: each frame is heard through those before it.
    after: [[f64; ORDER]; 2],
    heard: [f64; ORDER],
    own: [f32; LONG],
}

impl Wide {
    pub(crate) fn new() -> Self {
        let mut angle = 0.0;
        Self {
            near: [0.0; ORDER],
            // (All as far from each other: no filter at all.)
            lines: [(); ORDER].map(|()| {
                angle += PI / 17.0;
                f64::cos(angle)
            }),
            held: [0.0; HELD],
            lag: LAG,
            expect: [BEFORE; 2],
            past: [0.0; ORDER],
            after: [[0.0; ORDER]; 2],
            heard: [0.0; ORDER],
            own: [0.0; LONG],
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new();
    }

    /// The sound of a frame. False if some of it is not what it was.
    pub(crate) fn frame(&mut self, frame: &[u8]) -> (&[f32], bool) {
        if frame.len() != SIZE {
            self.own.fill(0.0);
            return (&self.own, false);
        }
        let mut bits = Bits::new(frame);
        let lines = self.told(&mut bits);
        let mut mixed = replace(&mut self.lines, lines);
        for (to, new) in mixed.iter_mut().zip(&lines) {
            *to = 0.5 * (*to + new);
        }
        let filters = [filter(&mixed), filter(&lines)];
        let mut own = [0.0; LONG];
        for ((part, filter), is_first) in
            own.as_chunks_mut::<PART>().0.iter_mut().zip(&filters).zip([true, false])
        {
            self.part(&mut bits, is_first);
            for (to, held) in part.iter_mut().zip(self.held.iter().skip(PAST)) {
                *to = *held;
            }
            sound(filter, &mut self.past, part);
        }
        let [older, last] = self.after;
        let mut before = [0.0; CHANGE];
        for (to, own) in before.iter_mut().zip(&own) {
            *to = *own;
        }
        sound(&older, &mut self.heard.clone(), &mut before);
        sound(&last, &mut self.heard, &mut own);
        let mut share = 0.0;
        for (to, before) in own.iter_mut().zip(&before) {
            *to = before + share * (*to - before);
            share += 1.0 / 30.0;
        }
        let [_, new] = &filters;
        self.after = [last, faded(new, AFTER)];
        for (to, own) in self.own.iter_mut().zip(&own) {
            *to = narrow(*own);
        }
        // (No encoder makes sound that grows beyond all measure. What comes after it is not to suffer.)
        let is_good = self.own.iter().all(|own| own.abs() < LOUDEST);
        if !is_good {
            self.reset();
        }
        (&self.own, is_good)
    }

    /// A frame's lines, as cosines.
    fn told(&mut self, bits: &mut Bits<'_>) -> [f64; ORDER] {
        let keep = if bits.take(1) == 0 { KEEP[0] } else { KEEP[1] };
        let threes = [
            WIDE_1.get(bits.take(7)),
            WIDE_2.get(bits.take(8)),
            WIDE_3.get(bits.take(7)),
            WIDE_4.get(bits.take(7)),
        ];
        let threes = threes.iter().flat_map(|own| own.copied().unwrap_or_default());
        let four = WIDE_5.get(bits.take(7)).copied().unwrap_or_default();
        let mut own = [0.0; ORDER];
        for (to, told) in own.iter_mut().zip(threes.chain(four)) {
            *to = told;
        }
        let last = replace(&mut self.near, own);
        let mut before = 0.0f64;
        for ((to, last), mean) in own.iter_mut().zip(&last).zip(&WIDE_MEAN) {
            before = ((1.0 - keep) * *to + keep * last + mean).max(before + GAP / 2.0);
            *to = before.cos();
        }
        own
    }

    /// The pulses and the echo of a part.
    fn part(&mut self, bits: &mut Bits<'_>, is_first: bool) {
        // (The second echo is told as how far it is from the first.)
        let thirds = if is_first {
            let told = bits.take(9);
            if told < 390 { told.wrapping_add(88) } else { told.wrapping_mul(3).wrapping_sub(690) }
        } else {
            let told = bits.take(6);
            let least = self.lag.saturating_sub(10).clamp(30, 262).wrapping_mul(3);
            if told < 62 {
                least.wrapping_add(told).wrapping_sub(2)
            } else {
                self.lag.wrapping_mul(3)
            }
        };
        self.lag = thirds.wrapping_add(1) / 3;
        move_on(&mut self.held, PART);
        echo::<PART>(&mut self.held, thirds, &WIDE_THIRDS, 1.0);
        let echo = ECHOES.get(bits.take(4)).copied().unwrap_or(0.0);
        let mut pulses = [0.0; PART];
        for track in 0..5usize {
            let place = |own: usize| (own & 15).wrapping_mul(5).wrapping_add(track);
            let (second, first) = (bits.take(4), bits.take(5));
            let is_down = first > 15;
            let (first, second) = (place(first), place(second));
            // (Their order says whether they go the same way. Each comes again after the echo's time.)
            for (place, is_down) in [(first, is_down), (second, is_down != (second < first))] {
                let mut size = if is_down { -1.0 } else { 1.0 };
                for to in pulses.iter_mut().skip(place).step_by(self.lag.max(1)) {
                    *to += size;
                    size *= echo.min(1.0);
                }
            }
        }
        let gain = WIDE_GAINS.get(bits.take(5)).copied().unwrap_or(0.0);
        let expect = self.expect.iter().zip(&EXPECT).fold(LOUD, |all, (own, by)| all + own * by);
        let mean = (FAINT + power(&pulses)) / 80.0;
        let gain_now = gain * factor(expect - UNIT) / mean.sqrt();
        let [last, _] = self.expect;
        self.expect = [20.0 * gain.log10(), last];
        for (held, pulse) in self.held.iter_mut().skip(PAST).zip(&pulses) {
            *held = echo * *held + gain_now * pulse;
        }
    }
}
