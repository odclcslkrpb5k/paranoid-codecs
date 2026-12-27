//! One channel of speech: what a frame says, and the samples made of it (RFC 6716, 4.2.7).

use crate::gaps::{Comfort, Last};
use crate::lots::{
    BLENDS, EVEN_4, EVEN_6, EVEN_8, FILTER_0, FILTER_1, FILTER_2, FILTER_BOOK, FILTERS_0,
    FILTERS_1, FILTERS_2, HALVES, HALVES_2, HALVES_4, HALVES_8, HALVES_16, KEEPS, KEPT, KINDS,
    KINDS_QUIET, LOUD, LOUDER, LOW_BITS, PATHS_10, PATHS_10_NARROW, PATHS_20, PATHS_20_NARROW,
    PITCH, PITCH_NEXT, PULSES, RATES, SIGNS, WAYS_10, WAYS_10_NARROW, WAYS_20, WAYS_20_NARROW,
};
use crate::range::Range;
use crate::rise::Rise;
use crate::shape::{self, Book, Filter, ORDER, book, duller_rounded};
use crate::whole::{clip, either, inverse, lot, power, raise, ratio, round, times, times_half};

/// Thousands of samples a second at the most.
const FAST: usize = 16;
/// Samples of 20 ms at the most: of a frame, and what is kept of the time before.
pub(crate) const FULL: usize = 20 * FAST;
/// Parts of a frame at the most, of 5 ms each.
pub(crate) const PARTS: usize = 4;
/// Samples of a part at the most.
const PART: usize = 5 * FAST;
/// Numbers of a pitch filter.
pub(crate) const TAPS: usize = 5;
/// Samples whose pulses are told together.
const GROUP: usize = 16;

/// What a frame is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Sort {
    #[default]
    Quiet,
    Unvoiced,
    /// It has a pitch.
    Voiced,
}

/// How a frame depends on the one before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum After {
    /// Not at all.
    Nothing,
    /// Only by its sound, as the one before had no side.
    Sound,
    /// Some of it is told by how it differs.
    Frame,
}

/// What a frame says.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Told {
    pub(crate) sort: Sort,
    is_offset: bool,
    loud: [i32; PARTS],
    shape: usize,
    steps: [i32; ORDER],
    /// From where on the shape is this one, in quarters of a frame's first half.
    blend: i32,
    lag: i32,
    way: usize,
    book: usize,
    filters: [usize; PARTS],
    keep: usize,
    seed: i32,
}

/// What a frame's sound is made with.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Plan {
    /// The pitch of each part, in samples.
    pub(crate) lags: [i32; PARTS],
    /// How loud each is, in 1/65536.
    pub(crate) loud: [i32; PARTS],
    /// The filters of both halves.
    pub(crate) shapes: [Filter; 2],
    /// The pitch filters, in 1/16384.
    pub(crate) taps: [[i32; TAPS]; PARTS],
    /// How much of the pitch before is kept, in 1/16384.
    pub(crate) keep: i32,
}

/// One channel.
#[derive(Clone, Debug)]
pub(crate) struct Voice {
    /// Thousands of samples a second, or 0 if there was no frame.
    pub(crate) rate: usize,
    pub(crate) parts: usize,
    /// How loud the last part was, in 1/65536.
    before: i32,
    /// What the filters are given, in 1/16384: of the last frame.
    pub(crate) pulses: [i32; FULL],
    /// The last samples as they left the filter, before they were made louder.
    pub(crate) past: [i32; ORDER],
    /// The sound of 20 ms, and room for half a frame.
    pub(crate) sound: [i32; FULL + 2 * PART],
    pub(crate) lag: i32,
    pub(crate) level: i32,
    pub(crate) shape: [i32; ORDER],
    /// There was no frame since the start.
    pub(crate) is_new: bool,
    /// Of the last frame that was read, sounding or not: whether it had a pitch, and which.
    last_sort: Sort,
    last_lag: i32,
    pub(crate) rise: Rise,
    /// What the last frame that was played was.
    pub(crate) sort: Sort,
    /// How many frames in a row are missing.
    pub(crate) lost: u32,
    pub(crate) last: Last,
    pub(crate) comfort: Comfort,
}

impl Voice {
    pub(crate) fn new() -> Self {
        Self {
            rate: 0,
            parts: 0,
            before: 1 << 16,
            pulses: [0; FULL],
            past: [0; ORDER],
            sound: [0; FULL + 2 * PART],
            lag: 0,
            level: 0,
            shape: [0; ORDER],
            is_new: true,
            last_sort: Sort::Quiet,
            last_lag: 0,
            rise: Rise::new(FAST),
            sort: Sort::Quiet,
            lost: 0,
            last: Last::default(),
            comfort: Comfort::default(),
        }
    }

    pub(crate) fn part(&self) -> usize {
        self.rate.saturating_mul(5)
    }

    /// Samples of a frame.
    pub(crate) fn count(&self) -> usize {
        self.part().saturating_mul(self.parts)
    }

    /// Samples of 20 ms.
    pub(crate) fn kept(&self) -> usize {
        self.part().saturating_mul(PARTS)
    }

    pub(crate) fn book(&self) -> Book {
        book(self.rate)
    }

    /// Forgets the sound before, as the side does when there was none.
    pub(crate) fn hush(&mut self) {
        self.sound.fill(0);
        self.past.fill(0);
        self.lag = 100;
        self.level = 10;
        self.sort = Sort::Quiet;
        self.is_new = true;
    }

    /// The frames that come have so many samples and parts.
    pub(crate) fn set(&mut self, rate: usize, parts: usize) {
        self.parts = parts;
        if self.rate != rate {
            self.rate = rate;
            self.rise = Rise::new(rate);
            self.hush();
        }
    }

    /// Reads all of a frame but its pulses.
    pub(crate) fn read(&mut self, range: &mut Range<'_>, has_voice: bool, after: After) -> Told {
        let kind = if has_voice {
            range.pick(&KINDS, 8).saturating_add(2)
        } else {
            range.pick(&KINDS_QUIET, 8)
        };
        let sort = match kind >> 1 {
            0 => Sort::Quiet,
            1 => Sort::Unvoiced,
            _ => Sort::Voiced,
        };
        let mut own = Told { sort, is_offset: kind & 1 == 1, blend: 4, ..Told::default() };
        let is_next = after == After::Frame;
        for (at, to) in (0..self.parts).zip(&mut own.loud) {
            *to = if at == 0 && !is_next {
                let odds = match sort {
                    Sort::Quiet => &LOUD[0],
                    Sort::Unvoiced => &LOUD[1],
                    Sort::Voiced => &LOUD[2],
                };
                range.value(odds).wrapping_mul(8).wrapping_add(range.value(&EVEN_8))
            } else {
                range.value(&LOUDER)
            };
        }
        (own.shape, own.steps) = shape::read(range, &self.book(), sort == Sort::Voiced);
        if self.parts == PARTS {
            own.blend = range.value(&BLENDS);
        }
        if sort == Sort::Voiced {
            self.read_pitch(range, &mut own, after);
        }
        self.last_sort = sort;
        own.seed = range.value(&EVEN_4);
        own
    }

    fn read_pitch(&mut self, range: &mut Range<'_>, own: &mut Told, after: After) {
        let mut step = 0;
        if after == After::Frame && self.last_sort == Sort::Voiced {
            step = range.value(&PITCH_NEXT);
        }
        own.lag = if step > 0 {
            self.last_lag.wrapping_add(step).wrapping_sub(9)
        } else {
            let half = i32::try_from(self.rate >> 1).unwrap_or(0);
            let low = match self.rate {
                8 => &EVEN_4[..],
                12 => &EVEN_6,
                _ => &EVEN_8,
            };
            range.value(&PITCH).wrapping_mul(half).wrapping_add(range.value(low))
        };
        self.last_lag = own.lag;
        let ways = match (self.rate, self.parts) {
            (8, PARTS) => &WAYS_20_NARROW[..],
            (8, _) => &WAYS_10_NARROW,
            (_, PARTS) => &WAYS_20,
            _ => &WAYS_10,
        };
        own.way = range.pick(ways, 8);
        own.book = range.pick(&FILTER_BOOK, 8);
        let odds = match own.book {
            0 => &FILTER_0[..],
            1 => &FILTER_1,
            _ => &FILTER_2,
        };
        for to in own.filters.iter_mut().take(self.parts) {
            *to = range.pick(odds, 8);
        }
        if after == After::Nothing {
            own.keep = range.pick(&KEPT, 8);
        }
    }

    /// Makes of what a frame says what its sound is made with.
    pub(crate) fn plan(&mut self, told: &mut Told, after: After) -> Plan {
        /// How much duller the filters after a gap are: 0.97.
        const DULL: i32 = 63_570;
        let mut own = Plan::default();
        self.set_loud(&told.loud, &mut own.loud, after);
        let book = self.book();
        let shape = shape::make(&book, told.shape, &told.steps);
        let filter = shape::filter(&shape, book.order);
        own.shapes = [filter; 2];
        if self.is_new {
            told.blend = 4;
        }
        if told.blend < 4 {
            let mut mixed = self.shape;
            for (to, own) in mixed.iter_mut().zip(shape) {
                *to = to.wrapping_add(own.wrapping_sub(*to).wrapping_mul(told.blend) >> 2);
            }
            own.shapes[0] = shape::filter(&mixed, book.order);
        }
        self.shape = shape;
        if self.lost > 0 {
            for own in &mut own.shapes {
                duller_rounded(own.get_mut(..book.order).unwrap_or_default(), DULL);
            }
        }
        if told.sort == Sort::Voiced {
            own.lags = self.lags(told);
            for (to, filter) in own.taps.iter_mut().zip(told.filters).take(self.parts) {
                let taps = match told.book {
                    0 => FILTERS_0.get(filter),
                    1 => FILTERS_1.get(filter),
                    _ => FILTERS_2.get(filter),
                };
                *to = taps.map_or([0; TAPS], |own| own.map(|own| i32::from(own).wrapping_mul(128)));
            }
            own.keep = KEEPS.get(told.keep).copied().unwrap_or(0);
        }
        own
    }

    fn set_loud(&mut self, steps: &[i32; PARTS], to: &mut [i32; PARTS], after: After) {
        /// The largest loudness, of steps of 1.37 dB from 2 dB on.
        const TOP: i32 = 63;
        /// From here on, less the last level, steps up are twice as large. (2 * 36 - 64.)
        const DOUBLE: i32 = 8;
        /// A step in 1/128 of a doubling, times 65,536; and the lowest loudness.
        const STEP: i32 = 1_907_825;
        const FIRST: i32 = 2090;
        for (at, (to, step)) in (0..self.parts).zip(to.iter_mut().zip(steps)) {
            let level = self.level;
            let own = if at == 0 && after != After::Frame {
                (*step).max(level.wrapping_sub(16))
            } else {
                let step = step.wrapping_sub(4);
                let edge = level.wrapping_add(DOUBLE);
                let more = if step > edge { step.wrapping_sub(edge) } else { 0 };
                level.wrapping_add(step).wrapping_add(more)
            };
            self.level = own.clamp(0, TOP);
            // (The step has more than 16 bits: its whole part is by itself.)
            let own = times(STEP, self.level).wrapping_add(FIRST);
            *to = power(own.min(3967));
        }
    }

    /// The pitch of each part, from 2 to 18 ms.
    fn lags(&self, told: &Told) -> [i32; PARTS] {
        let rate = i32::try_from(self.rate).unwrap_or(0);
        let (least, most) = (rate.wrapping_mul(2), rate.wrapping_mul(18));
        let own = least.wrapping_add(told.lag);
        std::array::from_fn(|part| {
            let path = match (self.rate, self.parts) {
                (8, PARTS) => PATHS_20_NARROW.get(part).and_then(|own| own.get(told.way)),
                (8, _) => PATHS_10_NARROW.get(part).and_then(|own| own.get(told.way)),
                (_, PARTS) => PATHS_20.get(part).and_then(|own| own.get(told.way)),
                _ => PATHS_10.get(part).and_then(|own| own.get(told.way)),
            };
            path.map_or(0, |path| own.wrapping_add(i32::from(*path)).max(least).min(most))
        })
    }

    /// Makes the samples of a frame, of 16 bits.
    pub(crate) fn play(&mut self, told: &Told, plan: &mut Plan, pulses: &Pulses, to: &mut [i32]) {
        self.set_pulses(told, pulses);
        let book = self.book();
        let (part, kept, count) = (self.part(), self.kept(), self.count());
        // (The pitch's memory, in 1/32768 of the loudness.)
        let mut pitch = [0i32; 2 * FULL];
        for at in 0..self.parts {
            let get = |own: &[i32; PARTS]| own.get(at).copied().unwrap_or(0);
            let filter = either(at > 1, &plan.shapes);
            let mut taps = plan.taps.get(at).copied().unwrap_or_default();
            let loud = get(&plan.loud);
            let by = if loud == self.before { 1 << 16 } else { ratio(self.before, loud, 16) };
            if by != 1 << 16 {
                for own in &mut self.past {
                    *own = times(by, *own);
                }
            }
            self.before = loud;
            let mut is_voiced = told.sort == Sort::Voiced;
            if self.lost > 0 && self.sort == Sort::Voiced && !is_voiced && at < 2 {
                // (After a gap the pitch dies away.)
                taps = [0, 0, 1 << 12, 0, 0];
                is_voiced = true;
                if let Some(to) = plan.lags.get_mut(at) {
                    *to = self.lag;
                }
            }
            let start = at.saturating_mul(part);
            let from = start.saturating_add(kept);
            let mut given = [0i32; PART];
            let given = given.get_mut(..part).unwrap_or_default();
            let own = self.pulses.get(start..start.saturating_add(part)).unwrap_or_default();
            given.copy_from(own);
            if is_voiced {
                let lag = usize::try_from(get(&plan.lags)).unwrap_or(0);
                let back = lag.saturating_add(TAPS / 2);
                let memory = pitch.get_mut(from.saturating_sub(back)..from).unwrap_or_default();
                if at == 0 || (at == 2 && told.blend < 4) {
                    if at == 2 {
                        let done = to.get(..start).unwrap_or_default();
                        self.sound.get_mut(kept..).unwrap_or_default().copy_from(done);
                    }
                    let mut by = inverse(loud, 47);
                    if at == 0 {
                        by = times_half(by, plan.keep).wrapping_shl(2);
                    }
                    let sound = self.sound.get(..from).unwrap_or_default();
                    leave(sound, filter, book.order, |own| times_half(by, own), memory);
                } else if by != 1 << 16 {
                    for own in memory {
                        *own = times(by, *own);
                    }
                }
                add_pitch(&mut pitch, from, back, &taps, given);
            }
            let own = to.get_mut(start..start.saturating_add(part)).unwrap_or_default();
            filter_up(&mut self.past, given, filter, book.order, loud >> 6, own);
        }
        self.keep(to.get(..count).unwrap_or_default());
    }

    /// Keeps the frame's sound for the next one.
    pub(crate) fn keep(&mut self, own: &[i32]) {
        let kept = self.kept();
        let rest = kept.saturating_sub(own.len());
        let all = self.sound.get_mut(..kept).unwrap_or_default();
        for at in 0..rest {
            let own = all.get(at.saturating_add(own.len())).copied().unwrap_or(0);
            if let Some(to) = all.get_mut(at) {
                *to = own;
            }
        }
        all.get_mut(rest..).unwrap_or_default().copy_from(own);
    }

    /// Makes of the numbers of pulses what the filters are given.
    fn set_pulses(&mut self, told: &Told, pulses: &Pulses) {
        /// By how much a pulse is less than it says, in 1/16384.
        const LESS: i32 = 80 << 4;
        let offset = match (told.sort == Sort::Voiced, told.is_offset) {
            (false, false) | (true, true) => 100 << 4,
            (false, true) => 240 << 4,
            (true, false) => 32 << 4,
        };
        let mut seed = told.seed;
        let count = self.count();
        for (to, own) in self.pulses.iter_mut().zip(pulses.as_flattened()).take(count) {
            seed = lot(seed);
            let level = own.wrapping_shl(14).wrapping_sub(own.signum().wrapping_mul(LESS));
            let level = level.wrapping_add(offset);
            *to = if seed < 0 { level.wrapping_neg() } else { level };
            seed = seed.wrapping_add(*own);
        }
    }
}

/// Copies as many as there are of both.
pub(crate) trait CopyFrom {
    fn copy_from(&mut self, from: &[i32]);
}

impl CopyFrom for [i32] {
    fn copy_from(&mut self, from: &[i32]) {
        for (to, own) in self.iter_mut().zip(from) {
            *to = *own;
        }
    }
}

/// What a filter would have to be given to make a sound: of its last samples as many as there is room for.
pub(crate) fn leave(
    sound: &[i32],
    filter: &Filter,
    order: usize,
    make: impl Fn(i32) -> i32,
    to: &mut [i32],
) {
    let first = sound.len().saturating_sub(to.len().saturating_add(order));
    let filter = filter.get(..order).unwrap_or_default();
    let sound = sound.get(first..).unwrap_or_default();
    for (to, own) in to.iter_mut().zip(sound.windows(order.saturating_add(1))) {
        let Some((now, before)) = own.split_last() else { continue };
        let foretold = before
            .iter()
            .rev()
            .zip(filter)
            .fold(0i32, |all, (own, by)| all.wrapping_add(own.wrapping_mul(*by)));
        *to = make(clip(round(now.wrapping_shl(12).wrapping_sub(foretold), 12)));
    }
}

/// Adds to a part's pulses the sound of a pitch before, and puts the sum into the pitch's memory.
fn add_pitch(
    pitch: &mut [i32; 2 * FULL],
    from: usize,
    back: usize,
    taps: &[i32; TAPS],
    given: &mut [i32],
) {
    for (at, own) in (from..usize::MAX).zip(given) {
        let start = at.saturating_sub(back);
        let Some(before) = pitch.get(start..start.saturating_add(TAPS)) else { return };
        let sum = before
            .iter()
            .rev()
            .zip(taps)
            .fold(2i32, |all, (own, by)| all.wrapping_add(times_half(*own, *by)));
        *own = own.wrapping_add(sum.wrapping_shl(1));
        if let Some(to) = pitch.get_mut(at) {
            *to = own.wrapping_shl(1);
        }
    }
}

/// Makes sound of what is given to the filter, and makes it as loud as it is to be.
fn filter_up(
    past: &mut [i32; ORDER],
    given: &[i32],
    filter: &Filter,
    order: usize,
    loud: i32,
    to: &mut [i32],
) {
    let mut all = [0i32; ORDER + PART];
    let (before, now) = all.split_at_mut_checked(ORDER).unwrap_or_default();
    before.copy_from(past);
    now.copy_from(given);
    filter_on(&mut all, filter, order, given.len());
    let made = all.get(ORDER..).unwrap_or_default();
    for (to, own) in to.iter_mut().zip(made) {
        *to = clip(round(times(*own, loud), 8));
    }
    past.copy_from(all.get(given.len()..).unwrap_or_default());
}

/// Makes sound of what is given, in its place: after the samples before it.
pub(crate) fn filter_on(all: &mut [i32], filter: &Filter, order: usize, count: usize) {
    // (Ten or sixteen numbers, each known when this is compiled: it is most of the work of speech.)
    if order == ORDER {
        run::<ORDER>(all, filter, count);
    } else {
        run::<10>(all, filter, count);
    }
}

#[inline]
fn run<const N: usize>(all: &mut [i32], filter: &Filter, count: usize) {
    let half = i32::try_from(N >> 1).unwrap_or(0);
    let Some(filter) = filter.first_chunk::<N>() else { return };
    for at in 0..count {
        let Some(own) = all.get_mut(at..at.saturating_add(ORDER).saturating_add(1)) else { return };
        let Some((now, before)) = own.split_last_mut() else { return };
        let Some(before) = before.last_chunk::<N>() else { return };
        let mut sum = half;
        for (own, by) in before.iter().rev().zip(filter) {
            sum = sum.wrapping_add(times_half(*own, *by));
        }
        *now = now.saturating_add(raise(sum, 4));
    }
}

/// The pulses of a frame, 16 samples together.
pub(crate) type Pulses = [[i32; GROUP]; FULL / GROUP];

/// Reads the pulses of so many samples.
pub(crate) fn read_pulses(range: &mut Range<'_>, told: &Told, count: usize) -> Pulses {
    /// This many are not told as such: then there is a lower bit of each, and the rest is told again.
    const MORE: usize = 17;
    /// After so many lower bits there are no more.
    const BITS: u32 = 10;
    let is_voiced = told.sort == Sort::Voiced;
    let rate = range.pick(either(is_voiced, &RATES), 8);
    let count = count.div_ceil(GROUP);
    let mut own: Pulses = [[0; GROUP]; FULL / GROUP];
    let mut sums = [(0usize, 0u32); FULL / GROUP];
    for sum in sums.iter_mut().take(count) {
        let mut odds = PULSES.get(rate).map(|own| &own[..]).unwrap_or_default();
        loop {
            sum.0 = range.pick(odds, 8);
            if sum.0 < MORE || sum.1 >= BITS {
                break;
            }
            sum.1 = sum.1.saturating_add(1);
            odds = &PULSES[9];
            if sum.1 == BITS {
                odds = odds.get(1..).unwrap_or_default();
            }
        }
    }
    for (to, sum) in own.iter_mut().zip(sums).take(count) {
        share(range, to, sum.0, &[&HALVES_16, &HALVES_8, &HALVES_4, &HALVES_2]);
    }
    for (to, sum) in own.iter_mut().zip(sums).take(count).filter(|own| own.1.1 > 0) {
        for to in to {
            for _ in 0..sum.1 {
                *to = to.wrapping_mul(2).wrapping_add(range.value(&LOW_BITS));
            }
        }
    }
    let kind = usize::from(told.is_offset).saturating_add(match told.sort {
        Sort::Quiet => 0,
        Sort::Unvoiced => 2,
        Sort::Voiced => 4,
    });
    let odds = SIGNS.as_chunks::<7>().0.get(kind).copied().unwrap_or_default();
    for (to, sum) in own.iter_mut().zip(sums).take(count) {
        // (Where there are lower bits, the number of pulses can be 0.)
        if sum.0 == 0 && sum.1 == 0 {
            continue;
        }
        let odds = [odds.get(sum.0.min(6)).copied().unwrap_or(0), 0];
        for to in to.iter_mut().filter(|own| **own > 0) {
            if range.pick(&odds, 8) == 0 {
                *to = to.wrapping_neg();
            }
        }
    }
    own
}

/// Reads how pulses are shared by both halves of samples, and so on until each has its own.
fn share(range: &mut Range<'_>, to: &mut [i32], sum: usize, odds: &[&[u8; 152]]) {
    let Some((own, rest)) = odds.split_first() else {
        if let Some(to) = to.first_mut() {
            *to = i32::try_from(sum).unwrap_or(0);
        }
        return;
    };
    // (Where there is none, nothing is told.)
    if sum == 0 {
        return;
    }
    let from = HALVES.get(sum).copied().unwrap_or(0);
    let first = range.pick(own.get(from..).unwrap_or_default(), 8).min(sum);
    let (low, high) = to.split_at_mut_checked(to.len() >> 1).unwrap_or_default();
    share(range, low, first, rest);
    share(range, high, sum.saturating_sub(first), rest);
}
