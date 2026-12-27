//! Lines to sound: the transform, the filter that brings out a pitch, and the one that raises low sounds again (RFC 6716, 4.3.7).

use crate::numbers::WINDOW;
use crate::packet::SHORT;
use crate::{OutOfMemory, grow};
use std::f64::consts::PI;

/// A number of two parts.
type Pair = (f32, f32);

/// Pairs of the largest fast transform.
const PAIRS: usize = 480;
/// Steps of the largest one: 480 is 4 * 4 * 5 * 3 * 2.
const STEPS: usize = 5;
/// Samples of the sound before that are kept: a pitch goes back 1,024 at the most.
pub(crate) const KEPT: usize = 2048;
/// Samples that a block has in common with the next.
pub(crate) const OVERLAP: usize = SHORT;
/// Half of them: so many are not ready.
pub(crate) const HALF: usize = OVERLAP / 2;
/// The shortest pitch that is brought out.
const SHORTEST: usize = 15;

/// To 32 bits.
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
pub(crate) fn single(own: f64) -> f32 {
    own as f32
}

fn real(own: usize) -> f64 {
    u32::try_from(own).map_or(0.0, f64::from)
}

/// The cosine and the sine of a part of a whole turn.
fn turn(part: f64) -> Pair {
    let (sine, cosine) = (2.0 * PI * part).sin_cos();
    (single(cosine), single(sine))
}
#[inline]
fn times(one: Pair, other: Pair) -> Pair {
    (one.0 * other.0 - one.1 * other.1, one.1 * other.0 + one.0 * other.1)
}

#[inline]
fn plus(one: Pair, other: Pair) -> Pair {
    (one.0 + other.0, one.1 + other.1)
}

#[inline]
fn less(one: Pair, other: Pair) -> Pair {
    (one.0 - other.0, one.1 - other.1)
}

/// The transform of as many values as its table is for: a number that is twice a product of 2, 3, 4 and 5.
///
/// `y[n] = sum of x[k] * cos(pi / N * (n + 1/2) * (k + 1/2))`. Done twice, it gives `N / 2` times what there was.
#[derive(Clone, Debug)]
pub(crate) struct Cosines {
    count: usize,
    /// By how much the pairs are turned before and after.
    around: Vec<Pair>,
    /// Turns of the fast transform: of each step those of its places, for each of its parts but the first.
    turns: Vec<Pair>,
}

impl Cosines {
    pub(crate) fn new(count: usize) -> Result<Self, OutOfMemory> {
        let half = count.wrapping_shr(1);
        let (mut around, mut turns) = (Vec::new(), Vec::new());
        grow(&mut around, half, (0.0, 0.0))?;
        for (at, to) in (0..half).zip(&mut around) {
            *to = turn(-(8.0 * real(at) + 1.0) / (16.0 * real(count)));
        }
        // (Each step has what it has more than the next one: all but one together.)
        grow(&mut turns, half.saturating_sub(1), (0.0, 0.0))?;
        let mut places = turns.iter_mut();
        let mut left = half;
        for radix in radices(half) {
            let parts = left.checked_div(radix).unwrap_or(0);
            for at in 0..parts {
                for (part, to) in (1..radix).zip(places.by_ref()) {
                    *to = turn(-real(at.wrapping_mul(part)) / real(left));
                }
            }
            left = parts;
        }
        Ok(Self { count, around, turns })
    }

    /// Makes `values` their transform.
    pub(crate) fn turn(&self, values: &mut [f32]) {
        let Some(values) = values.get_mut(..self.count) else { return };
        let half = self.count.wrapping_shr(1);
        let mut one = [(0.0, 0.0); PAIRS];
        let mut two = [(0.0, 0.0); PAIRS];
        let (Some(mut from), Some(mut to)) = (one.get_mut(..half), two.get_mut(..half)) else {
            return;
        };
        let ends = values.as_chunks::<2>().0;
        let pairs = ends.iter().zip(ends.iter().rev());
        for ((own, ([even, _], [_, odd])), by) in from.iter_mut().zip(pairs).zip(&self.around) {
            *own = times((*even, *odd), *by);
        }
        let mut turns = self.turns.as_slice();
        let (mut left, mut span) = (half, 1usize);
        for radix in radices(half) {
            let parts = left.checked_div(radix).unwrap_or(0);
            let count = parts.saturating_mul(radix.saturating_sub(1));
            let (own, rest) = turns.split_at_checked(count).unwrap_or_default();
            match radix {
                5 => step::<5>(from, to, own, span, five),
                4 => step::<4>(from, to, own, span, four),
                3 => step::<3>(from, to, own, span, three),
                _ => step::<2>(from, to, own, span, two_of),
            }
            (turns, left, span) = (rest, parts, span.saturating_mul(radix));
            (from, to) = (to, from);
        }
        // (The odd ones are there from the last on.)
        for (at, (own, by)) in (0..self.count).zip(from.iter().zip(&self.around)) {
            let own = times(*own, *by);
            let even = at.wrapping_mul(2);
            if let Some(to) = values.get_mut(even) {
                *to = own.0;
            }
            if let Some(to) = values.get_mut(self.count.wrapping_sub(1).wrapping_sub(even)) {
                *to = -own.1;
            }
        }
    }
}

/// What a length is a product of, in the order of the steps.
fn radices(count: usize) -> impl Iterator<Item = usize> {
    let mut left = count;
    (0..STEPS).map_while(move |_| {
        let own = [4, 5, 3, 2].into_iter().find(|own| left.checked_rem(*own) == Some(0))?;
        left = left.checked_div(own).unwrap_or(0);
        Some(own)
    })
}

/// One step of the fast transform: `span` transforms next to each other, whose values are `R` apart after it, and as far as they can be
/// from each other before.
#[inline]
fn step<const R: usize>(
    from: &[Pair],
    to: &mut [Pair],
    turns: &[Pair],
    span: usize,
    all: impl Fn([Pair; R]) -> [Pair; R],
) {
    let part = from.len().checked_div(R).unwrap_or(0);
    let mut rest = from;
    let mut sources: [&[Pair]; R] = std::array::from_fn(|_| {
        let (own, after) = rest.split_at_checked(part).unwrap_or_default();
        rest = after;
        own
    });
    let turns = turns.chunks_exact(R.saturating_sub(1).max(1));
    for (own, turns) in to.chunks_exact_mut(span.saturating_mul(R).max(1)).zip(turns) {
        let mut rest = own;
        let mut targets: [&mut [Pair]; R] = std::array::from_fn(|_| {
            let (own, after) =
                std::mem::take(&mut rest).split_at_mut_checked(span).unwrap_or_default();
            rest = after;
            own
        });
        let places = sources.map(|own| own.get(..span).unwrap_or_default());
        for at in 0..span {
            let own = all(places.map(|own| own.get(at).copied().unwrap_or((0.0, 0.0))));
            for (number, (to, own)) in (0..R).zip(targets.iter_mut().zip(own)) {
                let by = number.checked_sub(1).and_then(|own| turns.get(own));
                if let Some(to) = to.get_mut(at) {
                    *to = by.map_or(own, |by| times(own, *by));
                }
            }
        }
        sources = sources.map(|own| own.get(span..).unwrap_or_default());
    }
}

#[inline]
fn two_of([one, two]: [Pair; 2]) -> [Pair; 2] {
    [plus(one, two), less(one, two)]
}

#[inline]
fn three([one, two, three]: [Pair; 3]) -> [Pair; 3] {
    /// The sine of a third of a turn.
    const SINE: f32 = 0.866_025_4;
    let (sum, far) = (plus(two, three), less(two, three));
    let middle = (one.0 - 0.5 * sum.0, one.1 - 0.5 * sum.1);
    let side = (SINE * far.1, -SINE * far.0);
    [plus(one, sum), plus(middle, side), less(middle, side)]
}

#[inline]
fn four([one, two, three, four]: [Pair; 4]) -> [Pair; 4] {
    let (even, odd) = (plus(one, three), less(one, three));
    let (sum, far) = (plus(two, four), less(two, four));
    let side = (far.1, -far.0);
    [plus(even, sum), plus(odd, side), less(even, sum), less(odd, side)]
}

#[inline]
fn five([one, two, three, four, five]: [Pair; 5]) -> [Pair; 5] {
    /// The cosines of one and two fifths of a turn, and their sines.
    const COSINES: [f32; 2] = [0.309_017, -0.809_017];
    const SINES: [f32; 2] = [0.951_056_54, 0.587_785_24];
    let ([near, far], [high, low]) = (COSINES, SINES);
    let (outer, inner) = (plus(two, five), plus(three, four));
    let (outer_off, inner_off) = (less(two, five), less(three, four));
    let middle =
        |a: f32, b: f32| (one.0 + a * outer.0 + b * inner.0, one.1 + a * outer.1 + b * inner.1);
    let side =
        |a: f32, b: f32| (a * outer_off.1 + b * inner_off.1, -(a * outer_off.0 + b * inner_off.0));
    let (first, second) = (middle(near, far), middle(far, near));
    let (first_side, second_side) = (side(high, low), side(low, -high));
    [
        plus(one, plus(outer, inner)),
        plus(first, first_side),
        plus(second, second_side),
        less(second, second_side),
        less(first, first_side),
    ]
}

/// The sound of one channel: what was before, what is being made, and what waits for the next block.
#[derive(Clone, Debug)]
pub(crate) struct Sound {
    pub(crate) own: [f32; KEPT + OVERLAP],
    /// What of the last sample is in the next one.
    last: f32,
}

/// A pitch that is brought out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Pitch {
    pub(crate) lag: usize,
    pub(crate) loud: f32,
    /// How wide the filter is: 0 to 2.
    pub(crate) width: usize,
}

impl Pitch {
    /// How much of the sound before is added: at the pitch, and one and two samples from it.
    fn taps(&self) -> [f32; 3] {
        /// The three filters (RFC 6716, 4.3.7.1).
        const TAPS: [[f32; 3]; 3] = [
            [0.306_640_62, 0.217_041_02, 0.129_638_67],
            [0.463_867_2, 0.268_066_4, 0.0],
            [0.799_804_7, 0.100_097_66, 0.0],
        ];
        TAPS.get(self.width).copied().unwrap_or_default().map(|own| own * self.loud)
    }

    fn lag(&self) -> usize {
        self.lag.max(SHORTEST)
    }
}

impl Sound {
    pub(crate) fn new() -> Self {
        Self { own: [0.0; KEPT + OVERLAP], last: 0.0 }
    }

    /// Makes room for so many samples.
    pub(crate) fn pass(&mut self, samples: usize) {
        let count = self.own.len().saturating_sub(samples);
        for at in 0..count {
            let own = self.own.get(at.wrapping_add(samples)).copied().unwrap_or(0.0);
            if let Some(to) = self.own.get_mut(at) {
                *to = own;
            }
        }
    }

    /// Puts what the transform made of a block's lines to the sound, from `at` on.
    pub(crate) fn add(&mut self, at: usize, made: &[f32]) {
        let place = at.saturating_add(HALF);
        for (to, own) in self.own.iter_mut().skip(place).zip(made.iter().rev()) {
            *to = -*own;
        }
        // (Where both blocks are, each is half upside down: together these halves are nothing.)
        let both = self.own.get_mut(at..at.saturating_add(OVERLAP)).unwrap_or_default();
        let (old, new) = both.split_at_mut_checked(HALF).unwrap_or_default();
        let window = WINDOW.iter().zip(WINDOW.iter().rev());
        for ((old, new), (low, high)) in old.iter_mut().zip(new.iter_mut().rev()).zip(window) {
            (*old, *new) = (high * *old - low * *new, low * *old + high * *new);
        }
    }

    /// Brings out a pitch in so many samples from `at` on: at first still the one before.
    pub(crate) fn bring_out(&mut self, at: usize, count: usize, before: &Pitch, now: &Pitch) {
        if before.loud == 0.0 && now.loud == 0.0 {
            return;
        }
        let (old, new) = (before.taps(), now.taps());
        let (old_lag, new_lag) = (before.lag(), now.lag());
        let mut blended = OVERLAP;
        if before == now {
            blended = 0;
        }
        for (place, window) in (at..at.saturating_add(count)).zip(&WINDOW).take(blended) {
            let part = window * window;
            let more = (1.0 - part) * self.at_pitch(place, old_lag, &old)
                + part * self.at_pitch(place, new_lag, &new);
            if let Some(to) = self.own.get_mut(place) {
                *to += more;
            }
        }
        if now.loud == 0.0 {
            return;
        }
        for place in at.saturating_add(blended)..at.saturating_add(count) {
            let more = self.at_pitch(place, new_lag, &new);
            if let Some(to) = self.own.get_mut(place) {
                *to += more;
            }
        }
    }

    /// What is added to a sample.
    #[inline]
    fn at_pitch(&self, at: usize, lag: usize, taps: &[f32; 3]) -> f32 {
        let from = at.wrapping_sub(lag).wrapping_sub(2);
        let own = self.own.get(from..from.wrapping_add(5)).and_then(<[f32]>::first_chunk);
        let Some([far, near, own, next, last]) = own else { return 0.0 };
        taps[0] * own + taps[1] * (near + next) + taps[2] * (far + last)
    }

    /// Makes what waits fit a block that knows nothing of it, after sound that was made for a missing frame. The samples begin at `at`.
    pub(crate) fn fold(&mut self, at: usize, pitch: &Pitch) {
        let taps = pitch.taps();
        let mut own = [0.0f32; OVERLAP];
        for (to, place) in own.iter_mut().zip(at..usize::MAX) {
            let sample = self.own.get(place).copied().unwrap_or(0.0);
            *to = sample - self.at_pitch(place, pitch.lag(), &taps);
        }
        let ends = own.iter().zip(own.iter().rev());
        let window = WINDOW.iter().zip(WINDOW.iter().rev());
        let to = self.own.iter_mut().skip(at).take(HALF);
        for (to, ((first, last), (low, high))) in to.zip(ends.zip(window)) {
            *to = low * last + high * first;
        }
    }

    /// Raises low sounds again, and gives the samples from `at` on, from -1 to 1.
    pub(crate) fn give(&mut self, at: usize, to: &mut [f32]) {
        /// How much of each sample is in the next one.
        const KEEP: f32 = 0.850_006_1;
        /// Samples are as large as if they had 16 bits.
        const LOUD: f32 = 1.0 / 32_768.0;
        for (to, own) in to.iter_mut().zip(self.own.iter().skip(at)) {
            // (Never less than a little: numbers that are all but nothing take long.)
            let own = own + self.last + 1e-30;
            self.last = KEEP * own;
            *to = own * LOUD;
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_what_its_sum_is() {
        for count in [120usize, 240, 480, 960] {
            let from: Vec<f32> = (0..count)
                .map(|at| single((real(at) * 1.7).sin() / (1.0 + real(at) / 90.0)))
                .collect();
            let mut own = from.clone();
            Cosines::new(count).unwrap().turn(&mut own);
            for (at, own) in own.iter().enumerate() {
                let wave = |(k, own): (usize, &f32)| {
                    f64::from(*own) * (PI / real(count) * (real(at) + 0.5) * (real(k) + 0.5)).cos()
                };
                let exact: f64 = from.iter().enumerate().map(wave).sum();
                assert!((f64::from(*own) - exact).abs() < 2e-5, "{count} {at}: {own} {exact}");
            }
        }
    }
}
