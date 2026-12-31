//! Two sides made of one sound, as USAC tells (ISO/IEC 23003-3, 7.11, after ISO/IEC 23003-1, 6.4 to 6.8): each has some of the sound, some
//! of its echoes, and some of a second channel, if there is one that tells more of low parts.

use crate::banks::{BANDS, Slot};
use crate::bits::Bits;
use crate::sides::{PARTS, SLOTS, Shaping, Sides, Told, Way};
use crate::split::{AHEAD, LOWS, Lows, SPLIT, kept};
use crate::transform::{Pair, times, turn};
use crate::{OutOfMemory, grow};

/// Lines of sound: the lowest bands are split further.
const LINES: usize = LOWS + BANDS - SPLIT;
/// The place of each line of the split bands in [`Lows::split`]: they come in the order of how high they are, the first two being those that
/// turn the other way round.
const ORDER: [usize; LOWS] = [4, 5, 0, 1, 2, 3, 7, 6, 8, 9];
/// Lines that turn the other way round.
const BACKWARDS: usize = 2;

/// The first line of each part, from the second part on, where there are so many parts (ISO/IEC 23003-1, Table A.31).
const FOUR: [u8; 3] = [8, 13, 30];
/// The same of 5 parts.
const FIVE: [u8; 4] = [6, 10, 16, 30];
/// The same of 7.
const SEVEN: [u8; 6] = [6, 8, 11, 15, 21, 30];
/// The same of 10.
const TEN: [u8; 9] = [4, 6, 8, 10, 12, 14, 16, 21, 30];
/// The same of 14.
const FOURTEEN: [u8; 13] = [4, 6, 7, 8, 10, 11, 13, 15, 18, 21, 25, 30, 42];
/// The same of 20, from the third on: the first four lines are in the first two parts.
const TWENTY: [u8; 18] = [4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 18, 21, 25, 30, 42];
/// The same of 28.
const ALL: [u8; 26] = [
    4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 21, 23, 25, 27, 30, 33, 37, 42, 48,
    55,
];

/// The part that a line belongs to.
fn part(line: usize, parts: usize) -> usize {
    let (starts, first): (&[u8], usize) = match parts {
        4 => (&FOUR, 0),
        5 => (&FIVE, 0),
        7 => (&SEVEN, 0),
        10 => (&TEN, 0),
        14 => (&FOURTEEN, 0),
        20 => (&TWENTY, 1),
        _ => (&ALL, 1),
    };
    if first > 0 && line < 4 {
        return usize::from(!matches!(line, 1 | 2));
    }
    let before = starts.iter().take_while(|own| usize::from(**own) <= line);
    before.fold(first, |all, _| all.saturating_add(1))
}

/// How the echoes of a line are made: by how many values they come later, and by how much of those before (ISO/IEC 23003-1, Tables A.36 to
/// A.39). It is as loud as before, for all lines.
struct Echo {
    late: usize,
    by: &'static [f32],
}

/// The four kinds of echoes, from those of low lines on.
const ECHOES: [Echo; 4] = [
    Echo {
        late: 11,
        by: &[
            -0.314_818, -0.256_828, -0.173_641, -0.115_077, 0.000_599, 0.033_343, 0.122_672,
            -0.356_362, 0.128_058, 0.089_8,
        ],
    },
    Echo {
        late: 10,
        by: &[
            -0.287_137, -0.088_94, 0.123_204, -0.126_111, 0.064_218, 0.045_768, -0.016_264,
            -0.122_1,
        ],
    },
    Echo { late: 5, by: &[0.129_403, -0.032_633, 0.035_7] },
    Echo { late: 2, by: &[0.034_742, -0.013] },
];
/// The most values that echoes come later, and the most numbers of one.
const LATEST: usize = 11;
/// See [`LATEST`].
const DEEPEST: usize = 10;
/// Values that are kept: the one that is added, too.
const RING: usize = LATEST + 1;
/// The first line that has no echoes where something is sudden.
const SUDDEN_FROM: usize = 7;

impl Echo {
    /// Makes the echoes of some lines, of what they were some values before.
    fn make(
        &self,
        late: &[Pair; LINES],
        deep: &mut [[Pair; LINES]; DEEPEST],
        to: &mut [Pair; LINES],
        lines: std::ops::Range<usize>,
    ) {
        let own = late.get(lines.clone()).unwrap_or_default();
        let to = to.get_mut(lines.clone()).unwrap_or_default();
        let last = self.by.last().copied().unwrap_or(0.0);
        if let Some(first) = deep.first().and_then(|deep| deep.get(lines.clone())) {
            for ((to, own), deep) in to.iter_mut().zip(own).zip(first) {
                *to = (deep.0 + own.0 * last, deep.1 + own.1 * last);
            }
        }
        // (The numbers of the sound are those of its echoes from last to first, and 1 for the last.)
        let numbers = self.by.iter().rev().skip(1).chain([&1.0]);
        for (at, (echo, sound)) in (0..DEEPEST).zip(self.by.iter().zip(numbers)) {
            let mut two = deep.iter_mut().skip(at);
            let Some(now) = two.next().and_then(|own| own.get_mut(lines.clone())) else { return };
            let next = two.next().and_then(|own| own.get(lines.clone())).unwrap_or_default();
            // (Beyond the last there is nothing.)
            let is_last = at.saturating_add(1) == self.by.len();
            now.fill((0.0, 0.0));
            if !is_last {
                now.iter_mut().zip(next).for_each(|(now, next)| *now = *next);
            }
            for ((now, own), to) in now.iter_mut().zip(own).zip(&*to) {
                now.0 = kept(now.0 + sound * own.0 - echo * to.0);
                now.1 = kept(now.1 + sound * own.1 - echo * to.1);
            }
        }
    }
}
/// The first line after each kind, by the number a stream has for that (ISO/IEC 23003-1, Table A.35).
const ENDS: [[usize; 4]; 3] = [[8, 21, 30, LINES], [8, 56, LINES, LINES], [0, 21, LINES, LINES]];

/// How much of the power before counts for how loud a sound and its echoes are.
const FOLLOW: f32 = 0.8;
/// Echoes may be so much louder or weaker than the sound, in power, before they are made as loud.
const LOUDER: f32 = 1.5;
/// They are made louder by this at the most.
const LOUDEST: f32 = 2.0;
/// So little that it counts only where there would be nothing: a billionth of the power of the loudest sound.
const LITTLE: f32 = LOUD * 1e-9;
/// The power of the loudest sample.
const LOUD: f32 = 32_768.0 * 32_768.0;

/// How much louder one side is than the other, in dB, by steps from the middle (ISO/IEC 23003-1, Table 57); it is infinite in the end.
const LOUDS: [f64; 16] =
    [0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 13.0, 16.0, 19.0, 22.0, 25.0, 30.0, 35.0, 40.0, 45.0, 150.0];
/// How alike sides are, 1 being the same and -1 the opposite (ISO/IEC 23003-1, Table 58).
const ALIKES: [f64; 8] = [1.0, 0.937, 0.841_18, 0.600_92, 0.367_64, 0.0, -0.589, -0.99];
/// The least that both sides have of the sound where a second channel tells more of it, for the sum not to be made louder than this.
const LEAST: f64 = 1.0 / 2.4;

/// What each side is made of: of the sound for the left one and the right one, as two numbers each; of the echoes for each; and of the
/// second channel for each.
type Mix = [f32; 8];

/// How much sides are turned, in half turns.
type Turns = [f32; 2];

/// A number made so small that single ones do.
fn single(own: f64) -> f32 {
    crate::transform::single(own)
}

/// The steps of a part: how much louder the left side is, how alike they are, and by how many eighths of half a turn they are apart.
#[derive(Clone, Copy, Debug)]
struct Steps {
    loud: i32,
    alike: i32,
    phase: i32,
}

impl Steps {
    /// How much louder the left side is, how alike they are, and how far apart.
    fn values(self) -> (f64, f64, f64) {
        let at = |own: i32| usize::try_from(own.unsigned_abs()).unwrap_or(0);
        let loud = LOUDS.get(at(self.loud)).copied().unwrap_or(0.0) * f64::from(self.loud.signum());
        let alike = ALIKES.get(at(self.alike)).copied().unwrap_or(1.0);
        let ratio = (loud / 20.0 * std::f64::consts::LOG2_10).exp2();
        (ratio, alike, f64::from(self.phase) * std::f64::consts::FRAC_PI_8)
    }

    /// The sides are the opposite of each other.
    fn is_opposite(self) -> bool {
        self.loud == 0 && self.phase == 8
    }

    /// Sides of the sound and its echoes only.
    fn mix(self) -> Mix {
        let (ratio, alike, _) = self.values();
        let right = (1.0 + ratio * ratio).recip().sqrt();
        let left = right * ratio;
        let apart = alike.acos() / 2.0;
        let around = (apart.tan() * (right - left) / (right + left)).atan();
        let (up, across) = (around + apart).sin_cos();
        let (down, along) = (around - apart).sin_cos();
        let both = [left * across, 0.0, right * along, 0.0, left * up, right * down, 0.0, 0.0];
        both.map(single)
    }

    /// How far each side is turned, so that their sum is as loud as it was.
    fn turns(self) -> Turns {
        if self.is_opposite() {
            return [0.0, 1.0];
        }
        let (ratio, alike, phase) = self.values();
        let (across, along) = phase.sin_cos();
        let own = 1.0 + ratio * ratio;
        let sum = 2.0 * ratio * alike;
        let less = ((own + sum * along) / (own + sum)).sqrt().sqrt();
        let left = (less * across).atan2((2.0 - less) * ratio + less * along);
        [left, left - phase].map(|own| single((own / std::f64::consts::PI).rem_euclid(2.0)))
    }

    /// Sides of the sound and a second channel, or of the sound and its echoes where that has nothing more to tell.
    fn mix_more(self, is_told: bool) -> Mix {
        let least = single(LEAST);
        if self.is_opposite() && self.alike == 0 {
            return if is_told {
                [least, 0.0, least, 0.0, 0.0, 0.0, least, -least]
            } else {
                [least, 0.0, -least, 0.0, 0.0, 0.0, 0.0, 0.0]
            };
        }
        let (ratio, alike, phase) = self.values();
        let (across, along) = phase.sin_cos();
        let own = 1.0 + ratio * ratio;
        let all = own + 2.0 * ratio * alike * along;
        let half = ((all / own).sqrt() / 2.0).max(LEAST);
        let less = half * (1.0 - ratio * ratio) / all;
        let turned = half * 2.0 * ratio * alike * across / all;
        let echo = half * 2.0 * ratio * (1.0 - alike * alike).sqrt() / all;
        let (echo, more) = if is_told { (0.0, half) } else { (echo, 0.0) };
        [half - less, turned, half + less, -turned, echo, -echo, more, -more].map(single)
    }
}

/// How each side sounds at a value: as [`Mix`], but turned.
#[derive(Clone, Copy, Debug)]
struct Now {
    sound: [Pair; 2],
    echo: [Pair; 2],
    more: [f32; 2],
}

/// How loud echoes were lately: by parts, of which there are always 28.
#[derive(Clone, Copy, Debug)]
struct Loud {
    sound: [f32; PARTS],
    echo: [f32; PARTS],
}

/// The first line whose loudness counts for echoes that follow the sound's, and how much each does from there on (ISO/IEC 23003-1, Tables
/// A.40 and A.41, one times the other, in power).
const SAME_FROM: usize = 13;
/// See [`SAME_FROM`]: numbers of the first table.
const SAME_BY: [f32; 19] = [
    0.979_1, 0.999_3, 1.0, 1.0, 1.0, 1.0, 0.999_9, 0.998_4, 0.990_8, 0.963_9, 0.895_2, 0.771_1,
    0.612_7, 0.460_9, 0.339_1, 0.249_3, 0.184_8, 0.138_7, 0.105_3,
];
/// See [`SAME_FROM`]: numbers of the second.
const SAME_LOUD: [f32; 19] = [
    1e-8, 8.1e-7, 3.61e-6, 8.41e-6, 1.6e-5, 2.704e-5, 3.969e-5, 5.625e-5, 7.396e-5, 9.801e-5,
    1.232_1e-4, 1.562_5e-4, 1.988_1e-4, 2.496_4e-4, 3.204_1e-4, 4.120_9e-4, 5.382_4e-4, 7.075_6e-4,
    9.424_9e-4,
];
/// How much less the first lines of echoes that follow are shaped, from line 12 on: all others are as they should.
const SAME_FIRST: [f32; 3] = [0.739_2, 0.979_1, 0.999_3];
/// The line of the first of them.
const SAME_BORDER: usize = 12;
/// How much of the average before counts, and after how many values it is what sounds are compared with.
const SAME_FOLLOW: f32 = 0.95;
/// See [`SAME_FOLLOW`].
const SAME_AFTER: u8 = 32;
/// Echoes are made louder or weaker by this at the most.
const SAME_MOST: f32 = 2.82;
/// How much of an echo is never shaped, and how much a shape has of the one before.
const SAME_NEVER: f32 = 0.1;
/// See [`SAME_NEVER`]: of the new one.
const SAME_NEW: f32 = 0.45;
/// Keeps a division from being one by nothing.
const TINY: f32 = 1e-9;

/// How loud the sound and both sides' echoes were, for these to follow that (6.7.2 there, "STP").
#[derive(Clone, Copy, Debug)]
struct Same {
    /// Of the sound and both echoes: what they are compared with, and the average.
    before: [f32; 3],
    now: [f32; 3],
    shapes: [f32; 2],
    count: u8,
}

impl Same {
    /// Before all sound: as if it had been loud, for nothing to be made louder at once.
    const NEW: Self = Self { before: [LOUD; 3], now: [0.0; 3], shapes: [1.0; 2], count: 0 };

    /// The shapes of both sides' echoes at the next value.
    fn next(&mut self, sounds: &[[Pair; LINES]; 2], echoes: &[[Pair; LINES]; 2]) -> [f32; 2] {
        if self.count == SAME_AFTER {
            (self.count, self.before) = (0, self.now);
        }
        self.count = self.count.saturating_add(1);
        let [left, right] = sounds;
        let mut all = [0.0f32; 3];
        let two = left.iter().zip(right).zip(echoes[0].iter().zip(&echoes[1]));
        let by = SAME_BY.iter().zip(&SAME_LOUD);
        for (((left, right), (one, other)), by) in two.skip(SAME_FROM).zip(by) {
            let by = (by.0 * by.1) * (by.0 * by.1);
            all[0] += power((left.0 + right.0, left.1 + right.1)) * by;
            all[1] += power(*one) * by;
            all[2] += power(*other) * by;
        }
        for ((own, now), before) in all.iter_mut().zip(&mut self.now).zip(&self.before) {
            *now = kept(SAME_FOLLOW * *now + (1.0 - SAME_FOLLOW) * *own);
            *own /= before + LITTLE;
        }
        for (shape, own) in self.shapes.iter_mut().zip([all[1], all[2]]) {
            let new = SAME_NEVER + (1.0 - SAME_NEVER) * (all[0] / (own + TINY)).sqrt();
            let new = new.clamp(1.0 / SAME_MOST, SAME_MOST);
            *shape = SAME_NEW * new + (1.0 - SAME_NEW) * *shape;
        }
        self.shapes
    }
}

/// The lines whose loudness counts where it is told for each value how loud a side is, and the parts they are in (of 20).
const TOLD: std::ops::Range<usize> = 12..42;
/// See [`TOLD`]: the first line of each part, less the first.
const TOLD_STARTS: [u8; 9] = [0, 1, 2, 3, 4, 6, 9, 13, 18];
/// The first line that is made as loud as is told.
const TOLD_FROM: usize = 6;
/// How much of the average of parts before counts, and of that of all together.
const TOLD_SLOW: f32 = 0.996_378_64;
/// See [`TOLD_SLOW`].
const TOLD_FAST: f32 = 0.964_369_1;
/// A side is made louder or weaker by this at the most.
const TOLD_MOST: f32 = 4.0;

/// How loud a sound was, for how loud it is now to be seen (6.7.3 there, "GES").
#[derive(Clone, Copy, Debug)]
struct Course {
    parts: [f32; TOLD_STARTS.len()],
    all: f32,
    average: f32,
}

impl Course {
    const NEW: Self = Self { parts: [0.0; TOLD_STARTS.len()], all: 0.0, average: LOUD };

    /// How much louder than on average it is at the next value: all parts count the same.
    fn next(&mut self, line: impl Fn(usize) -> Pair) -> f32 {
        let mut now = [0.0f32; TOLD_STARTS.len()];
        let ends = TOLD_STARTS.iter().skip(1).map(|own| usize::from(*own)).chain([TOLD.len()]);
        for ((to, start), end) in now.iter_mut().zip(TOLD_STARTS).zip(ends) {
            for at in usize::from(start)..end {
                *to += power(line(at.saturating_add(TOLD.start)));
            }
        }
        let count = 9.0;
        let sum = now.iter().fold(0.0, |all, own| all + own) / count;
        self.all = kept((1.0 - TOLD_SLOW) * sum + TOLD_SLOW * self.all);
        let mut own = 0.0;
        for (before, now) in self.parts.iter_mut().zip(now) {
            *before = kept((1.0 - TOLD_SLOW) * now + TOLD_SLOW * *before);
            own += now * (self.all / (*before + LITTLE));
        }
        self.average = kept((1.0 - TOLD_FAST) * own + TOLD_FAST * self.average);
        (own / (self.average + LITTLE)).sqrt()
    }
}

fn power(own: Pair) -> f32 {
    own.0 * own.0 + own.1 * own.1
}

/// What is kept from one frame to the next.
#[derive(Clone, Copy, Debug)]
struct Past {
    /// The lines of the last values, and where the next one goes; and what echoes are made of.
    late: [[Pair; LINES]; RING],
    at: usize,
    deep: [[Pair; LINES]; DEEPEST],
    loud: Loud,
    /// What each part ended with, and how far it was turned, slowly or not.
    mixes: [Mix; PARTS],
    turns: [Turns; PARTS],
    calm: [Turns; PARTS],
    same: Same,
    /// Of the sound and both sides.
    courses: [Course; 3],
}

impl Past {
    /// Before all sound: silence, and both sides the same.
    const NEW: Self = Self {
        late: [[(0.0, 0.0); LINES]; RING],
        at: 0,
        deep: [[(0.0, 0.0); LINES]; DEEPEST],
        loud: Loud { sound: [0.0; PARTS], echo: [0.0; PARTS] },
        mixes: [[0.0; 8]; PARTS],
        turns: [[0.0; 2]; PARTS],
        calm: [[0.0; 2]; PARTS],
        same: Same::NEW,
        courses: [Course::NEW; 3],
    };
}

/// The nearest of two turns, in half turns: from -1 to 1.
fn nearest(own: f32) -> f32 {
    if own.abs() <= 1.0 { own } else { own - (own / 2.0).round() * 2.0 }
}

/// By how many half turns sides may turn against each other at once where they turn slowly: 25 degrees, and 50 where they are told coarsely.
const JUMPS: [f32; 2] = [25.0 / 180.0, 50.0 / 180.0];
/// As the power of two, how many values it takes for them to turn.
const CALM: u8 = 7;

/// What makes two sides.
#[derive(Clone, Debug)]
pub(crate) struct Maker {
    pub(crate) sides: Sides,
    told: Told,
    /// The part of each line, by the number of parts there are, and as if there were 28.
    parts: [u8; LINES],
    finest: [u8; LINES],
    lows: [Lows; 2],
    past: Past,
    /// The last values of both channels, and the frame's, where high sounds are made only afterwards.
    pub(crate) rows: [Vec<Slot>; 2],
    /// The frame's values of both sides.
    pub(crate) both: [Vec<Slot>; 2],
}

impl Maker {
    pub(crate) fn new(sides: &Sides, slots: usize) -> Result<Self, OutOfMemory> {
        let of =
            |parts: usize| std::array::from_fn(|line| u8::try_from(part(line, parts)).unwrap_or(0));
        let mut own = Self {
            sides: *sides,
            told: Told::NEW,
            parts: of(sides.parts),
            finest: of(PARTS),
            lows: [Lows::new(), Lows::new()],
            past: Past::NEW,
            rows: [Vec::new(), Vec::new()],
            both: [Vec::new(), Vec::new()],
        };
        for to in &mut own.both {
            grow(to, SLOTS, [(0.0, 0.0); BANDS])?;
        }
        if own.is_before() {
            for to in &mut own.rows {
                grow(to, slots.saturating_add(AHEAD), [(0.0, 0.0); BANDS])?;
            }
        }
        Ok(own)
    }

    /// High sounds are made of the sides, not before.
    pub(crate) fn is_before(&self) -> bool {
        matches!(self.sides.way, Way::Before(_))
    }

    /// Two channels are read, not one.
    pub(crate) fn has_two(&self) -> bool {
        self.sides.way != Way::One
    }

    /// Reads what a frame of so many values tells.
    pub(crate) fn read(&mut self, bits: &mut Bits<'_>, slots: usize, is_alone: bool) -> Option<()> {
        self.told.read(bits, &self.sides, slots, is_alone)
    }

    /// Forgets all sound.
    pub(crate) fn reset(&mut self) {
        self.told = Told::NEW;
        self.lows.iter_mut().for_each(Lows::reset);
        self.past = Past::NEW;
        self.rows.iter_mut().for_each(|own| own.fill([(0.0, 0.0); BANDS]));
    }

    /// How each part is made at the end of a time, and how sides are turned there.
    fn goal(&mut self, set: usize, length: f32) -> ([Mix; PARTS], [Turns; PARTS]) {
        let more = self.sides.more();
        let is_turned = self.sides.has_phases && more.is_none();
        let told = &self.told;
        let (slow, bands) = told.slow.get(set).copied().unwrap_or((8, 0));
        let by = length * 0.5f32.powi(slow.into());
        let mut mixes = self.past.mixes;
        let mut turns = [[0.0; 2]; PARTS];
        for (part, (mix, turn)) in (0..self.sides.parts).zip(mixes.iter_mut().zip(&mut turns)) {
            let of = |all: &[[i32; PARTS]]| {
                all.get(set).and_then(|own| own.get(part)).copied().unwrap_or(0)
            };
            let steps =
                Steps { loud: of(&told.louds), alike: of(&told.alikes), phase: of(&told.phases) };
            let new = match more {
                Some(more) => steps.mix_more(part < more),
                None => steps.mix(),
            };
            let is_slow = bands.wrapping_shr(u32::try_from(part).unwrap_or(0)) & 1 != 0;
            if is_slow && more.is_none_or(|own| part >= own) {
                for (to, new) in mix.iter_mut().zip(new) {
                    *to = by * new + (1.0 - by) * *to;
                }
            } else {
                *mix = new;
            }
            if is_turned && told.has_phases && part < self.sides.phases {
                *turn = steps.turns();
            }
        }
        if is_turned {
            let is_coarse = told.coarse.get(set).copied().unwrap_or(false);
            let most = if is_coarse { JUMPS[1] } else { JUMPS[0] };
            let by = length * 0.5f32.powi(CALM.into());
            for (turn, calm) in turns.iter_mut().zip(&mut self.past.calm) {
                if told.is_calm {
                    let far = [turn[0] - calm[0], turn[1] - calm[1]].map(nearest);
                    let there = [calm[0] + far[0], calm[1] + far[1]];
                    // (Too far from where they should be against each other, they are there at once.)
                    *calm = if nearest((far[0] - far[1]) * (1.0 - by)).abs() > most {
                        there
                    } else {
                        [calm[0] + by * far[0], calm[1] + by * far[1]]
                    };
                    // (A whole turn is not the same as none: from there, half a turn goes the other way.)
                    *calm = calm.map(|own| match own {
                        own if own > 2.0 => own - 2.0,
                        own if own < 0.0 => own + 2.0,
                        own => own,
                    });
                    *turn = *calm;
                } else {
                    *calm = *turn;
                }
            }
        }
        (mixes, turns)
    }

    /// Makes both sides of so many values of the sound, and of a second channel, some of whose values follow: up to a band.
    pub(crate) fn make(&mut self, sound: &[Slot], more: Option<&[Slot]>, slots: usize, end: usize) {
        let mut ends = (0..self.told.count).zip(self.told.ends);
        let lines = end.clamp(SPLIT, BANDS).saturating_sub(SPLIT).saturating_add(LOWS);
        let (mut next, mut turned) = ((0usize, 0usize), false);
        let mut step = [[0.0f32; 8]; PARTS];
        let mut goal = (self.past.mixes, self.past.turns);
        let mut now = [([(1.0, 0.0); 2], [(1.0, 0.0); 2]); PARTS];
        for at in 0..slots.min(SLOTS) {
            if at == next.1 {
                (self.past.mixes, self.past.turns) = goal;
                step = [[0.0; 8]; PARTS];
                for (_, turn) in &mut now {
                    *turn = [(1.0, 0.0); 2];
                }
                if let Some((set, last)) = ends.next() {
                    next = (at, last);
                    let length = f32::from(u8::try_from(last.saturating_sub(at)).unwrap_or(1));
                    goal = self.goal(set, length);
                    let two = goal.0.iter().zip(&self.past.mixes);
                    for (step, (goal, from)) in step.iter_mut().zip(two) {
                        for ((step, goal), from) in step.iter_mut().zip(goal).zip(from) {
                            *step = (goal - from) / length;
                        }
                    }
                    turned = goal.1.iter().chain(&self.past.turns).flatten().any(|own| *own != 0.0);
                    let two = goal.1.iter().zip(&self.past.turns);
                    for ((now, step), (goal, from)) in now.iter_mut().zip(two).filter(|_| turned) {
                        let all = now.iter_mut().zip(step).zip(goal.iter().zip(from));
                        for ((now, step), (goal, from)) in all {
                            *now = turn(f64::from(*from) / 2.0);
                            *step = turn(f64::from(nearest(goal - from) / length) / 2.0);
                        }
                    }
                }
            }
            for (own, step) in self.past.mixes.iter_mut().zip(&step) {
                own.iter_mut().zip(step).for_each(|(own, step)| *own += step);
            }
            let mut all =
                [Now { sound: [(0.0, 0.0); 2], echo: [(0.0, 0.0); 2], more: [0.0; 2] }; PARTS];
            for ((to, mix), (now, step)) in all.iter_mut().zip(&self.past.mixes).zip(&mut now) {
                let [left, left_up, right, right_up, one, other, first, second] = *mix;
                to.sound = [(left, left_up), (right, right_up)];
                to.echo = [(one, 0.0), (other, 0.0)];
                to.more = [first, second];
                if turned {
                    for (now, step) in now.iter_mut().zip(&*step) {
                        *now = times(*now, *step);
                    }
                    for (own, now) in to.sound.iter_mut().zip(&*now) {
                        *own = (own.0 * now.0, own.0 * now.1);
                    }
                    for (own, now) in to.echo.iter_mut().zip(&*now) {
                        *own = (own.0 * now.0, own.0 * now.1);
                    }
                }
            }
            // (Steps of 1.5 dB; but the last one is a step further on.)
            let gain = self.sides.gain;
            let gain = if gain == 7 { 4.0 } else { (f32::from(gain) / 4.0).exp2() };
            let own = gather(&mut self.lows[0], sound, at, gain);
            let more = more.map(|rows| gather(&mut self.lows[1], rows, at, gain));
            self.put(at, &own, more.as_ref(), (&all, lines));
        }
        (self.past.mixes, self.past.turns) = goal;
        self.told.count = 0;
    }

    /// The echoes of a value's lines.
    fn echo(&mut self, own: &[Pair; LINES]) -> [Pair; LINES] {
        let past = &mut self.past;
        let mut all = [(0.0, 0.0); LINES];
        if let Some(to) = past.late.get_mut(past.at) {
            *to = *own;
        }
        let kinds = ENDS.get(usize::from(self.sides.echo)).unwrap_or(&ENDS[0]);
        let mut from = 0;
        for (echo, end) in ECHOES.iter().zip(kinds) {
            let place = past.at.saturating_add(RING).saturating_sub(echo.late);
            if let Some(late) = past.late.get(place % RING) {
                echo.make(late, &mut past.deep, &mut all, from..*end);
            }
            from = *end;
        }
        past.at = past.at.saturating_add(1) % RING;
        self.level(own, &mut all);
        all
    }

    /// Makes echoes about as loud as the sound (6.6.5 there).
    fn level(&mut self, own: &[Pair; LINES], echo: &mut [Pair; LINES]) {
        let mut now = Loud { sound: [0.0; PARTS], echo: [0.0; PARTS] };
        for ((own, echo), part) in own.iter().zip(&*echo).zip(&self.finest) {
            let part = usize::from(*part);
            if let (Some(sound), Some(to)) = (now.sound.get_mut(part), now.echo.get_mut(part)) {
                *sound += power(*own);
                *to += power(*echo);
            }
        }
        let loud = &mut self.past.loud;
        let mut gains = [1.0f32; PARTS];
        let two = loud.sound.iter_mut().zip(&mut loud.echo);
        let now = now.sound.iter().zip(&now.echo);
        for (gain, ((sound, echo), now)) in gains.iter_mut().zip(two.zip(now)) {
            *sound = kept(*sound * FOLLOW + now.0 * (1.0 - FOLLOW));
            *echo = kept(*echo * FOLLOW + now.1 * (1.0 - FOLLOW));
            if *echo > *sound * LOUDER {
                *gain = (*sound * LOUDER / (*echo + LITTLE)).sqrt();
            }
            if *sound > *echo * LOUDER {
                *gain = (*sound / (LOUDER * *echo + LITTLE)).sqrt().min(LOUDEST);
            }
        }
        for (own, part) in echo.iter_mut().zip(&self.finest) {
            let gain = gains.get(usize::from(*part)).copied().unwrap_or(1.0);
            *own = (own.0 * gain, own.1 * gain);
        }
    }

    /// Puts both sides of a value together, of so many lines.
    fn put(
        &mut self,
        at: usize,
        own: &[Pair; LINES],
        more: Option<&[Pair; LINES]>,
        (mixes, lines): (&[Now; PARTS], usize),
    ) {
        let sudden = self.told.sudden.get(at).copied().flatten();
        let mut echo = if let Some(eighths) = sudden {
            // (What is sudden has no echoes, but is turned itself.)
            let mut rest = *own;
            rest.iter_mut().skip(SUDDEN_FROM).for_each(|own| *own = (0.0, 0.0));
            let mut echo = self.echo(&rest);
            let by = turn(f64::from(eighths) / 8.0);
            for (to, own) in echo.iter_mut().zip(own).skip(SUDDEN_FROM) {
                let own = times(*own, by);
                *to = (to.0 + own.0, to.1 + own.1);
            }
            echo
        } else {
            self.echo(own)
        };
        echo.iter_mut().skip(lines).for_each(|own| *own = (0.0, 0.0));
        let mut sounds = [[(0.0f32, 0.0f32); LINES]; 2];
        let mut echoes = sounds;
        for (side, (sounds, echoes)) in (0..2).zip(sounds.iter_mut().zip(&mut echoes)) {
            let to = sounds.iter_mut().zip(echoes).zip(&self.parts);
            for (line, (((sound, wet), part), (own, echo))) in
                (0..lines).zip(to.zip(own.iter().zip(&echo)))
            {
                let Some(now) = mixes.get(usize::from(*part)) else { continue };
                let (by, late) = if side == 0 {
                    (now.sound[0], now.echo[0])
                } else {
                    (now.sound[1], now.echo[1])
                };
                let around = if line < BACKWARDS { -1.0 } else { 1.0 };
                *sound = times(*own, (by.0, by.1 * around));
                *wet = times(*echo, (late.0, late.1 * around));
            }
            if let Some(more) = more {
                for ((sound, own), part) in sounds.iter_mut().zip(more).zip(&self.parts).take(lines)
                {
                    let by = mixes
                        .get(usize::from(*part))
                        .map_or(0.0, |own| if side == 0 { own.more[0] } else { own.more[1] });
                    *sound = (sound.0 + own.0 * by, sound.1 + own.1 * by);
                }
            }
        }
        let mut shapes = None;
        match self.sides.shaping {
            Shaping::Never | Shaping::Sudden => {}
            Shaping::Same => shapes = Some(self.past.same.next(&sounds, &echoes)),
            Shaping::Told(steps) => self.shape(at, own, &mut sounds, &echoes, steps),
        }
        let sides = (0..2usize).zip(&mut self.both).zip(sounds.iter().zip(&echoes));
        for ((side, to), (sounds, echoes)) in sides {
            let is_shaped = self.told.shaped.get(side).copied().unwrap_or(false);
            let shape = shapes.as_ref().and_then(|own| own.get(side)).copied();
            let shape = shape.filter(|_| is_shaped);
            let Some(to) = to.get_mut(at) else { continue };
            let mut low = [(0.0f32, 0.0f32); SPLIT];
            for (line, (own, echo)) in (0..LOWS).zip(sounds.iter().zip(echoes)) {
                // (Of ten lines the first six are the first band, and two each the others.)
                let band = if line < 6 { 0 } else { line.wrapping_shr(1).wrapping_sub(2) };
                if let Some(to) = low.get_mut(band) {
                    *to = (to.0 + own.0 + echo.0, to.1 + own.1 + echo.1);
                }
            }
            let Some((first, rest)) = to.split_first_chunk_mut::<SPLIT>() else { continue };
            *first = low;
            for ((to, own), echo) in
                rest.iter_mut().zip(sounds.iter().skip(LOWS)).zip(echoes.iter().skip(LOWS))
            {
                *to = (own.0 + echo.0, own.1 + echo.1);
            }
            if let Some(shape) = shape {
                // (What the echoes have too much or too little.)
                let less = SAME_FIRST.iter().copied().chain(std::iter::repeat(1.0));
                let from = SAME_BORDER - LOWS;
                for ((to, echo), less) in
                    rest.iter_mut().skip(from).zip(echoes.iter().skip(SAME_BORDER)).zip(less)
                {
                    let by = shape * less - 1.0;
                    *to = (to.0 + echo.0 * by, to.1 + echo.1 * by);
                }
            }
        }
    }

    /// Makes sides as loud as is told against how loud the sound is at a value.
    fn shape(
        &mut self,
        at: usize,
        own: &[Pair; LINES],
        sounds: &mut [[Pair; LINES]; 2],
        echoes: &[[Pair; LINES]; 2],
        steps: u8,
    ) {
        let line = |all: &[Pair; LINES], line: usize| all.get(line).copied().unwrap_or_default();
        let [first, courses @ ..] = &mut self.past.courses;
        let loud = first.next(|at| line(own, at));
        let sides = sounds.iter_mut().zip(echoes).zip(courses);
        let told = self.told.shapes.iter().zip(self.told.shaped);
        for (((sounds, echoes), course), (shape, is_shaped)) in sides.zip(told) {
            let side = course.next(|at| {
                let (own, echo) = (line(sounds, at), line(echoes, at));
                (own.0 + echo.0, own.1 + echo.1)
            });
            if !is_shaped {
                continue;
            }
            let shape = f32::from(shape.get(at).copied().unwrap_or(0)) / f32::from(steps);
            let gain = (shape - 1.0).exp2() * loud / (side + TINY);
            let sum = |all: &[Pair; LINES]| {
                all.iter().skip(TOLD_FROM).fold(0.0, |all, own| all + power(*own))
            };
            let ratio = (sum(echoes) / (sum(sounds) + LITTLE)).sqrt();
            let by = (gain + ratio * (gain - 1.0)).clamp(1.0 / TOLD_MOST, TOLD_MOST);
            for own in sounds.iter_mut().skip(TOLD_FROM) {
                *own = (own.0 * by, own.1 * by);
            }
        }
    }
}

/// The lines of a value, made so much louder.
fn gather(lows: &mut Lows, rows: &[Slot], at: usize, gain: f32) -> [Pair; LINES] {
    let mut all = [(0.0, 0.0); LINES];
    let Some(now) = rows.get(at) else { return all };
    let ahead = rows.get(at.saturating_add(AHEAD)).unwrap_or(now);
    let own = lows.split(ahead);
    let own = ORDER.iter().map(|place| own.get(*place).copied().unwrap_or_default());
    for (to, own) in all.iter_mut().zip(own.chain(now.iter().skip(SPLIT).copied())) {
        *to = (own.0 * gain, own.1 * gain);
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Silence is nothing in the end: what is left of a sound does not become ever less without coming to its end.
    #[test]
    fn echoes_come_to_an_end() {
        let mut sides = Sides::read(&mut Bits::new(&[0b0011_0000, 0, 0]), 1).unwrap();
        for (shaping, echo) in [(Shaping::Same, 0), (Shaping::Told(2), 1), (Shaping::Never, 2)] {
            let slots = 32;
            (sides.shaping, sides.echo) = (shaping, echo);
            let mut own = Maker::new(&sides, slots).unwrap();
            (own.told.count, own.told.ends[0], own.told.shaped) = (1, slots, [true; 2]);
            let of = |loud: f32| vec![[(loud, -loud); BANDS]; slots + AHEAD];
            own.make(&of(10_000.0), None, slots, BANDS);
            let was = own.past.deep.iter().flatten().filter(|own| own.0.abs() > 1.0).count();
            assert!(was > 100, "{was}");
            let quiet = of(0.0);
            // (So many frames that the slowest average has become less than a billionth of a billionth.)
            for _ in 0..600 {
                own.make(&quiet, None, slots, BANDS);
            }
            let past = &own.past;
            let lines = past.deep.iter().chain(&past.late).flatten().flat_map(|own| [own.0, own.1]);
            let averages = past.loud.sound.iter().chain(&past.loud.echo).chain(&past.same.now);
            let courses = past
                .courses
                .iter()
                .flat_map(|own| own.parts.iter().chain([&own.all, &own.average]));
            for own in lines.chain(averages.chain(courses).copied()) {
                // (Averages that were not used are as they were in the beginning.)
                assert!(own.to_bits() << 1 == 0 || own.to_bits() == LOUD.to_bits(), "{own:e}");
            }
        }
    }
}
