//! Two sides made of one (ISO/IEC 14496-3, 8.6.4): by how much louder one is than the other, and how alike both are. What makes them
//! differ is a copy of the sound that lots of short echoes have spread.
//!
//! This is what every decoder has to have. A stream can also tell finer parts, which are taken together here, and how far apart the
//! sides' waves are, which is passed over.

use crate::OutOfMemory;
use crate::banks::{BANDS, Slot};
use crate::bits::Bits;
use crate::books::Book;
use crate::codes;
use crate::grow;
use crate::transform::{Pair, real, single, times, turn};

/// Parts of the sound that are told apart.
const PARTS: usize = 20;
/// Those that a stream can tell at the most.
const FINEST: usize = 34;
/// Spans of a frame that can be told, and the one after them.
const SPANS: usize = 5;
/// The lowest bands are split further, into so many.
pub(crate) const SPLIT: usize = 3;
/// See [`SPLIT`].
pub(crate) const LOWS: usize = 10;
/// Lines of sound: those, and all other bands.
const LINES: usize = LOWS + BANDS - SPLIT;
/// Those that have echoes; others are only later.
const ECHOES: usize = LOWS + 20;
/// Those of the others that are much later, by 14 values; the highest are later by one.
const LATER: usize = 12;
const LONG: usize = 14;
/// Values that a low band is split by, half of which come after.
const TAPS: usize = 13;
/// How many values later than what is heard now the splitting needs to know.
pub(crate) const AHEAD: usize = TAPS / 2;
/// Values of a frame.
const SLOTS: usize = 32;

/// By how much the values around count, of the one before 6 to the middle one: where a band is split into eight (Table 8.37).
const EIGHT: [f32; AHEAD + 1] =
    [0.007_460_829_5, 0.022_704_21, 0.045_468_66, 0.072_661_14, 0.098_851_086, 0.117_937_1, 0.125];
/// Where it is split into two: of every other value (Table 8.38).
const TWO: [f32; 3] = [0.018_994_875, -0.072_931_39, 0.305_966_3];

/// The middle of each split band, in bands.
const MIDDLES: [f64; LOWS] = [0.125, 0.375, 0.625, 0.875, -0.375, -0.125, 1.75, 1.25, 2.25, 2.75];
/// The part that each belongs to.
const LOW_PARTS: [usize; LOWS] = [0, 1, 2, 3, 1, 0, 5, 4, 6, 7];
/// The first band of each part from the 9th on.
const STARTS: [usize; 12] = [3, 4, 5, 6, 7, 8, 9, 11, 14, 18, 23, 35];

/// By how many values each echo comes later, how much is left of it, and by which part of half a turn it is turned for each band
/// (Table 8.39).
const LINKS: [(usize, f32, f64); 3] =
    [(3, 0.651_439_1, 0.43), (4, 0.564_718_1, 0.75), (5, 0.489_541_65, 0.347)];
/// The part of half a turn for the sound before all echoes.
const FIRST: f64 = 0.39;
/// From this band on, echoes are weaker by this for each.
const WEAKER: (usize, f32) = (3, 0.05);

/// How much of a loud sound's strength is still there for the next value, when seeing whether it ends (8.6.4.5.2).
const FADE: f32 = 0.765_928_3;
/// How fast averages follow, and by how much a sound may be weaker than its loudest before echoes become so too.
const FOLLOW: f32 = 0.25;
const ENDS: f32 = 1.5;

/// Less than this is nothing: 300 dB below a sample of 1.
const NOTHING: f32 = 1e-15;

/// A value as it is kept to become ever less. Without an end it would come to numbers so little that processors need many
/// times as long for them, and stay there, as they are rounded up: silence would take longer than sound.
pub(crate) fn kept(own: f32) -> f32 {
    if own.abs() < NOTHING { 0.0 } else { own }
}

/// How much louder one side is, in dB (Table 8.25); and by finer steps (Table 8.26).
const LOUDER: [f64; 8] = [0.0, 2.0, 4.0, 7.0, 10.0, 14.0, 18.0, 25.0];
const FINE_LOUDER: [f64; 16] =
    [0.0, 2.0, 4.0, 6.0, 8.0, 10.0, 13.0, 16.0, 19.0, 22.0, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0];
/// How alike sides are, 1 being the same and -1 the opposite (Table 8.28).
const ALIKE: [f64; 8] = [1.0, 0.937, 0.841_18, 0.600_92, 0.367_64, 0.0, -0.589, -1.0];

/// What is told of one thing: whether at all, how finely, and by which steps.
#[derive(Clone, Copy, Debug, Default)]
struct Setup {
    is_told: bool,
    parts: usize,
    is_fine: bool,
}

impl Setup {
    fn read(bits: &mut Bits<'_>) -> Self {
        if !bits.flag() {
            return Self::default();
        }
        let number = bits.count(3);
        // (6 and 7 are not to be: nothing is said of what follows then.)
        let parts = [10, PARTS, FINEST].get(number % 3).copied().filter(|_| number < 6);
        Self { is_told: true, parts: parts.unwrap_or(0), is_fine: number >= 3 }
    }
}

/// What is told of all parts in each span.
type Steps = [[i32; FINEST]; SPANS];

/// How the sides are made of the sound and of its echoes: how much each side has of each.
#[derive(Clone, Copy, Debug)]
struct Mix {
    left: Pair,
    right: Pair,
}

/// Codes of steps in time, and of those from part to part.
#[derive(Clone, Debug)]
struct Pairs {
    time: Book,
    part: Book,
}

impl Pairs {
    fn step(&self, bits: &mut Bits<'_>, in_time: bool, middle: i32) -> i32 {
        if in_time { &self.time } else { &self.part }.step(bits, middle)
    }
}

#[derive(Clone, Debug)]
struct Books {
    side: Pairs,
    like: Pairs,
}

/// The lowest bands, which are split further.
#[derive(Clone, Debug)]
pub(crate) struct Lows {
    /// Their last values.
    last: [[Pair; SPLIT]; TAPS],
    /// Turns for the splitting of the lowest band: for each of eight, those of each value around.
    turns: [[Pair; TAPS]; 8],
}

impl Lows {
    pub(crate) fn new() -> Self {
        Self {
            last: [[(0.0, 0.0); SPLIT]; TAPS],
            turns: std::array::from_fn(|of| {
                std::array::from_fn(|at| turn(-(real(of) + 0.5) / 8.0 * (real(at) - real(AHEAD))))
            }),
        }
    }

    /// Forgets all values.
    pub(crate) fn reset(&mut self) {
        self.last = [[(0.0, 0.0); SPLIT]; TAPS];
    }

    /// Splits the lowest bands, of which the values that come 6 later are given.
    pub(crate) fn split(&mut self, ahead: &Slot) -> [Pair; LOWS] {
        let mut lines = [(0.0, 0.0); LOWS];
        self.last.rotate_left(1);
        let [one, two, three, ..] = *ahead;
        self.last[TAPS - 1] = [one, two, three];
        let by = EIGHT.iter().chain(EIGHT.iter().rev().skip(1));
        let mut parts = [(0.0f32, 0.0f32); 8];
        for (to, turns) in parts.iter_mut().zip(&self.turns) {
            for ((own, by), turn) in self.last.iter().zip(by.clone()).zip(turns) {
                let more = times(own[0], *turn);
                *to = (to.0 + more.0 * by, to.1 + more.1 * by);
            }
        }
        let plus = |one: Pair, other: Pair| (one.0 + other.0, one.1 + other.1);
        lines[0] = parts[0];
        lines[1] = parts[1];
        lines[2] = plus(parts[2], parts[5]);
        lines[3] = plus(parts[3], parts[4]);
        lines[4] = parts[6];
        lines[5] = parts[7];
        for (band, to) in
            (1..SPLIT).zip(lines.get_mut(6..).unwrap_or_default().as_chunks_mut::<2>().0)
        {
            let at = |tap: usize| {
                self.last.get(tap).and_then(|own| own.get(band)).copied().unwrap_or_default()
            };
            let middle = at(AHEAD);
            let mut around = (0.0, 0.0);
            for (tap, by) in (1..TAPS).step_by(2).zip(TWO.iter().chain(TWO.iter().rev())) {
                let own = at(tap);
                around = (around.0 + own.0 * by, around.1 + own.1 * by);
            }
            to[0] = (middle.0 * 0.5 + around.0, middle.1 * 0.5 + around.1);
            to[1] = (middle.0 * 0.5 - around.0, middle.1 * 0.5 - around.1);
        }
        lines
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Split {
    books: Books,
    side: Setup,
    like: Setup,
    has_more: bool,
    /// What the last frame ended with, as finely as it was told.
    last_side: [i32; FINEST],
    last_like: [i32; FINEST],
    /// What this one has: when spans end, and the steps of each.
    ends: [usize; SPANS],
    count: usize,
    sides: Steps,
    likes: Steps,
    are_fine: bool,
    mixes: [Mix; PARTS],
    lows: Lows,
    /// Of each line with echoes how much it is turned before, and in each echo.
    phases: [[Pair; ECHOES]; 4],
    before: [[Pair; ECHOES]; 2],
    echoes: [[[Pair; ECHOES]; 5]; 3],
    later: [[Pair; LATER]; LONG],
    last: [Pair; BANDS],
    now: usize,
    /// Of each part how strong it was at its loudest, by how much it is weaker, and how strong it is.
    loudest: [f32; PARTS],
    weaker: [f32; PARTS],
    strong: [f32; PARTS],
    /// Both sides of the frame's sound.
    pub(crate) both: [Vec<Slot>; 2],
}

/// The part that a line belongs to.
fn part(line: usize) -> usize {
    LOW_PARTS.get(line).copied().unwrap_or_else(|| {
        let band = line.saturating_sub(LOWS).saturating_add(SPLIT);
        let own = STARTS.iter().take_while(|own| **own <= band).map(|_| 1usize).sum::<usize>();
        own.saturating_add(7)
    })
}

/// Reads steps of one thing, and returns what they lead to: none below `low` or above `high`.
fn read_steps(
    bits: &mut Bits<'_>,
    parts: usize,
    mut next: impl FnMut(&mut Bits<'_>, bool) -> i32,
    (low, high): (i32, i32),
    (last, to): (&mut [i32; FINEST], &mut Steps),
    count: usize,
) {
    for to in to.iter_mut().take(count) {
        let in_time = bits.flag();
        let mut before = 0i32;
        for (own, to) in last.iter_mut().zip(to.iter_mut()).take(parts) {
            if in_time {
                before = *own;
            }
            before = before.saturating_add(next(bits, in_time)).clamp(low, high);
            (*own, *to) = (before, before);
        }
    }
}

/// Tells parts as finely as they are used.
fn spread(own: &mut [i32; FINEST], parts: usize) {
    let from = *own;
    let at = |at: usize| from.get(at).copied().unwrap_or(0);
    if parts == FINEST {
        let both = |one: usize, two: usize| at(one).saturating_add(at(two));
        // (Two thirds of one and a third of the other.)
        let mostly = |one: usize, two: usize| both(one, one).saturating_add(at(two)) / 3;
        let whole = [mostly(0, 1), mostly(2, 1), mostly(3, 4), mostly(5, 4)];
        let two = |first: usize| both(first, first.saturating_add(1)) / 2;
        let rest = [
            two(6),
            two(8),
            at(10),
            at(11),
            two(12),
            two(14),
            at(16),
            at(17),
            at(18),
            at(19),
            two(20),
            two(22),
            two(24),
            two(26),
            both(28, 29).saturating_add(both(30, 31)) / 4,
            two(32),
        ];
        for (to, from) in own.iter_mut().zip(whole.into_iter().chain(rest)) {
            *to = from;
        }
    } else if parts < PARTS {
        for (place, to) in own.iter_mut().enumerate() {
            *to = at(place.wrapping_shr(1));
        }
    }
}

impl Split {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let mut both = [Vec::new(), Vec::new()];
        for own in &mut both {
            grow(own, SLOTS, [(0.0, 0.0); BANDS])?;
        }
        let phase = |of: f64, line: usize| {
            let middle = MIDDLES
                .get(line)
                .copied()
                .unwrap_or_else(|| real(line.saturating_sub(LOWS).saturating_add(SPLIT)) + 0.5);
            turn(-of * middle / 2.0)
        };
        let [one, two, three] = LINKS;
        let zero = (0.0, 0.0);
        Ok(Self {
            books: Books {
                side: Pairs {
                    time: Book::new(codes::SIDE_TIME),
                    part: Book::new(codes::SIDE_BAND),
                },
                like: Pairs {
                    time: Book::new(codes::LIKE_TIME),
                    part: Book::new(codes::LIKE_BAND),
                },
            },
            side: Setup::default(),
            like: Setup::default(),
            has_more: false,
            last_side: [0; FINEST],
            last_like: [0; FINEST],
            ends: [0; SPANS],
            count: 0,
            sides: [[0; FINEST]; SPANS],
            likes: [[0; FINEST]; SPANS],
            are_fine: false,
            mixes: [Mix { left: (1.0, 0.0), right: (1.0, 0.0) }; PARTS],
            lows: Lows::new(),
            phases: [FIRST, one.2, two.2, three.2]
                .map(|of| std::array::from_fn(|line| phase(of, line))),
            before: [[zero; ECHOES]; 2],
            echoes: [[[zero; ECHOES]; 5]; 3],
            later: [[zero; LATER]; LONG],
            last: [zero; BANDS],
            now: 0,
            loudest: [0.0; PARTS],
            weaker: [0.0; PARTS],
            strong: [0.0; PARTS],
            both,
        })
    }

    /// Forgets all sound.
    pub(crate) fn reset(&mut self) {
        let zero = (0.0, 0.0);
        self.lows.reset();
        self.before = [[zero; ECHOES]; 2];
        self.echoes = [[[zero; ECHOES]; 5]; 3];
        self.later = [[zero; LATER]; LONG];
        self.last = [zero; BANDS];
        (self.loudest, self.weaker, self.strong) = ([0.0; PARTS], [0.0; PARTS], [0.0; PARTS]);
        self.mixes = [Mix { left: (1.0, 0.0), right: (1.0, 0.0) }; PARTS];
        (self.last_side, self.last_like) = ([0; FINEST], [0; FINEST]);
        self.count = 0;
    }

    /// Reads what a frame of so many values tells.
    pub(crate) fn read(&mut self, bits: &mut Bits<'_>, slots: usize) {
        self.count = 0;
        if bits.flag() {
            self.side = Setup::read(bits);
            self.like = Setup::read(bits);
            self.has_more = bits.flag();
        }
        let is_free = bits.flag();
        let number = bits.count(2);
        let count = if is_free {
            number.saturating_add(1)
        } else {
            [0, 1, 2, 4].get(number).copied().unwrap_or(0)
        };
        for (at, end) in (1usize..).zip(self.ends.iter_mut()).take(count) {
            *end = if is_free {
                bits.count(5).saturating_add(1)
            } else {
                at.saturating_mul(slots).checked_div(count).unwrap_or(0)
            };
        }
        let is_known = |own: Setup| !own.is_told || own.parts > 0;
        if !is_known(self.side) || !is_known(self.like) {
            return;
        }
        self.are_fine = self.side.is_fine;
        if self.side.is_told {
            let most = if self.are_fine { 15 } else { 7 };
            let next = |bits: &mut Bits<'_>, in_time: bool| match (self.are_fine, in_time) {
                (true, true) => codes::FINE_SIDE_TIME.step(bits, 30),
                (true, false) => codes::FINE_SIDE_BAND.step(bits, 30),
                (false, _) => self.books.side.step(bits, in_time, 14),
            };
            let to = (&mut self.last_side, &mut self.sides);
            read_steps(bits, self.side.parts, next, (0i32.saturating_sub(most), most), to, count);
        } else {
            (self.last_side, self.sides) = ([0; FINEST], [[0; FINEST]; SPANS]);
        }
        if self.like.is_told {
            let next = |bits: &mut Bits<'_>, in_time: bool| self.books.like.step(bits, in_time, 7);
            let to = (&mut self.last_like, &mut self.likes);
            read_steps(bits, self.like.parts, next, (0, 7), to, count);
        } else {
            (self.last_like, self.likes) = ([0; FINEST], [[0; FINEST]; SPANS]);
        }
        if self.has_more {
            let mut count = bits.count(4);
            if count == 15 {
                count = count.saturating_add(bits.count(8));
            }
            bits.skip(count.saturating_mul(8));
        }
        if bits.is_over() {
            return;
        }
        self.count = count.max(1);
        if count == 0 {
            // (What was told last goes on, but for what is told no longer.)
            (self.sides[0], self.likes[0], self.ends[0]) = (self.last_side, self.last_like, slots);
        }
        for (own, setup) in [(&mut self.sides, self.side), (&mut self.likes, self.like)] {
            own.iter_mut()
                .take(self.count)
                .filter(|_| setup.is_told)
                .for_each(|own| spread(own, setup.parts));
        }
        self.settle(slots);
    }

    /// Sees to it that spans follow each other, and that the last one ends where the frame does.
    fn settle(&mut self, slots: usize) {
        let count = self.count;
        let last = self.ends.get(count.wrapping_sub(1)).copied().unwrap_or(0);
        if count > 0 && last < slots && count < SPANS {
            // (What the last one told goes on.)
            self.sides.copy_within(count.saturating_sub(1)..count, count);
            self.likes.copy_within(count.saturating_sub(1)..count, count);
            self.count = count.saturating_add(1);
        }
        let mut before = 0usize;
        let mut left = self.count;
        for end in self.ends.iter_mut().take(self.count) {
            left = left.saturating_sub(1);
            let most = slots.saturating_sub(left);
            *end = if left == 0 { slots } else { (*end).max(before.saturating_add(1)).min(most) };
            before = *end;
        }
    }

    /// How a part is made in a span.
    fn mix(&self, span: usize, part: usize) -> Mix {
        let own = |all: &Steps| all.get(span).and_then(|own| own.get(part)).copied().unwrap_or(0);
        let (step, like) = (own(&self.sides), own(&self.likes));
        let table: &[f64] = if self.are_fine { &FINE_LOUDER } else { &LOUDER };
        let place = usize::try_from(step.unsigned_abs()).unwrap_or(0);
        let louder = table.get(place).copied().unwrap_or(0.0) * f64::from(step.signum());
        let ratio = (louder / 20.0 * std::f64::consts::LOG2_10).exp2();
        let right = (2.0 / (1.0 + ratio * ratio)).sqrt();
        let left = right * ratio;
        let alike = usize::try_from(like).ok().and_then(|own| ALIKE.get(own)).unwrap_or(&1.0);
        let apart = alike.acos() / 2.0;
        let around = apart * (right - left) / std::f64::consts::SQRT_2;
        let two = |loud: f64, angle: f64| {
            let (up, across) = angle.sin_cos();
            (single(loud * across), single(loud * up))
        };
        Mix { left: two(left, around + apart), right: two(right, around - apart) }
    }

    /// Forgets the echoes of all bands from one on: a sound that has ended there does not go on in them.
    pub(crate) fn hush(&mut self, band: usize) {
        let line = band.saturating_sub(SPLIT).saturating_add(LOWS);
        let lines = self.before.iter_mut().chain(self.echoes.iter_mut().flatten());
        lines.flat_map(|own| own.iter_mut().skip(line)).for_each(|own| *own = (0.0, 0.0));
        let line = line.saturating_sub(ECHOES);
        let last = self.last.iter_mut().skip(line.saturating_sub(LATER));
        let lines = self.later.iter_mut().flat_map(|own| own.iter_mut().skip(line));
        lines.chain(last).for_each(|own| *own = (0.0, 0.0));
    }

    /// Makes both sides of a frame's values, which some later ones follow.
    pub(crate) fn make(&mut self, values: &[Slot], slots: usize) {
        let mut spans = 0..self.count;
        let mut end = 0usize;
        let mut goal = self.mixes;
        let mut steps = [Mix { left: (0.0, 0.0), right: (0.0, 0.0) }; PARTS];
        for at in 0..slots.min(SLOTS) {
            if let Some(span) = (at == end).then(|| spans.next()).flatten() {
                self.mixes = goal;
                let next = self.ends.get(span).copied().unwrap_or(slots);
                let by =
                    1.0 / f32::from(u16::try_from(next.saturating_sub(at)).unwrap_or(1).max(1));
                end = next;
                for (part, (goal, step)) in goal.iter_mut().zip(&mut steps).enumerate() {
                    let from = *goal;
                    *goal = self.mix(span, part);
                    let slow = |to: Pair, from: Pair| ((to.0 - from.0) * by, (to.1 - from.1) * by);
                    *step = Mix {
                        left: slow(goal.left, from.left),
                        right: slow(goal.right, from.right),
                    };
                }
            }
            for (own, step) in self.mixes.iter_mut().zip(&steps) {
                own.left = (own.left.0 + step.left.0, own.left.1 + step.left.1);
                own.right = (own.right.0 + step.right.0, own.right.1 + step.right.1);
            }
            let Some(now) = values.get(at) else { return };
            let ahead = values.get(at.saturating_add(AHEAD)).unwrap_or(now);
            let mut lines = [(0.0, 0.0); LINES];
            let own = self.lows.split(ahead);
            for (to, own) in lines.iter_mut().zip(own.iter().chain(now.iter().skip(SPLIT))) {
                *to = *own;
            }
            self.put(at, &lines);
        }
        self.mixes = goal;
        self.count = 0;
    }

    /// How much of the echoes each part has: less while a sound ends, which would be heard on both sides for longer.
    fn fade(&mut self, lines: &[Pair; LINES]) -> [f32; PARTS] {
        let mut power = [0.0f32; PARTS];
        for (line, own) in lines.iter().enumerate() {
            if let Some(power) = power.get_mut(part(line)) {
                *power += own.0 * own.0 + own.1 * own.1;
            }
        }
        let all = self.loudest.iter_mut().zip(&mut self.weaker).zip(&mut self.strong);
        for (power, ((loudest, weaker), strong)) in power.iter_mut().zip(all) {
            *loudest = kept(*loudest * FADE).max(*power);
            *weaker = kept(*weaker + (*loudest - *power - *weaker) * FOLLOW);
            *strong = kept(*strong + (*power - *strong) * FOLLOW);
            let far = *weaker * ENDS;
            *power = if far <= *strong { 1.0 } else { *strong / far };
        }
        power
    }

    /// The echoes of all lines.
    fn echo(&mut self, lines: &[Pair; LINES]) -> [Pair; LINES] {
        let mut all = [(0.0, 0.0); LINES];
        let [first, rest @ ..] = &self.phases;
        let [even, odd] = &mut self.before;
        let before = if self.now & 1 == 0 { even } else { odd };
        for (((to, own), before), phase) in all.iter_mut().zip(lines).zip(before).zip(first) {
            *to = times(*before, *phase);
            *before = *own;
        }
        for (((late, left, _), phases), echoes) in LINKS.iter().zip(rest).zip(&mut self.echoes) {
            let place = self.now.checked_rem(*late).unwrap_or(0);
            let Some(echoes) = echoes.get_mut(place) else { continue };
            for (line, ((to, echo), phase)) in all.iter_mut().zip(echoes).zip(phases).enumerate() {
                let far = line.saturating_sub(LOWS.saturating_sub(SPLIT).saturating_add(WEAKER.0));
                let far = f32::from(u8::try_from(far).unwrap_or(0));
                let left = left * (1.0 - far * WEAKER.1);
                let was = times(*echo, *phase);
                let next = (was.0 - left * to.0, was.1 - left * to.1);
                *echo = (kept(to.0 + left * next.0), kept(to.1 + left * next.1));
                *to = next;
            }
        }
        let place = self.now.checked_rem(LONG).unwrap_or(0);
        let later = self.later.get_mut(place).map(|own| own.iter_mut()).into_iter().flatten();
        let later = later.chain(self.last.iter_mut());
        for ((to, own), later) in all.iter_mut().zip(lines).skip(ECHOES).zip(later) {
            *to = *later;
            *later = *own;
        }
        self.now = self.now.wrapping_add(1) % (2 * 3 * 2 * 5 * 7);
        all
    }

    /// Puts both sides of a time together.
    fn put(&mut self, at: usize, lines: &[Pair; LINES]) {
        let fade = self.fade(lines);
        let echoes = self.echo(lines);
        let [left, right] = &mut self.both;
        let (Some(left), Some(right)) = (left.get_mut(at), right.get_mut(at)) else { return };
        for own in [&mut *left, &mut *right] {
            own.iter_mut().take(SPLIT).for_each(|own| *own = (0.0, 0.0));
        }
        for (line, (own, echo)) in lines.iter().zip(&echoes).enumerate() {
            let part = part(line);
            let (Some(mix), Some(fade)) = (self.mixes.get(part), fade.get(part)) else { continue };
            let two = |by: Pair| {
                let more = by.1 * fade;
                (own.0 * by.0 + echo.0 * more, own.1 * by.0 + echo.1 * more)
            };
            let band = line.checked_sub(LOWS).map(|own| own.saturating_add(SPLIT));
            let (one, other) = (two(mix.left), two(mix.right));
            // (The lowest are put together again.)
            let low = if line < 6 { 0 } else { line.wrapping_shr(1).wrapping_sub(2) };
            for (to, own) in [(&mut *left, one), (&mut *right, other)] {
                let Some(to) = to.get_mut(band.unwrap_or(low)) else { continue };
                *to = if band.is_some() { own } else { (to.0 + own.0, to.1 + own.1) };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Silence is nothing in the end: what is left of a sound does not become ever less without coming to its end.
    #[test]
    fn echoes_come_to_an_end() {
        let mut own = Split::new().unwrap();
        let slots = 32;
        let of = |loud: f32| vec![[(loud, -loud); BANDS]; slots + AHEAD];
        own.make(&of(0.5), slots);
        let was = own.echoes.iter().flatten().flatten().filter(|own| own.0.abs() > 0.01).count();
        assert!(was > 100, "{was}");
        let quiet = of(0.0);
        // (So many frames that an echo of which most is left each time has become less than a billionth of a billionth.)
        for _ in 0..80 {
            own.make(&quiet, slots);
        }
        let lines = own.echoes.iter().flatten().flatten().chain(own.later.iter().flatten());
        assert!(lines.clone().all(|own| own.0.to_bits() << 1 == 0 && own.1.to_bits() << 1 == 0));
        let averages = own.loudest.iter().chain(&own.weaker).chain(&own.strong);
        assert!(averages.clone().all(|own| own.to_bits() << 1 == 0));
    }
}
