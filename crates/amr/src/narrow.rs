//! AMR of 8000 samples a second (3GPP TS 26.090, and 26.091 to 26.093 for what is missing or silent): eight rates from 4.75 to 12.2 kbit/s.
//!
//! What a voice sounds like (its throat) is told every 20 ms as ten frequencies. Every 5 ms: how far back the last sound is taken from, how much of
//! it, some pulses that are added, and how loud they are. After that a filter makes the noise of all this less.

use crate::Kind;
use crate::narrow_numbers::{
    ANEW, BITS, FIRST, FIRST_795, FIRST_HOME, HOMES, LEVELS, LOW_LEVELS, MEANS, MEANS_FASTEST,
    NOISE, ORDERS, PAIR_FIVE, PAIR_FOUR, PAIR_ONE, PAIR_THREE, PAIR_TWO, PITCH, PULSE_LEVELS,
    ROOTS, SCARCE, SECOND, SLOPES, SPREAD, SPREAD_795, TAPS, THIRD, THIRD_SLOWEST, THROAT, WAVE,
    WEIGHTS,
};
use crate::ops::{
    curve, down, down32, fit, high, joined, less, log2, log2_of, low, middle, more, mult,
    nearest16, nearest32, norm16, norm32, part, pow2, random, root, round, split, times, twice, up,
    up32, upper,
};
use crate::still::{State, Still};

/// Frequencies of a throat, and places of its filter.
pub(crate) const ORDER: usize = 10;
/// Samples of a frame, and of a part of it.
pub(crate) const FRAME: usize = 160;
const PART: usize = 40;
/// The farthest that sound is taken from, and the nearest: in the fastest mode, and in others.
const FARTHEST: i16 = 143;
const NEAREST_FASTEST: i16 = 18;
const NEAREST: i16 = 20;
/// Samples before a frame's part that are kept: that far, and what a sample between others is made of.
const PAST: usize = 154;
/// The most numbers a frame has.
const MOST: usize = 57;
/// Frequencies are at least so far from each other: 50 Hz, of 8000 as 2^16.
const GAP: i16 = 205;
/// The most that pulses are repeated with: 0.794 of 2^14.
const SHARPEST: i16 = 13017;

/// The modes, by how many bits they have for a second.
const M475: usize = 0;
const M515: usize = 1;
const M590: usize = 2;
const M670: usize = 3;
const M740: usize = 4;
const M795: usize = 5;
const M102: usize = 6;
const M122: usize = 7;
/// What is told of the noise while nobody speaks is no mode, but has its place after them.
const STILL: usize = 8;

/// A filter: the numbers that earlier samples are taken with, of 2^12. The first is one.
pub(crate) type Filter = [i16; ORDER + 1];

/// What the next frame needs of those before.
#[derive(Clone, Debug)]
pub(crate) struct Narrow {
    /// The sound before it was in the throat, and room for a part of a frame after it.
    past: [i16; PAST + PART],
    /// What the throat holds.
    held: [i16; ORDER],
    /// The last frame's throat, as cosines of its frequencies.
    throat: [i16; ORDER],
    sharp: i16,
    back: i16,
    /// How bad it was of late: 0 to 6.
    trouble: i16,
    was_bad: bool,
    is_noise: bool,
    /// Frames since the last with a voice, 10 at the most.
    voiceless: i16,
    /// How loud the last nine parts were, and how much sound was taken from before in each.
    loud: [i16; 9],
    taken: [i16; 9],
    even: Even,
    /// The mean of the frequencies.
    mean: [i16; ORDER],
    lines: Lines,
    shares: Shares,
    gains: Gains,
    ahead: Ahead,
    ground: Ground,
    phase: Phase,
    seed: i16,
    still: Still,
    after: After,
    rest: Rest,
    mode: usize,
    was_home: bool,
}

/// The frequencies of the last frame, and what they were told as.
#[derive(Clone, Debug)]
pub(crate) struct Lines {
    pub(crate) told: [i16; ORDER],
    pub(crate) own: [i16; ORDER],
}

/// How much of the earlier sound is taken where that is not known: from the last five parts.
#[derive(Clone, Debug)]
struct Shares {
    all: [i16; 5],
    last: i16,
    good: i16,
}

/// How loud pulses are where that is not known.
#[derive(Clone, Debug)]
struct Gains {
    all: [i16; 5],
    last: i16,
    good: i16,
}

/// What is told of how loud pulses are is only how that differs from what the last four let expect.
#[derive(Clone, Debug)]
pub(crate) struct Ahead {
    pub(crate) own: [i16; 4],
    pub(crate) fastest: [i16; 4],
}

/// Makes the noise behind a voice even.
#[derive(Clone, Debug)]
pub(crate) struct Even {
    all: [i16; 7],
    pub(crate) changes: i16,
    pub(crate) count: i16,
}

/// Finds out whether there is only noise.
#[derive(Clone, Debug)]
struct Ground {
    all: [i16; 60],
    count: i16,
}

/// Spreads pulses where they are few.
#[derive(Clone, Debug)]
struct Phase {
    shares: [i16; 5],
    last: i16,
    loud: i16,
    begins: i16,
}

/// The filter that makes noise less.
#[derive(Clone, Debug)]
struct After {
    held: [i16; ORDER],
    /// The last ten samples as they came, and the frame.
    own: [i16; ORDER + FRAME],
    gain: i16,
    last: i16,
}

/// Takes away what is lower than a voice.
#[derive(Clone, Debug)]
struct Rest {
    one: (i16, i16),
    two: (i16, i16),
    own: [i16; 2],
}

/// The numbers of a frame, one after the other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Told {
    all: [i16; MOST],
    at: usize,
}

impl Told {
    pub(crate) fn next(&mut self) -> i16 {
        let own = self.all.get(self.at).copied().unwrap_or(0);
        self.at = self.at.saturating_add(1);
        own
    }

    fn place(&mut self) -> usize {
        usize::try_from(self.next()).unwrap_or(0)
    }
}

/// What a frame says of itself.
#[derive(Clone, Copy, Debug)]
struct Frame {
    mode: usize,
    is_bad: bool,
}

/// What a part of a frame has.
#[derive(Clone, Copy, Debug)]
struct Part {
    pulses: [i16; PART],
    share: i16,
    gain: i16,
    /// How much of the last sound is taken once more, where a voice is strong.
    sharp: i16,
}

/// The numbers of a mode out of the bits as a file has them: those that matter most come first.
fn told(mode: usize, data: &[u8]) -> Told {
    let mut plain = [0u8; 256];
    let order = ORDERS.get(mode).copied().unwrap_or(&[]);
    for (to, at) in order.iter().zip(0usize..256) {
        let byte = data.get(at.wrapping_shr(3)).copied().unwrap_or(0);
        let bit = byte.wrapping_shr(7u32.wrapping_sub(u32::try_from(at & 7).unwrap_or(0))) & 1;
        if let Some(own) = plain.get_mut(usize::from(*to)) {
            *own = bit;
        }
    }
    let mut all = [0; MOST];
    let mut bits = plain.iter();
    for (to, count) in all.iter_mut().zip(BITS.get(mode).copied().unwrap_or(&[])) {
        for _ in 0..*count {
            *to = i16::wrapping_shl(*to, 1) | i16::from(bits.next().copied().unwrap_or(0));
        }
    }
    Told { all, at: 0 }
}

/// From frequencies to their cosines, and back.
pub(crate) fn cosines(own: &[i16; ORDER]) -> [i16; ORDER] {
    let mut to = *own;
    for own in &mut to {
        let at = usize::try_from(own.wrapping_shr(8)).unwrap_or(0);
        let first = WAVE.get(at).copied().unwrap_or(0);
        let next = WAVE.get(at.saturating_add(1)).copied().unwrap_or(0);
        let between = twice(next.saturating_sub(first), *own & 0xFF);
        *own = first.saturating_add(low(between.wrapping_shr(9)));
    }
    to
}

pub(crate) fn frequencies(own: &[i16; ORDER]) -> [i16; ORDER] {
    let mut to = *own;
    let mut at = 63usize;
    for own in to.iter_mut().rev() {
        while at > 0 && WAVE.get(at).is_some_and(|wave| wave < own) {
            at = at.saturating_sub(1);
        }
        let first = WAVE.get(at).copied().unwrap_or(0);
        let slope = SLOPES.get(at).copied().unwrap_or(0);
        let between = twice(own.saturating_sub(first), slope);
        let whole = i16::try_from(at.wrapping_shl(8)).unwrap_or(0);
        *own = round(up32(between, 3)).saturating_add(whole);
    }
    to
}

/// Puts frequencies apart that are too near to each other.
pub(crate) fn apart(own: &mut [i16; ORDER]) {
    let mut least = GAP;
    for own in own {
        *own = (*own).max(least);
        least = own.saturating_add(GAP);
    }
}

/// The product of five polynomials of the second degree, every second cosine in one of them.
fn product(own: &[i16; ORDER], first: usize) -> [i32; 6] {
    let mut all = [0i32; 6];
    let mut cosines = own.iter().skip(first).step_by(2).copied();
    let one = cosines.next().unwrap_or(0);
    all[0] = twice(4096, 2048);
    all[1] = less(0, one, 512);
    for (cosine, last) in cosines.zip(2usize..6) {
        // (From the highest place on, so that what is needed is still as it was.)
        for at in (1..=last).rev() {
            let before = all.get(at.wrapping_sub(1)).copied().unwrap_or(0);
            let two = at.checked_sub(2).and_then(|at| all.get(at)).copied().unwrap_or(0);
            let Some(to) = all.get_mut(at) else { continue };
            *to = if at == 1 {
                less(*to, cosine, 512)
            } else {
                // (The highest is new, and as two before it.)
                let own = if at == last { two } else { *to };
                let by = up32(times(split(before), cosine), 1);
                own.saturating_add(two).saturating_sub(by)
            };
        }
    }
    all
}

/// The filter that has a throat's frequencies.
pub(crate) fn filter(cosines: &[i16; ORDER]) -> Filter {
    let (mut one, mut two) = (product(cosines, 0), product(cosines, 1));
    for at in (1..6usize).rev() {
        let own = |all: &[i32; 6]| all.get(at.wrapping_sub(1)).copied().unwrap_or(0);
        let (first, second) = (own(&one), own(&two));
        if let (Some(to), Some(other)) = (one.get_mut(at), two.get_mut(at)) {
            *to = to.saturating_add(first);
            *other = other.saturating_sub(second);
        }
    }
    let mut to = [ONE; ORDER + 1];
    let (first, last) = to.split_at_mut_checked(6).unwrap_or_default();
    for ((one, two), (to, other)) in
        one.iter().zip(&two).skip(1).zip(first.iter_mut().skip(1).zip(last.iter_mut().rev()))
    {
        *to = low(nearest32(one.saturating_add(*two), 13));
        *other = low(nearest32(one.saturating_sub(*two), 13));
    }
    to
}

/// Sound through a throat, and whether something was too large for it. `held` is what it holds, the last at the end.
pub(crate) fn through<const N: usize>(
    filter: &Filter,
    own: &[i16; N],
    held: &[i16; ORDER],
) -> ([i16; N], bool) {
    let mut to = [0; N];
    let mut last = *held;
    let mut is_over = false;
    let (first, rest) = filter.split_first().unwrap_or((&0, &[]));
    for (to, own) in to.iter_mut().zip(own) {
        // (No step can leave 32 bits unseen: the sum is made with 64, and compared.)
        let mut sum = i64::from(twice(*own, *first));
        for (by, own) in rest.iter().zip(last.iter().rev()) {
            let next = sum.saturating_sub(i64::from(twice(*by, *own)));
            sum = next.clamp(i32::MIN.into(), i32::MAX.into());
            is_over |= sum != next;
        }
        let sum = i32::try_from(sum).unwrap_or(0);
        let more = sum.saturating_mul(8);
        is_over |= sum.checked_mul(8).is_none() || more.checked_add(1 << 15).is_none();
        *to = round(more);
        last.rotate_left(1);
        last[ORDER - 1] = *to;
    }
    (to, is_over)
}

/// The last numbers of a list.
fn end<const N: usize>(own: &[i16]) -> [i16; N] {
    own.last_chunk().copied().unwrap_or([0; N])
}

/// The sum of squares: a sixteenth of it. Where that is too large, of quarters.
fn energy(own: &[i16]) -> i32 {
    let sum = own.iter().fold(0, |sum, own| more(sum, *own, *own));
    if sum < i32::MAX {
        return sum.wrapping_shr(4);
    }
    own.iter().fold(0, |sum, own| more(sum, own.wrapping_shr(2), own.wrapping_shr(2)))
}

/// What `own` has to be multiplied with to be as loud as `like`, of 2^12. Nothing if `own` is silent.
fn level(like: &[i16], own: &[i16]) -> Option<i16> {
    let sum = energy(own);
    if sum == 0 {
        return None;
    }
    let by = norm32(sum).saturating_sub(1);
    let out = round(up32(sum, by));
    let sum = energy(like);
    if sum == 0 {
        return Some(0);
    }
    let other = norm32(sum);
    let into = round(up32(sum, other));
    let share = up32(part(out, into).into(), 7);
    let share = down32(share, by.saturating_sub(other));
    Some(round(up32(root(share).wrapping_shr(1), 9)))
}

impl Lines {
    /// Before the first frame: no difference was told, and the frequencies of the mean.
    const NEW: Self = Self { told: [0; ORDER], own: MEANS_FASTEST };

    /// The frequencies that are nearer to the mean than the last, and what they would have been told as.
    fn guessed(&mut self, mode: usize) {
        let (stays, rest) = if mode == M122 { (31128, 1639) } else { (29491, 3277) };
        let means = if mode == M122 { &MEANS_FASTEST } else { &MEANS };
        for ((own, told), (mean, by)) in
            self.own.iter_mut().zip(&mut self.told).zip(means.iter().zip(weights(mode)))
        {
            *own = mult(*own, stays).saturating_add(mult(*mean, rest));
            *told = own.saturating_sub(mean.saturating_add(mult(*told, by)));
        }
    }

    /// The frequencies of all modes but the fastest: as three, three and four.
    fn once(&mut self, mode: usize, told: &mut Told) {
        let (one, mut two, three) = (told.place(), told.place(), told.place());
        if mode < M590 {
            two = two.wrapping_mul(2);
        }
        let first = if mode == M795 { &FIRST_795[..] } else { &FIRST[..] };
        let last = if mode < M590 { &THIRD_SLOWEST[..] } else { &THIRD[..] };
        let a = first.get(one).into_iter().flatten();
        let b = SECOND.get(two).into_iter().flatten();
        let own = a.chain(b).chain(last.get(three).into_iter().flatten());
        for (((to, before), own), (mean, by)) in
            self.own.iter_mut().zip(&mut self.told).zip(own).zip(MEANS.iter().zip(weights(mode)))
        {
            let rest = if mode == STILL { *before } else { mult(*before, by) };
            *to = own.saturating_add(mean.saturating_add(rest));
            *before = *own;
        }
        apart(&mut self.own);
    }

    /// The frequencies of the fastest mode, twice a frame. The first of the two are returned.
    fn both(&mut self, told: &mut Told) -> [i16; ORDER] {
        let mut first = [0; ORDER];
        let books = [&PAIR_ONE[..], &PAIR_TWO, &PAIR_THREE, &PAIR_FOUR, &PAIR_FIVE];
        let to = first.as_chunks_mut::<2>().0.iter_mut().zip(self.own.as_chunks_mut::<2>().0);
        let means = MEANS_FASTEST.as_chunks::<2>().0;
        let all = to.zip(self.told.as_chunks_mut::<2>().0).zip(means).zip(books).zip(0usize..5);
        for (((((one, two), before), mean), book), at) in all {
            let mut place = told.place();
            // (The third has a sign.)
            let is_less = at == 2 && place & 1 == 1;
            if at == 2 {
                place = place.wrapping_shr(1);
            }
            let mut own = book.get(place).copied().unwrap_or([0; 4]);
            if is_less {
                own = own.map(i16::saturating_neg);
            }
            let [first, second, third, last] = own;
            let rest = |at: usize| {
                let own = |all: &[i16; 2]| all.get(at).copied().unwrap_or(0);
                own(mean).saturating_add(mult(own(before), FASTEST))
            };
            let means = [rest(0), rest(1)];
            *one = [first.saturating_add(means[0]), second.saturating_add(means[1])];
            *two = [third.saturating_add(means[0]), last.saturating_add(means[1])];
            *before = [third, last];
        }
        apart(&mut first);
        apart(&mut self.own);
        first
    }

    /// The frequencies of the noise while nobody speaks: from one of eight beginnings.
    pub(crate) fn anew(&mut self, told: &mut Told) -> [i16; ORDER] {
        self.told = ANEW.get(told.place()).copied().unwrap_or([0; ORDER]);
        self.once(STILL, told);
        self.told = [0; ORDER];
        cosines(&self.own)
    }
}

/// How much of what was told last stays in the next, in the fastest mode: 0.65 of 2^15.
const FASTEST: i16 = 21299;

/// How much of what was told last stays in the next.
fn weights(mode: usize) -> [i16; ORDER] {
    if mode == M122 { [FASTEST; ORDER] } else { WEIGHTS }
}

impl Shares {
    /// Before the first frame: 0.1 five times, and 1 as the last good one, both of 2^14 (TS 26.073).
    const NEW: Self = Self { all: [1640; 5], last: 0, good: 16384 };

    /// How much is taken where that is not known, after so much trouble.
    fn guessed(&self, trouble: i16) -> i16 {
        /// What is left of it (of 2^15).
        const LEFT: [i16; 7] = [32767, 32112, 32112, 26214, 9830, 6553, 6553];
        let left = usize::try_from(trouble).ok().and_then(|at| LEFT.get(at)).copied();
        mult(middle(&self.all).min(self.last), left.unwrap_or(0))
    }

    fn keep(&mut self, own: i16, is_bad: bool, was_bad: bool) -> i16 {
        let mut own = own;
        if !is_bad {
            if was_bad {
                own = own.min(self.good);
            }
            self.good = own;
        }
        self.last = own.min(16384);
        self.all.rotate_left(1);
        self.all[4] = self.last;
        own
    }
}

impl Gains {
    /// Before the first frame: as good as silent.
    const NEW: Self = Self { all: [1; 5], last: 0, good: 1 };

    fn guessed(&self, trouble: i16) -> i16 {
        /// What is left of it (of 2^15).
        const LEFT: [i16; 7] = [32767, 32112, 32112, 32112, 32112, 32112, 22937];
        let left = usize::try_from(trouble).ok().and_then(|at| LEFT.get(at)).copied();
        mult(middle(&self.all).min(self.last), left.unwrap_or(0))
    }

    fn keep(&mut self, own: i16, is_bad: bool, was_bad: bool) -> i16 {
        let mut own = own;
        if !is_bad {
            if was_bad {
                own = own.min(self.good);
            }
            self.good = own;
        }
        self.last = own;
        self.all.rotate_left(1);
        self.all[4] = own;
        own
    }
}

impl Ahead {
    /// The least that is kept: -14 dB, of 2^10; and for the fastest mode, by the logarithm to the base of 2.
    const LEAST: i16 = -14336;
    const LEAST_FASTEST: i16 = -2381;
    const NEW: Self = Self { own: [Self::LEAST; 4], fastest: [Self::LEAST_FASTEST; 4] };

    /// How loud pulses are expected to be, as a power of 2: whole ones, and parts of 2^15.
    fn expected(&self, mode: usize, pulses: &[i16; PART]) -> (i16, i16) {
        /// How much each of the last four counts, of 2^13; and for the fastest mode, of 2^6.
        const COUNTS: [i16; 4] = [5571, 4751, 2785, 1556];
        const COUNTS_FASTEST: [i16; 4] = [44, 37, 22, 12];
        /// The mean of the fastest mode: 36 dB, as a logarithm to the base of 2, of 2^17.
        const MEAN: i32 = 783_741;
        let sum = pulses.iter().fold(0, |sum, own| more(sum, *own, *own));
        if mode == M122 {
            // (By 40 samples.)
            let (whole, part) = log2(twice(round(sum), 26214));
            let own = joined((whole.saturating_sub(30), part));
            let all = self.fastest.iter().zip(COUNTS_FASTEST);
            let all = all.fold(MEAN, |sum, (own, by)| more(sum, *own, by));
            return split(all.saturating_sub(own).wrapping_shr(1));
        }
        let by = norm32(sum);
        let own = times(log2_of(up32(sum, by), by), -24660);
        // (The mean of each mode: 33, 36, 30, 28.75 dB, and what the sum of pulses is by.)
        let own = match mode {
            M795 => more(own, 17062, 64),
            M740 => more(own, 32588, 32),
            M670 => more(own, 32268, 32),
            _ => more(own, 16678, 64),
        };
        let all = self.own.iter().zip(COUNTS);
        let all = all.fold(up32(own, 10), |sum, (own, by)| more(sum, by, *own));
        let by = if mode == M740 { 5439 } else { 5443 };
        split(twice(high(all), by).wrapping_shr(8))
    }

    fn keep(&mut self, fastest: i16, own: i16) {
        self.own.rotate_right(1);
        self.own[0] = own;
        self.fastest.rotate_right(1);
        self.fastest[0] = fastest;
    }

    /// Where it is not known how loud the last were.
    fn guess(&mut self) {
        let mean = |all: &[i16; 4], least: i16| {
            let sum = all.iter().fold(0i16, |sum, own| sum.saturating_add(*own));
            mult(sum, 8192).max(least)
        };
        let fastest = mean(&self.fastest, Self::LEAST_FASTEST);
        let own = mean(&self.own, Self::LEAST);
        self.keep(fastest, own);
    }

    /// How much earlier sound is taken and how loud the pulses are, told by one number.
    fn both(
        &mut self,
        mode: usize,
        at: usize,
        pulses: &[i16; PART],
        is_second: bool,
    ) -> (i16, i16) {
        let all = match mode {
            M475 => {
                // (One number for two parts.)
                let at = at.wrapping_mul(2).wrapping_add(usize::from(is_second));
                let [share, own] = SCARCE.get(at).copied().unwrap_or([0; 2]);
                let (whole, part) = log2(own.into());
                let whole = whole.saturating_sub(12);
                let fastest = nearest16(part, 5).saturating_add(up(whole, 10));
                let rest = round(up32(times((whole, part), 24660), 13));
                [share, own, fastest, rest]
            }
            M670 | M740 | M102 => LEVELS.get(at).copied().unwrap_or([0; 4]),
            _ => LOW_LEVELS.get(at).copied().unwrap_or([0; 4]),
        };
        let [share, own, fastest, rest] = all;
        let (whole, part) = self.expected(mode, pulses);
        let gain = twice(own, low(pow2(14, part)));
        self.keep(fastest, rest);
        (share, high(down32(gain, 10i16.saturating_sub(whole))))
    }

    /// How loud the pulses are, told by a number of its own.
    fn alone(&mut self, mode: usize, at: usize, pulses: &[i16; PART]) -> i16 {
        let [own, fastest, rest] = PULSE_LEVELS.get(at).copied().unwrap_or([0; 3]);
        let (whole, part) = self.expected(mode, pulses);
        self.keep(fastest, rest);
        if mode == M122 {
            return up(mult(up(low(pow2(whole, part)), 4), own), 1);
        }
        high(down32(twice(own, low(pow2(14, part))), 9i16.saturating_sub(whole)))
    }
}

impl Even {
    /// Before the first frame: nothing has changed yet.
    const NEW: Self = Self { all: [0; 7], changes: 0, count: 0 };

    /// How loud pulses are after the changes of noise are made less.
    fn next(&mut self, own: &Now, gain: i16, lines: &[i16; ORDER]) -> i16 {
        self.all.rotate_left(1);
        self.all[6] = gain;
        let mut far = 0i16;
        for (mean, line) in own.mean.iter().zip(lines) {
            let apart = mean.saturating_sub(*line).saturating_abs();
            let one = norm16(apart).saturating_sub(1);
            let two = norm16(*mean);
            let share = part(up(apart, one), up(*mean, two));
            let by = one.saturating_add(2).saturating_sub(two);
            far = far.saturating_add(down(share, by));
        }
        self.changes = if far > 5325 { self.changes.saturating_add(1) } else { 0 };
        if self.changes > 10 {
            self.count = 0;
        }
        let count = self.count;
        self.count = self.count.saturating_add(1);
        let Frame { mode, is_bad, .. } = own.frame;
        if mode > M670 && mode != M102 {
            return gain;
        }
        let has_trouble = is_bad || own.was_bad;
        let is_slow = mode <= M590;
        let is_rough = is_slow && own.is_noise && own.voiceless > 1;
        let is_rough = is_rough && has_trouble;
        let least = if is_rough { 4506 } else { 3277 };
        let over = far.saturating_sub(least).max(0);
        let mut by = if over > 2048 { 8192 } else { up(over, 2) };
        if count < 40 || far > 5325 {
            by = 8192;
        }
        let mean = if has_trouble && own.is_noise && is_slow {
            self.all.iter().fold(0, |sum, own| more(sum, 4681, *own))
        } else {
            self.all.iter().skip(2).fold(0, |sum, own| more(sum, 6554, *own))
        };
        let mean = round(mean);
        round(up32(less(more(twice(by, gain), 8192, mean), by, mean), 2))
    }
}

/// What is known where the noise is made even.
#[derive(Clone, Copy, Debug)]
struct Now {
    frame: Frame,
    mean: [i16; ORDER],
    was_bad: bool,
    is_noise: bool,
    voiceless: i16,
}

impl Ground {
    /// Before the first frame: silence.
    const NEW: Self = Self { all: [0; 60], count: 0 };

    /// Whether a frame is of noise only; and changes how long there was no voice.
    fn next(&mut self, own: &[i16; FRAME], taken: &[i16; 9], voiceless: &mut i16) -> bool {
        let sum = own.iter().fold(0, |sum, own| more(sum, *own, *own));
        let now = high(up32(sum, 2));
        let least = self.all.iter().fold(i16::MAX, |least, own| least.min(*own));
        let most = |from: usize, to: usize| {
            self.all.iter().take(to).skip(from).fold(i16::MIN, |most, own| most.max(*own))
        };
        let (before, late) = (most(0, 56), most(40, 60));
        // (Neither silent nor loud, and even: or silent of late.)
        let is_noise =
            before > 20 && now < 17578 && now > 20 && (now < up(least, 4) || late < 1953);
        self.count = if is_noise { self.count.saturating_add(1).min(30) } else { 0 };
        self.all.rotate_left(1);
        self.all[59] = now;
        let limit = match self.count {
            16.. => 16383,
            9..=15 => 15565,
            _ => 13926,
        };
        let middle = if self.count > 20 { middle(taken) } else { middle(&end::<5>(taken)) };
        *voiceless = if middle > limit { 0 } else { voiceless.saturating_add(1).min(10) };
        self.count > 1
    }
}

impl Phase {
    /// Before the first frame: silence, of which nothing begins.
    const NEW: Self = Self { shares: [0; 5], last: 0, loud: 0, begins: 0 };

    /// How much pulses are to be spread: 0 is most, 2 is not at all.
    fn next(&mut self, share: i16, gain: i16, is_most: bool) -> i16 {
        /// How much of the sound is taken from before where there is a voice, and where there is clearly one (0.6 and 0.9 of 2^14).
        const SOME: i16 = 9830;
        const MUCH: i16 = 14746;
        self.shares.rotate_right(1);
        self.shares[0] = share;
        let mut own = match share {
            MUCH.. => 2,
            _ if share > SOME => 1,
            _ => 0,
        };
        if gain > round(up32(twice(self.loud, 16384), 2)) {
            self.begins = 2;
        } else {
            self.begins = self.begins.saturating_sub(1).max(0);
        }
        if self.begins == 0 {
            let few =
                self.shares.iter().fold(0u8, |few, own| few.saturating_add((*own < SOME).into()));
            if few > 2 {
                own = 0;
            }
            if own > self.last.saturating_add(1) {
                own = own.saturating_sub(1);
            }
        } else if own < 2 {
            own = own.saturating_add(1);
        }
        if gain < 10 {
            own = 2;
        }
        if is_most {
            own = 0;
        }
        self.last = own;
        self.loud = gain;
        own
    }
}

/// One, of 2^12.
const ONE: i16 = 4096;
/// A pulse up, of 2^13; down it is one more.
const PULSE: i16 = 8191;

impl Narrow {
    /// Before the first frame, and after one that says "as at the beginning": as the reference has it (TS 26.073).
    pub(crate) const NEW: Self = Self {
        past: [0; PAST + PART],
        held: [0; ORDER],
        throat: THROAT,
        sharp: 0,
        back: 40,
        trouble: 0,
        was_bad: false,
        is_noise: false,
        voiceless: 0,
        loud: [0; 9],
        taken: [0; 9],
        even: Even::NEW,
        mean: MEANS_FASTEST,
        lines: Lines::NEW,
        shares: Shares::NEW,
        gains: Gains::NEW,
        ahead: Ahead::NEW,
        ground: Ground::NEW,
        phase: Phase::NEW,
        seed: 21845,
        still: Still::NEW,
        after: After { held: [0; ORDER], own: [0; ORDER + FRAME], gain: 4096, last: 0 },
        rest: Rest { one: (0, 0), two: (0, 0), own: [0; 2] },
        mode: 0,
        was_home: true,
    };

    /// The 160 samples of a frame, of 13 bits.
    pub(crate) fn frame(&mut self, kind: Kind, mode: Option<usize>, data: &[u8]) -> [i16; FRAME] {
        let mode = mode.unwrap_or(self.mode);
        self.mode = mode;
        let has_numbers = matches!(kind, Kind::Update | Kind::Damaged);
        let mut told = told(if has_numbers { STILL } else { mode }, data);
        // (A frame that says that all is to be as at the beginning. The first after another needs only its first part to be so.)
        let is_speech = kind == Kind::Good;
        if self.was_home && is_speech && is_home(mode, &told, true) {
            *self = Self { mode, ..Self::NEW };
            return [HOME; FRAME];
        }
        let is_home = !self.was_home && is_speech && is_home(mode, &told, false);
        let state = self.still.turns.next(kind, 0);
        let (mut own, filters) = if state == State::Speech {
            let is_bad = !is_speech;
            if matches!(kind, Kind::Nothing | Kind::Lost) {
                told = self.by_lot(mode);
            }
            self.speech(Frame { mode, is_bad }, &mut told)
        } else {
            self.quiet(state, mode, &mut told)
        };
        self.still.turns.state = state;
        self.after.run(mode, &mut own, &filters);
        self.rest.run(&mut own);
        for own in &mut own {
            *own &= !7;
        }
        if is_home {
            *self = Self { mode, ..Self::NEW };
        }
        self.was_home = is_home;
        own
    }

    /// Numbers for a frame that did not come.
    fn by_lot(&mut self, mode: usize) -> Told {
        let from = usize::try_from(random(&mut self.seed) & 0x7F).unwrap_or(0);
        let mut all = [0; MOST];
        let sizes = BITS.get(mode).copied().unwrap_or(&[]);
        for ((to, own), size) in all.iter_mut().zip(NOISE.iter().skip(from)).zip(sizes) {
            *to = own & 1i16.wrapping_shl(u32::from(*size)).wrapping_sub(1);
        }
        Told { all, at: 0 }
    }

    /// A frame while nobody speaks.
    fn quiet(&mut self, state: State, mode: usize, told: &mut Told) -> ([i16; FRAME], [Filter; 4]) {
        // (Speech begins anew after it, but for what the throat holds, how loud it was, and the mean of the frequencies.)
        self.past = [0; PAST + PART];
        self.sharp = 0;
        self.back = 40;
        self.trouble = 0;
        self.was_bad = false;
        self.is_noise = false;
        self.voiceless = 0;
        self.taken = [0; 9];
        self.lines = Lines::NEW;
        self.shares = Shares::NEW;
        self.gains = Gains::NEW;
        self.ground = Ground::NEW;
        self.phase = Phase::NEW;
        self.seed = 21845;
        self.even = Even { changes: 20, ..Even::NEW };
        let own = (state, mode);
        let (to, filter) =
            self.still.frame(own, told, &mut self.lines, &mut self.ahead, &mut self.held);
        self.throat = cosines(&self.lines.own);
        self.near();
        (to, [filter; 4])
    }

    /// Takes the frequencies of a frame into their mean: 0.16 of it.
    fn near(&mut self) {
        for (mean, own) in self.mean.iter_mut().zip(self.lines.own) {
            *mean = round(more(less(upper(*mean), 5243, *mean), 5243, own));
        }
    }

    /// A frame of speech, before the filter that comes after.
    fn speech(&mut self, frame: Frame, told: &mut Told) -> ([i16; FRAME], [Filter; 4]) {
        let Frame { mode, is_bad } = frame;
        self.trouble = match (is_bad, self.trouble) {
            (true, own) => own.saturating_add(1).min(6),
            (false, 6) => 5,
            (false, _) => 0,
        };
        // (After silence the first frame may not be what it seems.)
        if self.still.turns.state != State::Speech {
            self.trouble = 5;
            self.was_bad = self.still.turns.state == State::Fading;
        }
        let before = self.lines.own;
        let mut middle = None;
        if is_bad {
            self.lines.guessed(mode);
            for _ in 0..if mode == M122 { 5 } else { 3 } {
                told.next();
            }
            apart(&mut self.lines.own);
            middle = (mode == M122).then(|| cosines(&self.lines.own));
        } else if mode == M122 {
            middle = Some(cosines(&self.lines.both(told)));
        } else {
            self.lines.once(mode, told);
        }
        let new = cosines(&self.lines.own);
        let filters = between(&self.throat, middle.as_ref(), &new);
        self.throat = new;
        let mut to = [0; FRAME];
        let mut scarce = 0;
        for ((to, filter), at) in to.as_chunks_mut::<PART>().0.iter_mut().zip(&filters).zip(0..4) {
            let lines = towards(&before, &self.lines.own, at);
            *to = self.part(frame, told, (at, &mut scarce), filter, &lines);
        }
        self.is_noise = self.ground.next(&to, &self.taken, &mut self.voiceless);
        self.still.keep(&self.lines.own, &to);
        self.was_bad = is_bad;
        self.near();
        (to, filters)
    }

    /// The earlier sound that a part begins with, and from how far back it is.
    fn wave(&mut self, frame: Frame, told: &mut Told, at: usize) -> i16 {
        let Frame { mode, is_bad } = frame;
        let own = told.next();
        let is_whole = at == 0 || at == 2 && mode > M515;
        if mode == M122 {
            let (mut back, mut between) = sixths(own, self.back, is_whole);
            if is_bad || !is_whole && own >= 61 {
                (back, between) = (self.back, 0);
            }
            take(&mut self.past, back, between);
            return back;
        }
        let (mut back, mut between) = thirds(own, self.back, is_whole, mode);
        if is_bad {
            // (One more than the farthest can be told. That stays.)
            if self.back < FARTHEST {
                self.back = self.back.saturating_add(1);
            }
            if !(self.is_noise && self.voiceless > 4 && mode <= M590) {
                back = self.back;
            }
            between = 0;
        }
        take(&mut self.past, back, between.wrapping_mul(2));
        back
    }

    /// The pulses of a part, how loud they are, and how much of the earlier sound there is.
    fn pulses(
        &mut self,
        frame: Frame,
        told: &mut Told,
        (at, scarce): (usize, &mut usize),
        back: i16,
    ) -> Part {
        let Frame { mode, is_bad } = frame;
        let (is_second, trouble, was_bad) = (at & 1 == 1, self.trouble, self.was_bad);
        let mut share = 0;
        if mode == M122 {
            let own = told.place();
            let own = PITCH.get(own).copied().unwrap_or(0) & !3;
            let own = if is_bad { self.shares.guessed(trouble) } else { own };
            share = self.shares.keep(own, is_bad, was_bad);
        }
        let mut pulses = pulses(mode, told, at);
        let again = if mode == M122 { share } else { self.sharp };
        repeat(&mut pulses, back, up(again, 1));
        let mut gain = 0;
        if mode == M795 {
            let own = PITCH.get(told.place()).copied().unwrap_or(0);
            share = if is_bad { self.shares.guessed(trouble) } else { own };
        }
        if mode == M795 || mode == M122 {
            let own = told.place();
            if !is_bad {
                gain = self.ahead.alone(mode, own, &pulses);
            }
        } else {
            if mode != M475 || !is_second {
                *scarce = told.place();
            }
            if is_bad {
                share = self.shares.guessed(trouble);
            } else {
                (share, gain) = self.ahead.both(mode, *scarce, &pulses, is_second);
            }
        }
        if is_bad {
            gain = self.gains.guessed(trouble);
            self.ahead.guess();
        }
        if mode != M122 {
            share = self.shares.keep(share, is_bad, was_bad);
        }
        gain = self.gains.keep(gain, is_bad, was_bad);
        let mut peaks = if mode == M122 { share } else { share.min(SHARPEST) };
        if mode == M102 && self.back > 45 {
            peaks = peaks.wrapping_shr(2);
        }
        if mode != M475 || is_second {
            self.sharp = share.min(SHARPEST);
        }
        Part { pulses, share, gain, sharp: up(peaks, 1) }
    }

    /// 40 samples.
    fn part(
        &mut self,
        frame: Frame,
        told: &mut Told,
        (at, scarce): (usize, &mut usize),
        filter: &Filter,
        lines: &[i16; ORDER],
    ) -> [i16; PART] {
        let Frame { mode, is_bad } = frame;
        let back = self.wave(frame, told, at);
        let mut own = self.pulses(frame, told, (at, scarce), back);
        let wave: [i16; PART] = end(&self.past);
        // (Where a voice is strong its turns are made stronger. What is strong stays so at the end.)
        let strong = (own.sharp > 16384).then(|| {
            wave.map(|wave| {
                let own = twice(mult(wave, own.sharp), own.share);
                round(if mode == M122 { own.wrapping_shr(1) } else { own })
            })
        });
        if !is_bad {
            self.taken.rotate_left(1);
            self.taken[8] = own.share;
        }
        let is_slow = mode <= M590;
        if (self.was_bad || is_bad) && self.is_noise && is_slow {
            if own.share > 12288 {
                own.share = own.share.saturating_sub(12288).wrapping_shr(1).saturating_add(12288);
            }
            own.share = own.share.min(14745);
        }
        let now = Now {
            frame,
            mean: self.mean,
            was_bad: self.was_bad,
            is_noise: self.is_noise,
            voiceless: self.voiceless,
        };
        let even = self.even.next(&now, own.gain, lines);
        let (by, step) = if mode == M122 { (own.share.wrapping_shr(1), 2) } else { (own.share, 1) };
        let sum = |wave: i16, pulse: i16, gain: i16| {
            round(up32(more(twice(wave, by), pulse, gain), step))
        };
        for (to, pulse) in self.past.iter_mut().skip(PAST).zip(own.pulses) {
            *to = sum(*to, pulse, own.gain);
        }
        let is_most = is_slow && self.voiceless > 3 && self.is_noise && is_bad;
        let spread = self.phase.next(own.share, even, is_most);
        if mode != M122 && mode != M102 && mode != M740 && spread < 2 {
            let all = if mode == M795 { &SPREAD_795 } else { &SPREAD };
            own.pulses = spread_by(&own.pulses, if spread == 0 { &all[0] } else { &all[1] });
        }
        let mut to = wave;
        for (to, pulse) in to.iter_mut().zip(own.pulses) {
            *to = sum(*to, pulse, even);
        }
        self.steady(frame, &mut to);
        let mut fed = to;
        if let Some(strong) = strong {
            for (fed, own) in fed.iter_mut().zip(strong) {
                *fed = fed.saturating_add(own);
            }
            if let Some(gain) = level(&to, &fed) {
                fed = fed.map(|own| high(up32(twice(own, gain), 3)));
            }
        }
        let (mut out, is_over) = through(filter, &fed, &self.held);
        if is_over {
            // (Too loud for the throat: all of it a quarter.)
            self.past = self.past.map(|own| own.wrapping_shr(2));
            (out, _) = through(filter, &to.map(|own| own.wrapping_shr(2)), &self.held);
        }
        self.held = end(&out);
        self.past.rotate_left(PART);
        self.back = back;
        out
    }

    /// Keeps noise as loud as it was where frames are missing.
    fn steady(&mut self, frame: Frame, own: &mut [i16; PART]) {
        let sum = own.iter().fold(0, |sum, own| more(sum, *own, *own));
        let mut now = size(sum.wrapping_shr(1));
        let has_trouble = frame.is_bad || self.was_bad;
        let is_noise = self.is_noise && self.trouble < 4 && has_trouble;
        if !is_noise {
            self.loud.rotate_left(1);
            self.loud[8] = now;
            return;
        }
        if frame.mode > M590 || self.voiceless <= 5 {
            return;
        }
        let mut mean = middle(&self.loud);
        let last = self.loud[8];
        let before = self.loud[7].saturating_add(last).wrapping_shr(1).min(last);
        if now >= mean || now <= 5 {
            return;
        }
        let mut most = up(before, 2);
        if self.voiceless < 7 || self.was_bad {
            most = most.saturating_sub(before);
        }
        mean = mean.min(most);
        let by = norm16(now);
        now = part(16383, up(now, by));
        let by = down32(twice(mean, now), 20i16.saturating_sub(by));
        let by = fit(by);
        for own in own {
            *own = low(twice(by, *own).wrapping_shr(11));
        }
    }
}

/// A sample of a frame that says that all is as at the beginning.
const HOME: i16 = 8;

/// Whether a frame says that all is to be as at the beginning.
fn is_home(mode: usize, told: &Told, is_first: bool) -> bool {
    let own = HOMES.get(mode).copied().unwrap_or(&[]);
    let first = FIRST_HOME.get(mode).copied().unwrap_or(0);
    let count = if is_first { first } else { own.len() };
    !own.is_empty() && own.iter().zip(&told.all).take(count).all(|(one, other)| one == other)
}

/// The square root of a number, of 2^-2.
fn size(own: i32) -> i16 {
    if own <= 0 {
        return 0;
    }
    let by = norm32(own) & !1;
    let own = up32(own, by).wrapping_shr(9);
    let at = usize::try_from(high(own).saturating_sub(16)).unwrap_or(0);
    let own = curve(&ROOTS, at, low(own.wrapping_shr(1)) & i16::MAX);
    low(down32(own, by.wrapping_shr(1).saturating_add(15)).wrapping_shr(2))
}

/// The filters of the four parts of a frame, on the way from the last throat to the new. The fastest mode tells one in the middle too.
fn between(last: &[i16; ORDER], middle: Option<&[i16; ORDER]>, new: &[i16; ORDER]) -> [Filter; 4] {
    let mix = |one: &[i16; ORDER], other: &[i16; ORDER], by: fn(i16, i16) -> i16| {
        let mut to = [0; ORDER];
        for ((to, one), other) in to.iter_mut().zip(one).zip(other) {
            *to = by(*one, *other);
        }
        filter(&to)
    };
    let half = |one: i16, other: i16| (one >> 1).saturating_add(other >> 1);
    let most = |one: i16, other: i16| (other >> 2).saturating_add(one.saturating_sub(one >> 2));
    match middle {
        Some(middle) => {
            [mix(middle, last, half), filter(middle), mix(middle, new, half), filter(new)]
        }
        None => [mix(last, new, most), mix(last, new, half), mix(new, last, most), filter(new)],
    }
}

/// The frequencies of a part, on the way from the last to the new.
fn towards(last: &[i16; ORDER], new: &[i16; ORDER], at: usize) -> [i16; ORDER] {
    let mut to = *new;
    for (to, last) in to.iter_mut().zip(last) {
        let (one, other) = (*last, *to);
        *to = match at {
            0 => one.saturating_sub(one >> 2).saturating_add(other >> 2),
            1 => (one >> 1).saturating_add(other >> 1),
            2 => (one >> 2).saturating_add(other.saturating_sub(other >> 2)),
            _ => other,
        };
    }
    to
}

/// How far back sound is taken from, and how many thirds of a sample more.
fn thirds(own: i16, before: i16, is_whole: bool, mode: usize) -> (i16, i16) {
    if is_whole {
        if own >= 197 {
            return (own.saturating_sub(112), 0);
        }
        let back = mult(own.saturating_add(2), 10923).saturating_add(19);
        return (back, own.saturating_sub(back.saturating_mul(3)).saturating_add(58));
    }
    let (below, range) = if mode == M795 { (10, 19) } else { (5, 9) };
    let least = before.saturating_sub(below).max(NEAREST);
    let least = least.min(FARTHEST.saturating_sub(range));
    if !matches!(mode, M475 | M515 | M590 | M670) {
        let whole = mult(own.saturating_add(2), 10923).saturating_sub(1);
        let third = own.saturating_sub(2).saturating_sub(whole.saturating_mul(3));
        return (whole.saturating_add(least), third);
    }
    // (Four bits: whole samples far from the before, and thirds near to it.)
    let near =
        before.min(least.saturating_add(5)).max(least.saturating_add(range).saturating_sub(4));
    match own {
        ..4 => (near.saturating_sub(5).saturating_add(own), 0),
        4..12 => {
            let whole = mult(own.saturating_sub(5), 10923).saturating_sub(1);
            let third = own.saturating_sub(9).saturating_sub(whole.saturating_mul(3));
            (whole.saturating_add(near), third)
        }
        _ => (own.saturating_sub(11).saturating_add(near), 0),
    }
}

/// The same in sixths, for the fastest mode.
fn sixths(own: i16, before: i16, is_whole: bool) -> (i16, i16) {
    if is_whole {
        if own >= 463 {
            return (own.saturating_sub(368), 0);
        }
        let back = mult(own.saturating_add(5), 5462).saturating_add(17);
        return (back, own.saturating_sub(back.saturating_mul(6)).saturating_add(105));
    }
    let least = before.saturating_sub(5).max(NEAREST_FASTEST).min(FARTHEST.saturating_sub(9));
    let whole = mult(own.saturating_add(5), 5462).saturating_sub(1);
    let sixth = own.saturating_sub(3).saturating_sub(whole.saturating_mul(6));
    (whole.saturating_add(least), sixth)
}

/// Takes earlier sound for a part, from so far back and so many sixths of a sample.
fn take(past: &mut [i16; PAST + PART], back: i16, sixths: i16) {
    let (back, step) = if sixths > 0 {
        (back.saturating_add(1), 6i16.saturating_sub(sixths))
    } else {
        (back, sixths.saturating_neg())
    };
    let back = usize::try_from(back).unwrap_or(0);
    let step = usize::try_from(step).unwrap_or(0);
    for at in PAST..PAST + PART {
        let from = at.saturating_sub(back).saturating_sub(9);
        let Some(near) = past.get(from..).and_then(|own| own.first_chunk::<20>()) else { return };
        let (first, last) = near.as_slice().split_at_checked(10).unwrap_or_default();
        let mut sum = 0;
        let taps = |from: usize| TAPS.iter().skip(from).step_by(6);
        let one = first.iter().rev().zip(taps(step));
        let other = last.iter().zip(taps(6usize.saturating_sub(step)));
        for ((own, by), (next, other)) in one.zip(other) {
            sum = more(more(sum, *own, *by), *next, *other);
        }
        if let Some(to) = past.get_mut(at) {
            *to = round(sum);
        }
    }
}

/// Puts pulses again where a turn of the voice is over.
fn repeat(own: &mut [i16; PART], back: i16, by: i16) {
    let back = usize::try_from(back).unwrap_or(0);
    for at in back..PART {
        let before = own.get(at.wrapping_sub(back)).copied().unwrap_or(0);
        if let Some(to) = own.get_mut(at) {
            *to = to.saturating_add(mult(before, by));
        }
    }
}

/// Pulses each of which is spread over a part, round its end.
fn spread_by(own: &[i16; PART], by: &[i16; PART]) -> [i16; PART] {
    let mut to = [0i16; PART];
    for (pulse, at) in own.iter().zip(0..PART).filter(|(pulse, _)| **pulse != 0) {
        let (before, after) = to.split_at_mut_checked(at).unwrap_or_default();
        for (to, by) in after.iter_mut().chain(before).zip(by) {
            *to = to.saturating_add(mult(*pulse, *by));
        }
    }
    to
}

/// The pulses of a part.
fn pulses(mode: usize, told: &mut Told, part: usize) -> [i16; PART] {
    /// What three bits say: numbers that are next to each other differ in one bit.
    const GRAY: [usize; 8] = [0, 1, 3, 2, 5, 6, 4, 7];
    let mut to = [0i16; PART];
    if mode == M122 {
        let mut own = [0; 10];
        own.fill_with(|| told.place());
        for (at, other) in (0usize..5).zip(5usize..) {
            let place = |own: usize| {
                GRAY.get(own & 7).copied().unwrap_or(0).wrapping_mul(5).wrapping_add(at)
            };
            let first = own.get(at).copied().unwrap_or(0);
            let second = own.get(other).copied().unwrap_or(0);
            let size = if first & 8 == 0 { 4096 } else { -4096 };
            pair(&mut to, place(first), place(second), size);
        }
        return to;
    }
    if mode == M102 {
        let mut signs = [0; 4];
        signs.fill_with(|| told.place());
        let places = eight([told.place(), told.place(), told.place()]);
        let (one, other) = places.split_at_checked(4).unwrap_or_default();
        for (((one, other), sign), at) in one.iter().zip(other).zip(signs).zip(0usize..4) {
            let place = |own: usize| own.wrapping_mul(4).wrapping_add(at);
            pair(&mut to, place(*one), place(*other), if sign == 0 { PULSE } else { -PULSE });
        }
        return to;
    }
    let (own, signs) = (told.place(), told.place());
    let bits =
        |at: u32, count: u32| own.wrapping_shr(at) & 1usize.wrapping_shl(count).wrapping_sub(1);
    let gray = |at: u32| GRAY.get(bits(at, 3)).copied().unwrap_or(0).wrapping_mul(5);
    let five = |at: u32| bits(at, 3).wrapping_mul(5);
    let (all, count) = match mode {
        M475 | M515 => {
            let from = bits(6, 1).wrapping_mul(8).wrapping_add(part.wrapping_mul(2));
            let from = |at: usize| STARTS.get(from.wrapping_add(at)).copied().unwrap_or(0);
            ([five(0).wrapping_add(from(0)), five(3).wrapping_add(from(1)), 0, 0], 2)
        }
        M590 => {
            let last = [0usize, 1, 2, 4].get(bits(4, 2)).copied().unwrap_or(0);
            let one = five(1).wrapping_add(1).wrapping_add(bits(0, 1).wrapping_mul(2));
            ([one, five(6).wrapping_add(last), 0, 0], 2)
        }
        M670 => {
            let two = five(4).wrapping_add(1).wrapping_add(bits(3, 1).wrapping_mul(2));
            let three = five(8).wrapping_add(2).wrapping_add(bits(7, 1).wrapping_mul(2));
            ([five(0), two, three, 0], 3)
        }
        _ => {
            let four = gray(10).wrapping_add(3).wrapping_add(bits(9, 1));
            ([gray(0), gray(3).wrapping_add(1), gray(6).wrapping_add(2), four], 4)
        }
    };
    for (place, at) in all.iter().zip(0u32..4).take(count) {
        if let Some(to) = to.get_mut(*place) {
            *to = if signs.wrapping_shr(at) & 1 == 1 { PULSE } else { -PULSE - 1 };
        }
    }
    to
}

/// Where the two pulses of the slowest modes begin, for each part and both ways.
const STARTS: [usize; 16] = [0, 2, 0, 3, 0, 2, 0, 3, 1, 3, 2, 4, 1, 4, 1, 4];

/// Two pulses of one track. The second is the other way round if it is before the first.
fn pair(to: &mut [i16; PART], first: usize, second: usize, size: i16) {
    if let Some(to) = to.get_mut(first) {
        *to = size;
    }
    if let Some(to) = to.get_mut(second) {
        *to = to.saturating_add(if second < first { size.saturating_neg() } else { size });
    }
}

/// The eight places that the mode of 10.2 kbit/s tells by three numbers.
fn eight([one, two, three]: [usize; 3]) -> [usize; 8] {
    // (Ten bits have three numbers below ten: their halves are of five, and the three odd bits come last.)
    let ten = |own: usize| {
        let (high, low) = (own.wrapping_shr(3).min(124), own & 7);
        let rest = high % 25;
        let twice =
            |own: usize, bit: u32| own.wrapping_mul(2).wrapping_add(low.wrapping_shr(bit) & 1);
        (twice(rest % 5, 0), twice(rest / 5, 1), twice(high / 25, 2))
    };
    let (one, two) = (ten(one), ten(two));
    let high = three.wrapping_shr(2).wrapping_mul(25).wrapping_add(12).wrapping_shr(5);
    let (tens, mut ones) = (high / 5, high % 5);
    if tens & 1 == 1 {
        ones = 4usize.saturating_sub(ones);
    }
    let fourth = ones.wrapping_mul(2).wrapping_add(three & 1);
    let last = tens.wrapping_mul(2).wrapping_add(three.wrapping_shr(1) & 1);
    [one.0, one.2, two.0, fourth, one.1, two.2, two.1, last]
}

impl After {
    /// Makes the noise less that is between the frequencies of a voice.
    fn run(&mut self, mode: usize, own: &mut [i16; FRAME], filters: &[Filter; 4]) {
        /// How much of a throat is taken away and put on again, by its places (of 2^15): 0.55 and 0.7 to their powers; and in the two fastest modes
        /// 0.7 and 0.75.
        const AWAY: [i16; ORDER] = [18022, 9912, 5451, 2998, 1649, 907, 499, 274, 151, 83];
        const MIDDLE: [i16; ORDER] = [22938, 16057, 11240, 7868, 5508, 3856, 2699, 1889, 1322, 925];
        const ON: [i16; ORDER] = [24576, 18432, 13824, 10368, 7776, 5832, 4374, 3281, 2461, 1846];
        let (away, on) = if mode >= M102 { (MIDDLE, ON) } else { (AWAY, MIDDLE) };
        for (to, own) in self.own.iter_mut().skip(ORDER).zip(own.iter()) {
            *to = *own;
        }
        let parts = own.as_chunks_mut::<PART>().0.iter_mut().zip(filters);
        for ((to, filter), at) in parts.zip([0usize, 40, 80, 120]) {
            let (away, on) = (less_of(filter, &away), less_of(filter, &on));
            let mut rest = [0i16; PART];
            for (to, at) in rest.iter_mut().zip(at..FRAME) {
                let near = self.own.get(at..).and_then(|own| own.first_chunk::<11>());
                let near = near.into_iter().flatten().rev();
                let sum = near.zip(&away).fold(0, |sum, (own, by)| more(sum, *own, *by));
                *to = round(up32(sum, 3));
            }
            self.flat(&away, &on, &mut rest);
            (*to, _) = through(&on, &rest, &self.held);
            self.held = end(to);
            let before = self.own.get(at.saturating_add(ORDER)..).and_then(|own| own.first_chunk());
            let before = before.copied().unwrap_or([0; PART]);
            self.loud(&before, to);
        }
        let last: [i16; ORDER] = end(&self.own);
        for (to, own) in self.own.iter_mut().zip(last) {
            *to = own;
        }
    }

    /// Takes away how much duller or sharper the two filters make sound.
    fn flat(&mut self, away: &Filter, on: &Filter, own: &mut [i16; PART]) {
        let mut one = [0i16; 22];
        for (to, own) in one.iter_mut().zip(away) {
            *to = *own;
        }
        let (own_of, _) = through(on, &one, &[0; ORDER]);
        let sum = own_of.iter().fold(0, |sum, own| more(sum, *own, *own));
        let next = own_of.iter().zip(own_of.iter().skip(1));
        let next = next.fold(0, |sum, (own, next)| more(sum, *own, *next));
        // (0.8 of it.)
        let by = part(mult(high(next).max(0), 26214), high(sum));
        for own in own {
            let now = *own;
            *own = now.saturating_sub(mult(by, self.last));
            self.last = now;
        }
    }

    /// Makes sound as loud as it was before.
    fn loud(&mut self, before: &[i16; PART], own: &mut [i16; PART]) {
        /// How much of the last gain stays in the next, of 2^15: 0.9.
        const STAYS: i16 = 29491;
        let Some(gain) = level(before, own) else {
            self.gain = 0;
            return;
        };
        let new = mult(gain, i16::MAX - STAYS);
        for own in own {
            self.gain = mult(self.gain, STAYS).saturating_add(new);
            *own = high(up32(twice(*own, self.gain), 3));
        }
    }
}

/// A filter with its peaks less.
fn less_of(own: &Filter, by: &[i16; ORDER]) -> Filter {
    let mut to = *own;
    for (to, by) in to.iter_mut().skip(1).zip(by) {
        *to = round(twice(*to, *by));
    }
    to
}

impl Rest {
    /// Takes away what is below 60 Hz, and makes the rest twice as loud.
    fn run(&mut self, own: &mut [i16; FRAME]) {
        for own in own {
            let [one, two] = self.own;
            self.own = [*own, one];
            let sum = times(self.one, 15836).saturating_add(times(self.two, -7667));
            let sum = more(more(more(sum, *own, 7699), one, -15398), two, 7699);
            let sum = up32(sum, 2);
            *own = round(up32(sum, 1));
            self.two = self.one;
            self.one = split(sum);
        }
    }
}
