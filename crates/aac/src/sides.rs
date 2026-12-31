//! What USAC tells of two sides that are made of one sound (ISO/IEC 23003-3, 7.11, after ISO/IEC 23003-1): for some times of a frame, by how
//! much louder one is than the other in each part of the sound, how alike they are, and how far apart their waves.

use crate::bits::Bits;
use crate::codes::Loose;
use crate::sides_codes as codes;

/// Parts of the sound that are told apart, at the most.
pub(crate) const PARTS: usize = 28;
/// So many there are, by the number a stream has for that.
const COUNTS: [usize; 8] = [0, 28, 20, 14, 10, 7, 5, 4];
/// Parts that are told together, by the number for that.
const WIDTHS: [usize; 4] = [1, 2, 5, 28];
/// Times of a frame that can be told, and the end of the frame, if none of them is that.
pub(crate) const SETS: usize = 9;
/// Values of a band in a frame, at the most.
pub(crate) const SLOTS: usize = 64;
/// How fast mixes follow, in values: by the number for that.
const PACES: [u8; 4] = [6, 7, 8, 9];
/// What stands for two numbers that follow later, as they are.
const ESCAPE: i32 = 255;

/// How the echoes of a sound are made to be as sudden as it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shaping {
    Never,
    /// They follow the sound itself.
    Same,
    /// It is told how loud each side is at each time: in steps of so many to an octave.
    Told(u8),
    /// Times are told that have no echoes, but the sound itself, turned.
    Sudden,
}

/// Of what two sides are made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// Of one channel.
    One,
    /// Of one with its high sounds, and another that tells more of so many low parts.
    Low(usize),
    /// The same, but high sounds are made after that, for each side.
    Before(usize),
}

/// What the setup says of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Sides {
    pub(crate) way: Way,
    pub(crate) parts: usize,
    /// How much louder the sound is made, in quarters of twice as loud.
    pub(crate) gain: u8,
    pub(crate) shaping: Shaping,
    /// Which of three ways to spread echoes over the bands it is.
    pub(crate) echo: u8,
    /// Frames can tell more than one time, and how fast mixes follow.
    is_rich: bool,
    /// How far apart waves are is told, for so many parts.
    pub(crate) has_phases: bool,
    pub(crate) phases: usize,
    /// The two channels are sides, whose middle and difference are meant.
    pub(crate) is_apart: bool,
}

impl Sides {
    /// Reads a `Mps212Config`, of the kind of this number (from 1 on).
    pub(crate) fn read(bits: &mut Bits<'_>, kind: u32) -> Option<Self> {
        let parts = COUNTS.get(bits.count(3)).copied().filter(|own| *own > 0)?;
        let gain = bits.small(3);
        let shaping = bits.read(2);
        let echo = bits.small(2);
        if echo > 2 {
            return None;
        }
        let (is_rich, has_phases) = (bits.flag(), bits.flag());
        let mut phases = match parts {
            4 | 5 => 2,
            7 => 3,
            10 => 5,
            14 => 7,
            _ => 10,
        };
        if bits.flag() {
            phases = bits.count(5);
        }
        let (mut way, mut is_apart) = (Way::One, false);
        if kind > 1 {
            let more = bits.count(5);
            is_apart = bits.flag();
            phases = phases.max(more);
            if more > parts {
                return None;
            }
            way = if kind == 2 { Way::Low(more) } else { Way::Before(more) };
        }
        if phases > parts {
            return None;
        }
        let shaping = match shaping {
            0 => Shaping::Never,
            1 => Shaping::Same,
            2 => Shaping::Told(if bits.flag() { 3 } else { 2 }),
            _ => Shaping::Sudden,
        };
        Some(Self { way, parts, gain, shaping, echo, is_rich, has_phases, phases, is_apart })
    }

    /// The parts of which a second channel tells more.
    pub(crate) fn more(&self) -> Option<usize> {
        match self.way {
            Way::One => None,
            Way::Low(own) | Way::Before(own) => Some(own),
        }
    }
}

/// One number for each part.
type Row = [i32; PARTS];
/// The same for each time.
type Rows = [Row; SETS];

/// The three things that are told, each in steps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Thing {
    /// By how much one side is louder.
    Loud,
    Alike,
    Phase,
}

impl Thing {
    /// Numbers there are, and the one that stands for 0.
    fn levels(self, is_coarse: bool) -> (u8, i32) {
        match (self, is_coarse) {
            (Self::Loud, false) => (5, 15),
            (Self::Loud, true) => (4, 7),
            (Self::Alike, false) | (Self::Phase, true) => (3, 0),
            (Self::Alike, true) => (2, 0),
            (Self::Phase, false) => (4, 0),
        }
    }

    fn first(self) -> &'static Loose {
        match self {
            Self::Loud => &codes::SIDE_FIRST,
            Self::Alike => &codes::LIKE_FIRST,
            Self::Phase => &codes::PHASE_FIRST,
        }
    }

    fn steps(self, in_time: bool) -> &'static Loose {
        let own = match self {
            Self::Loud => &codes::SIDE,
            Self::Alike => &codes::LIKE,
            Self::Phase => &codes::PHASE,
        };
        if in_time { &own[1] } else { &own[0] }
    }

    fn pairs(self, in_time: bool, of_two_times: bool) -> &'static [Loose; 4] {
        let own = match self {
            Self::Loud => &codes::SIDE_PAIRS,
            Self::Alike => &codes::LIKE_PAIRS,
            Self::Phase => &codes::PHASE_PAIRS,
        };
        let own = if in_time { &own[1] } else { &own[0] };
        if of_two_times { &own[1] } else { &own[0] }
    }

    /// Whether steps are told without their sign, which follows.
    fn has_signs(self) -> bool {
        self != Self::Phase
    }

    /// Finer steps out of coarse ones.
    fn finer(self, own: i32) -> i32 {
        match (self, own.saturating_mul(2)) {
            (Self::Loud, 14) => 15,
            (Self::Loud, -14) => -15,
            (_, own) => own,
        }
    }

    /// A step as it can be.
    fn within(self, own: i32) -> i32 {
        match self {
            Self::Loud => own.clamp(-15, 15),
            Self::Alike => own.clamp(0, 7),
            Self::Phase => own & 15,
        }
    }
}

/// Parts that are told together: where each group begins, and the last one's end; and how many there are. The first ones are smaller, if they
/// do not go into it.
fn groups(parts: usize, width: usize) -> ([usize; PARTS + 1], usize) {
    let mut own = [0; PARTS + 1];
    let count = parts.div_ceil(width.max(1));
    let over = count.saturating_mul(width).saturating_sub(parts);
    let less = over.checked_div(count).unwrap_or(0);
    let more = over.checked_rem(count).unwrap_or(0);
    let mut at = 0usize;
    for (group, to) in (0..count).zip(own.iter_mut().skip(1)) {
        let less = less.saturating_add(usize::from(group < more));
        at = at.saturating_add(width.saturating_sub(less)).min(PARTS);
        *to = at;
    }
    (own, count)
}

/// The next number of a kind that has a sign after it, unless it is 0.
fn signed(bits: &mut Bits<'_>, own: i32) -> i32 {
    if own != 0 && bits.flag() { own.wrapping_neg() } else { own }
}

/// Bits of so many numbers below `levels`, told as one.
fn size(levels: u64, count: usize) -> (u8, u64) {
    let all = (0..count).fold(1u64, |all, _| all.saturating_mul(levels));
    let bits = 64u32.saturating_sub(all.saturating_sub(1).leading_zeros());
    (u8::try_from(bits).unwrap_or(0), all)
}

/// Pairs of steps by one code each: how large they can be is told first, and those of each row that are no steps. Those that no code stands for
/// come last.
fn pairs(
    bits: &mut Bits<'_>,
    (thing, in_time, of_two): (Thing, bool, bool),
    firsts: usize,
    count: usize,
) -> ([i32; 2], [[i32; 2]; PARTS]) {
    /// How many of them are told as one, by how large they can be: of 3, 5, 7 ... numbers.
    const TOGETHER: [usize; 10] = [1, 5, 1, 6, 1, 2, 1, 1, 1, 4];
    let mut kind = codes::MOST.step(bits, 0);
    if thing == Thing::Phase {
        kind = kind.wrapping_sub(1) & 3;
    }
    let most = kind.wrapping_mul(2).wrapping_add(if thing == Thing::Loud { 3 } else { 1 });
    let mut first = [0; 2];
    first.iter_mut().take(firsts).for_each(|to| *to = thing.first().step(bits, 0));
    let mut all = [[0; 2]; PARTS];
    let mut late = [false; PARTS];
    let Some(code) = thing.pairs(in_time, of_two).get(usize::try_from(kind).unwrap_or(0)) else {
        return (first, all);
    };
    for (to, late) in all.iter_mut().zip(&mut late).take(count) {
        let own = code.step(bits, 0);
        if own == ESCAPE {
            *late = true;
            continue;
        }
        let (mut one, mut two) = (own.wrapping_shr(4), own & 15);
        let (sum, less) = (one.wrapping_add(two), one.wrapping_sub(two));
        (one, two) = if sum > most {
            (most.wrapping_mul(2).wrapping_add(1).wrapping_sub(sum), less.wrapping_neg())
        } else {
            (sum, less)
        };
        if thing.has_signs() && one.wrapping_add(two) != 0 && bits.flag() {
            (one, two) = (one.wrapping_neg(), two.wrapping_neg());
        }
        if one != two && bits.flag() {
            (one, two) = (two, one);
        }
        *to = [one, two];
    }
    let levels = u64::from(most.unsigned_abs()).saturating_mul(2).saturating_add(1);
    let together = TOGETHER.get(usize::try_from(most).unwrap_or(0)).copied().unwrap_or(1);
    let mut left = late.iter().filter(|own| **own).fold(0usize, |all, _| all.saturating_add(2));
    let mut held = (0u64, 1u64);
    let late = all.iter_mut().zip(late).filter(|own| own.1).flat_map(|own| own.0);
    for to in late {
        if held.1 == 1 {
            let next = left.min(together);
            left = left.saturating_sub(next);
            let (size, all) = size(levels, next);
            held = (u64::from(bits.read(size)), all);
        }
        // (The first of them is the highest digit.)
        held.1 = held.1.checked_div(levels).unwrap_or(1).max(1);
        let own = held.0.checked_div(held.1).unwrap_or(0);
        held.0 = held.0.checked_rem(held.1).unwrap_or(0);
        // (Damage can lead to more than there are digits.)
        *to = i32::try_from(own.checked_rem(levels).unwrap_or(0)).unwrap_or(0).wrapping_sub(most);
    }
    (first, all)
}

/// Reads one or two rows of steps by codes.
fn rows(
    bits: &mut Bits<'_>,
    thing: Thing,
    in_time: [bool; 2],
    is_two: bool,
    count: usize,
) -> ([Row; 2], bool) {
    let mut all = [[0; PARTS]; 2];
    let has_pairs = bits.flag();
    let of_two = has_pairs && is_two && bits.flag();
    if of_two {
        let has_first = in_time != [true; 2];
        let in_time = in_time != [false; 2];
        let firsts = usize::from(has_first);
        let kind = (thing, in_time, true);
        let (first, own) =
            pairs(bits, kind, firsts.saturating_mul(2), count.saturating_sub(firsts));
        let [one, two] = &mut all;
        if has_first {
            (one[0], two[0]) = (first[0], first[1]);
        }
        for ((one, two), own) in one.iter_mut().zip(two).skip(firsts).zip(own) {
            [*one, *two] = own;
        }
        return (all, true);
    }
    for (row, in_time) in all.iter_mut().zip(in_time).take(if is_two { 2 } else { 1 }) {
        let firsts = usize::from(!in_time);
        let left = count.saturating_sub(firsts);
        let code = thing.steps(in_time);
        let step = |bits: &mut Bits<'_>| {
            let own = code.step(bits, 0);
            if thing.has_signs() { signed(bits, own) } else { own }
        };
        if has_pairs {
            let kind = (thing, in_time, false);
            let (first, own) = pairs(bits, kind, firsts, left.wrapping_shr(1));
            if firsts > 0 {
                row[0] = first[0];
            }
            let own = own.as_flattened().iter().take(left & !1);
            for (to, own) in row.iter_mut().skip(firsts).zip(own) {
                *to = *own;
            }
            if left & 1 != 0
                && let Some(to) = row.get_mut(count.saturating_sub(1))
            {
                *to = step(bits);
            }
        } else {
            if firsts > 0 {
                row[0] = thing.first().step(bits, 0);
            }
            row.iter_mut().take(count).skip(firsts).for_each(|to| *to = step(bits));
        }
    }
    (all, false)
}

/// Adds steps up from part to part.
fn sum(own: &Row) -> Row {
    let mut all = 0i32;
    own.map(|step| {
        all = all.wrapping_add(step);
        all
    })
}

/// Adds steps to what they are told from, or takes them away; but the first one, if that is told as it is.
fn after(from: &Row, own: &Row, by: i32, has_first: bool) -> Row {
    let mut all = *own;
    for (to, from) in all.iter_mut().zip(from).skip(usize::from(has_first)) {
        *to = from.wrapping_add(to.wrapping_mul(by));
    }
    all
}

/// Reads one row, or two: `last` is the one before, if steps from it can be told.
fn told(
    bits: &mut Bits<'_>,
    (thing, is_coarse): (Thing, bool),
    is_two: bool,
    (last, can_time): (&Row, bool),
    count: usize,
) -> [Row; 2] {
    let (size, middle) = thing.levels(is_coarse);
    let mut all = [[0; PARTS]; 2];
    if bits.flag() {
        let [one, two] = &mut all;
        for (one, two) in one.iter_mut().zip(two).take(count) {
            // (Two rows are told in turn.)
            *one = bits.number(size).wrapping_sub(middle);
            if is_two {
                *two = bits.number(size).wrapping_sub(middle);
            }
        }
        return all;
    }
    let first = (is_two || can_time) && bits.flag();
    let second = is_two && (!first || can_time) && bits.flag();
    let (steps, of_two) = rows(bits, thing, [first, second], is_two, count);
    let is_mixed = of_two && first != second;
    let is_back = is_two && first && (!can_time || (!second && bits.flag()));
    // (Of the finest phases the lowest bit is told apart.)
    let is_half = thing == Thing::Phase && !is_coarse;
    if is_back {
        all[1] = sum(&steps[1]);
        all[0] = after(&all[1], &steps[0], -1, is_mixed);
    } else {
        all[0] = if first {
            let last = last.map(|own| own.wrapping_add(middle).wrapping_shr(u32::from(is_half)));
            after(&last, &steps[0], 1, is_mixed)
        } else {
            sum(&steps[0])
        };
        all[1] = if second { after(&all[0], &steps[1], 1, is_mixed) } else { sum(&steps[1]) };
    }
    for row in all.iter_mut().take(if is_two { 2 } else { 1 }) {
        for own in row.iter_mut().take(count) {
            if is_half {
                *own = own.wrapping_mul(2).wrapping_add(i32::from(bits.flag()));
            }
            *own = own.wrapping_sub(middle);
        }
    }
    all
}

/// What the last frame ended with.
#[derive(Clone, Copy, Debug)]
struct Last {
    row: Row,
    is_coarse: bool,
    /// The one that was read last, which steps are told from: it can be one that no time has had.
    read: Row,
    is_read_coarse: bool,
}

/// How a time tells something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Usual,
    Same,
    Between,
    Own,
}

impl Last {
    const NEW: Self =
        Self { row: [0; PARTS], is_coarse: false, read: [0; PARTS], is_read_coarse: false };

    /// Reads one thing of all times: all steps are fine ones then.
    fn read(
        &mut self,
        bits: &mut Bits<'_>,
        thing: Thing,
        parts: usize,
        is_alone: bool,
        ends: &[usize],
    ) -> Option<(Rows, [bool; SETS])> {
        let mut modes = [Mode::Usual; SETS];
        for (at, to) in (0..ends.len()).zip(&mut modes) {
            *to = match bits.read(2) {
                0 => Mode::Usual,
                1 => Mode::Same,
                2 => Mode::Between,
                _ => Mode::Own,
            };
            let is_first = at == 0 && is_alone;
            let is_last = at.saturating_add(1) == ends.len();
            if (is_first && matches!(to, Mode::Same | Mode::Between))
                || (is_last && *to == Mode::Between)
            {
                return None;
            }
        }
        let mut all = [[0; PARTS]; SETS];
        let mut coarse = [false; SETS];
        let mut second: Option<(Row, bool)> = None;
        for (at, mode) in (0..ends.len()).zip(modes) {
            match mode {
                Mode::Usual => {
                    *self = Self::NEW;
                }
                Mode::Same | Mode::Between => {}
                Mode::Own => {
                    if let Some((row, is_coarse)) = second.take() {
                        (self.row, self.is_coarse) = (row, is_coarse);
                    } else {
                        let (is_two, is_coarse) = (bits.flag(), bits.flag());
                        let width = WIDTHS.get(bits.count(2)).copied().unwrap_or(1);
                        if is_coarse != self.is_read_coarse {
                            self.read = self.read.map(|own| {
                                if is_coarse {
                                    own.checked_div(2).unwrap_or(0)
                                } else {
                                    thing.finer(own)
                                }
                            });
                        }
                        let (starts, count) = groups(parts, width);
                        let mut last = [0; PARTS];
                        for (to, start) in last.iter_mut().zip(starts).take(count) {
                            *to = self.read.get(start).copied().unwrap_or(0);
                        }
                        let can_time = at > 0 || !is_alone;
                        let own = told(bits, (thing, is_coarse), is_two, (&last, can_time), count);
                        let mask = if is_coarse { 7 } else { 15 };
                        let [one, two] = own.map(|own| {
                            let mut row = [0; PARTS];
                            for (own, range) in
                                own.iter().zip(starts.iter().zip(starts.iter().skip(1))).take(count)
                            {
                                let own = if thing == Thing::Phase { own & mask } else { *own };
                                row.get_mut(*range.0..*range.1).unwrap_or_default().fill(own);
                            }
                            row
                        });
                        (self.row, self.is_coarse) = (one, is_coarse);
                        second = is_two.then_some((two, is_coarse));
                        (self.read, self.is_read_coarse) =
                            (if is_two { two } else { one }, is_coarse);
                    }
                }
            }
            *all.get_mut(at)? = self.row;
            *coarse.get_mut(at)? = self.is_coarse;
        }
        // (What is told as a second of two that is not there is no part of this frame.)
        for row in all.iter_mut().zip(coarse).filter(|own| own.1).map(|own| own.0) {
            *row = row.map(|own| thing.finer(own));
        }
        between(&mut all, &modes, ends, thing);
        for own in all.as_flattened_mut() {
            *own = thing.within(*own);
        }
        Some((all, coarse))
    }
}

/// Fills in times that lie between others.
fn between(all: &mut Rows, modes: &[Mode; SETS], ends: &[usize], thing: Thing) {
    let place =
        |at: usize| ends.get(at).map_or(0, |own| i32::try_from(own.saturating_sub(1)).unwrap_or(0));
    let mut before = None;
    for (at, mode) in (0..ends.len()).zip(modes) {
        if *mode != Mode::Between {
            before = Some(at);
            continue;
        }
        let Some(next) = (at..ends.len()).find(|own| modes.get(*own) != Some(&Mode::Between))
        else {
            return;
        };
        let (from, here, to) = (before.map_or(0, place), place(at), place(next));
        let rows = (all.get(before.unwrap_or(0)).copied(), all.get(next).copied());
        let ((Some(one), Some(two)), Some(own)) = (rows, all.get_mut(at)) else { return };
        for (own, (mut one, mut two)) in own.iter_mut().zip(one.into_iter().zip(two)) {
            if thing == Thing::Phase {
                // (The shorter way round.)
                let far = two.wrapping_sub(one);
                one = one.wrapping_add(if far > 8 { 16 } else { 0 });
                two = two.wrapping_add(if far < -8 { 16 } else { 0 });
            }
            let far = here.wrapping_sub(from).wrapping_mul(two.wrapping_sub(one));
            *own = one.wrapping_add(far.checked_div(to.wrapping_sub(from)).unwrap_or(0));
        }
        // (Without one before in this frame, the next one is told from here.)
        before = before.or(Some(at));
    }
}

/// What a frame tells.
#[derive(Clone, Debug)]
pub(crate) struct Told {
    /// Where the values end that each time leads to.
    pub(crate) ends: [usize; SETS],
    pub(crate) count: usize,
    pub(crate) louds: Rows,
    pub(crate) alikes: Rows,
    pub(crate) phases: Rows,
    /// Phases are there; they follow slowly; and which of the times were told by coarse ones.
    pub(crate) has_phases: bool,
    pub(crate) is_calm: bool,
    pub(crate) coarse: [bool; SETS],
    /// How slowly mixes follow, as the power of 2 of that many values, and in which parts, as bits.
    pub(crate) slow: [(u8, u32); SETS],
    /// Which sides have echoes that follow the sound, or are as loud as is told: by steps for each value.
    pub(crate) shaped: [bool; 2],
    pub(crate) shapes: [[u8; SLOTS]; 2],
    /// Values without echoes, and by how many eighths they are turned.
    pub(crate) sudden: [Option<u8>; SLOTS],
    is_sudden: bool,
    last: [Last; 3],
    last_slow: (u8, u32),
}

impl Told {
    /// Before any frame: nothing is told.
    pub(crate) const NEW: Self = Self {
        ends: [0; SETS],
        count: 0,
        louds: [[0; PARTS]; SETS],
        alikes: [[0; PARTS]; SETS],
        phases: [[0; PARTS]; SETS],
        has_phases: false,
        is_calm: false,
        coarse: [false; SETS],
        slow: [(8, 0); SETS],
        shaped: [false; 2],
        shapes: [[0; SLOTS]; 2],
        sudden: [None; SLOTS],
        is_sudden: false,
        last: [Last::NEW; 3],
        last_slow: (8, 0),
    };

    /// Reads a `Mps212Data`, of a frame of so many values.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        sides: &Sides,
        slots: usize,
        is_alone: bool,
    ) -> Option<()> {
        self.count = 0;
        let is_free = sides.is_rich && bits.flag();
        let count = if sides.is_rich { bits.count(3).saturating_add(1) } else { 1 };
        let mut before = 0;
        for (at, to) in (1..=count).zip(&mut self.ends) {
            *to = if is_free {
                bits.count(if slots > 32 { 6 } else { 5 }).saturating_add(1)
            } else {
                slots.saturating_mul(at).div_ceil(count.max(1))
            };
            if *to <= before || *to > slots {
                return None;
            }
            before = *to;
        }
        let is_alone = is_alone || bits.flag();
        let ends = self.ends;
        let ends = ends.get(..count)?;
        let [loud, alike, phase] = &mut self.last;
        self.louds = loud.read(bits, Thing::Loud, sides.parts, is_alone, ends)?.0;
        self.alikes = alike.read(bits, Thing::Alike, sides.parts, is_alone, ends)?.0;
        self.has_phases = sides.has_phases && bits.flag();
        self.is_calm = self.has_phases && bits.flag();
        self.phases = [[0; PARTS]; SETS];
        self.coarse = [false; SETS];
        if self.has_phases {
            (self.phases, self.coarse) =
                phase.read(bits, Thing::Phase, sides.phases, is_alone, ends)?;
        } else {
            *phase = Last::NEW;
        }
        self.slow = [(8, 0); SETS];
        if sides.is_rich {
            for to in self.slow.iter_mut().take(count) {
                *to = slow(bits, sides.parts, self.last_slow);
                self.last_slow = *to;
            }
        }
        self.shape(bits, sides, slots)?;
        if bits.is_over() {
            return None;
        }
        // (The frame's end is a time of its own, if none was told: all stays as it is.)
        self.count = count;
        if before < slots {
            let last = count.saturating_sub(1);
            for all in [&mut self.louds, &mut self.alikes, &mut self.phases] {
                let row = *all.get(last)?;
                *all.get_mut(count)? = row;
            }
            let (slow, coarse) = (*self.slow.get(last)?, *self.coarse.get(last)?);
            (*self.slow.get_mut(count)?, *self.coarse.get_mut(count)?) = (slow, coarse);
            *self.ends.get_mut(count)? = slots;
            self.count = count.saturating_add(1);
        }
        Some(())
    }

    /// Reads how echoes are shaped.
    fn shape(&mut self, bits: &mut Bits<'_>, sides: &Sides, slots: usize) -> Option<()> {
        self.shaped = [false; 2];
        if self.is_sudden {
            self.sudden = [None; SLOTS];
            self.is_sudden = false;
        }
        if sides.shaping == Shaping::Never || !bits.flag() {
            return Some(());
        }
        if sides.shaping == Shaping::Sudden {
            self.is_sudden = true;
            return sudden(bits, self.sudden.get_mut(..slots)?);
        }
        self.shaped = [bits.flag(), bits.flag()];
        if !matches!(sides.shaping, Shaping::Told(_)) {
            return Some(());
        }
        for shape in self.shapes.iter_mut().zip(self.shaped).filter(|own| own.1).map(|own| own.0) {
            let mut left = shape.get_mut(..slots)?;
            while !left.is_empty() {
                let own = codes::SHAPE.step(bits, 0);
                let count = usize::try_from(own & 15).unwrap_or(0).saturating_add(1);
                let (now, rest) = left.split_at_mut_checked(count)?;
                now.fill(u8::try_from(own.wrapping_shr(4)).unwrap_or(0));
                left = rest;
            }
        }
        Some(())
    }
}

/// Reads how fast mixes follow at a time, and in which parts they do so slowly.
fn slow(bits: &mut Bits<'_>, parts: usize, last: (u8, u32)) -> (u8, u32) {
    let mode = bits.read(2);
    if mode < 2 {
        return if mode == 0 { (8, 0) } else { last };
    }
    let pace = PACES.get(bits.count(2)).copied().unwrap_or(8);
    if mode == 2 {
        return (pace, u32::MAX);
    }
    let (starts, count) = groups(parts, WIDTHS.get(bits.count(2)).copied().unwrap_or(1));
    let mut all = 0u32;
    for (from, to) in starts.iter().zip(starts.iter().skip(1)).take(count) {
        if bits.flag() {
            for part in *from..*to {
                all |= 1u32.wrapping_shl(u32::try_from(part).unwrap_or(0));
            }
        }
    }
    (pace, all)
}

/// How many ways there are to take so many of `all`.
fn ways(all: usize, count: usize) -> u128 {
    let wide = |own: usize| u128::try_from(own).unwrap_or(0);
    let from = all.saturating_sub(count);
    (1..=count).fold(1u128, |ways, at| {
        let ways = ways.saturating_mul(wide(from.saturating_add(at)));
        ways.checked_div(wide(at)).unwrap_or(0)
    })
}

/// Reads which values are sudden, all of them as one number, and how each is turned.
fn sudden(bits: &mut Bits<'_>, to: &mut [Option<u8>]) -> Option<()> {
    let all = to.len();
    let mut left = bits.count(if all > 32 { 5 } else { 4 }).saturating_add(1);
    // (As many bits as the number of ways needs.)
    let size = 128u32.saturating_sub(ways(all, left).saturating_sub(1).leading_zeros());
    let size = u8::try_from(size).ok()?;
    let low = size.min(32);
    let high = u128::from(bits.read(size.saturating_sub(low)));
    let mut own = high.wrapping_shl(low.into()) | u128::from(bits.read(low));
    let mut are = [false; SLOTS];
    for (at, to) in (0..all).zip(are.get_mut(..all)?).rev() {
        if left == 0 {
            break;
        }
        // (So many are without this one.)
        let without = if left > at { 0 } else { ways(at, left) };
        if own >= without {
            own = own.saturating_sub(without);
            left = left.saturating_sub(1);
            *to = true;
        }
    }
    for (to, is) in to.iter_mut().zip(are) {
        *to = is.then(|| bits.small(3));
    }
    Some(())
}
