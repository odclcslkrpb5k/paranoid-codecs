//! Pictures that are one field of a frame (§10.1 to §10.4): their motions, each to one of the two fields that were last before, or of the
//! two that come after.

use crate::Error;
use crate::blocks::{
    At, DAMAGED, Own, Reader, Source, Which, bit, halved, middle, middle_of, steps,
};
use crate::header::Kind;
use crate::lines::{FOURS, KINDS_FOUR, KINDS_ONE};
use crate::motion::low;

/// How a motion to one field is made one to the other (tables 113 to 115).
#[derive(Clone, Copy)]
struct Turn {
    /// To the field that is nearer: 256ths.
    plain: i32,
    /// To that which is farther, of small motions, and of others: 256ths.
    small: i32,
    large: i32,
    /// Which motions are not small any more: across, and down.
    zone: [i32; 2],
    /// What is added to the size of these.
    more: [i32; 2],
}

const fn turn(plain: i32, [small, large]: [i32; 2], zone: [i32; 2], more: [i32; 2]) -> Turn {
    Turn { plain, small, large, zone, more }
}

/// Table 113: of the first field of a frame, by how many frames lie between it and the other, up to 3.
const FIRST: [Turn; 4] = [
    turn(128, [512, 219], [32, 8], [37, 10]),
    turn(192, [341, 236], [48, 12], [20, 5]),
    turn(213, [307, 242], [53, 13], [14, 4]),
    turn(224, [293, 245], [56, 14], [11, 3]),
];
/// Table 114: of the second.
const SECOND: [Turn; 4] = [
    turn(128, [512, 219], [32, 8], [37, 10]),
    turn(64, [1024, 204], [16, 4], [52, 13]),
    turn(43, [1536, 200], [11, 3], [56, 14]),
    turn(32, [2048, 198], [8, 2], [58, 15]),
];
/// Table 115: of the first field of a frame between two others, to the one after it.
const BACK: [Turn; 4] = [
    turn(171, [384, 230], [43, 11], [26, 7]),
    turn(205, [320, 239], [51, 13], [17, 4]),
    turn(219, [299, 244], [55, 14], [12, 3]),
    turn(228, [288, 246], [57, 14], [10, 3]),
];
/// From this size on motions are the same to both fields: across, and down.
const FAR: [i32; 2] = [255, 63];
/// How far a motion may be from one of those around it before a bit says which it is: in quarters of a sample.
const UNLIKE: u32 = 32;

/// A motion, and whether it is to the field that has the other lines than this one.
type Moved = ([i16; 2], bool);

/// One motion for all of a macroblock, of those to the field that most are to; if it is two and two, to that of the same lines
/// (figures 123 and 125).
pub(crate) fn pick(motions: &[[i16; 2]; 4], others: u8) -> Moved {
    let others = others & 0b1111;
    let is_other = others.count_ones() > 2;
    let left_out = if is_other { !others & 0b1111 } else { others };
    (middle(motions, left_out).unwrap_or_default(), is_other)
}

impl Reader<'_, '_> {
    /// One of a field that is made of others.
    pub(crate) fn field(&mut self, at: At, index: usize, own: &mut Own) -> Result<(), Error> {
        let books = if self.task.told.mode.has_four { &KINDS_FOUR } else { &KINDS_ONE };
        let book = books.get(self.task.head.kinds).ok_or(DAMAGED)?;
        // (Tables 111 and 112.)
        let kind = book.read(&mut self.bits).ok_or(DAMAGED)?;
        if kind < 2 {
            own.alone = 0b11_1111;
            own.scale = self.scale(at)?;
            let is_expected = self.bits.flag();
            if kind == 1 {
                own.coded = self.pattern_lines()?;
            }
            return self.all(at, own, is_expected, None);
        }
        own.has_four = kind > 5;
        let is_apart = matches!(kind, 3 | 5);
        if self.task.told.kind == Kind::Both {
            self.field_between((at, index), own, is_apart)?;
        } else {
            self.lead(at, own, 0, is_apart)?;
            self.make_field(at, own, (0, false));
        }
        if !matches!(kind, 4 | 5 | 7) {
            return Ok(());
        }
        own.coded = self.pattern_lines()?;
        own.scale = self.scale(at)?;
        let cut = self.cut()?;
        self.all(at, own, false, cut)
    }

    /// One of a field between two others.
    fn field_between(
        &mut self,
        (at, index): (At, usize),
        own: &mut Own,
        is_apart: bool,
    ) -> Result<(), Error> {
        let mut uses = [true, false];
        let mut is_direct = false;
        let mut differs = [is_apart; 2];
        if !self.task.head.past.of(index, &mut self.bits) {
            uses = [false, true];
            if !own.has_four {
                // (Table 110.)
                match self.bits.ones(2) {
                    0 => {}
                    1 => is_direct = true,
                    _ => {
                        uses = [true; 2];
                        differs[1] = self.bits.flag();
                    }
                }
            }
        }
        if is_direct {
            self.direct_field(index, own);
            uses = [true; 2];
        } else {
            for (list, (is_used, differs)) in (0..2).zip(uses.into_iter().zip(differs)) {
                if is_used {
                    self.lead(at, own, list, differs)?;
                }
            }
            for (list, is_used) in (0..2).zip(uses) {
                if !is_used {
                    // (What is expected of those after it goes by what would have been expected here.)
                    let moved = self.moved_field(at, own, (list, None), ([0; 2], false));
                    own.set(list, None, moved);
                }
            }
        }
        let mut mix = false;
        for (list, is_used) in (0..2).zip(uses) {
            if is_used {
                self.make_field(at, own, (list, mix));
                mix = true;
            }
        }
        Ok(())
    }

    /// The motions to both others that the field of the same lines after it leads to expect (figure 126).
    fn direct_field(&self, index: usize, own: &mut Own) {
        let [upper, lower] =
            self.task.next.map_or([None, None], |own| [Some(&own.fields[0]), Some(&own.fields[1])]);
        let all = if self.task.is_bottom { lower } else { upper };
        let (motion, is_other) = all.and_then(|own| own.get(index)).copied().unwrap_or_default();
        let way = self.task.told.way;
        for (list, way) in [(0usize, way), (1, way.wrapping_sub(256))] {
            let motion = motion.map(|own| {
                let own = i32::from(own).wrapping_mul(way);
                low(if self.task.told.mode.is_half {
                    own.wrapping_add(255).wrapping_shr(9).wrapping_mul(2)
                } else {
                    own.wrapping_add(128).wrapping_shr(8)
                })
            });
            own.set(list, None, (motion, is_other));
        }
    }

    /// Reads the motion of a macroblock to one of the two others, or its four.
    fn lead(&mut self, at: At, own: &mut Own, list: usize, is_apart: bool) -> Result<(), Error> {
        let is_both = self.task.told.only.is_none();
        if !own.has_four {
            let by = if is_apart { self.apart_lines(is_both)? } else { ([0; 2], false) };
            let moved = self.moved_field(at, own, (list, None), by);
            own.set(list, None, moved);
            return Ok(());
        }
        let book = FOURS.get(self.task.head.fours).ok_or(DAMAGED)?;
        let differ = book.read(&mut self.bits).ok_or(DAMAGED)?;
        for (block, bit) in (0..4usize).zip([8u8, 4, 2, 1]) {
            let is_apart = differ & bit != 0;
            let by = if is_apart { self.apart_lines(is_both)? } else { ([0; 2], false) };
            let moved = self.moved_field(at, own, (list, Some(block)), by);
            own.set(list, Some(block), moved);
        }
        Ok(())
    }

    /// The motions above a macroblock or one of its blocks, beside that, and at the left (figures 115 and 116).
    fn around_field(
        &self,
        (x, y): At,
        now: &Own,
        (list, block): (usize, Option<usize>),
    ) -> [Option<Moved>; 3] {
        let own = |own: &Own, block: usize| own.get(list, block);
        let get = |x: Option<usize>, y: Option<usize>, block: usize| {
            let other = self.state.own((x?, y?));
            if other.alone == 0 { own(&other, block) } else { None }
        };
        let up = y.checked_sub(1).filter(|own| *own >= self.first);
        let (here, before) = (Some(x), x.checked_sub(1));
        let after = Some(x.saturating_add(1)).filter(|own| *own < self.state.shape.across);
        let is_only = self.state.shape.across == 1;
        let all = match block {
            None => {
                let beside = if after.is_some() { after } else { before };
                [get(here, up, 2), get(beside, up, 2), get(before, Some(y), 1)]
            }
            Some(0) => {
                let beside = if before.is_some() { before } else { here };
                [get(here, up, 2), get(beside, up, 3), get(before, Some(y), 1)]
            }
            Some(1) => {
                let beside = if after.is_some() { after } else { here };
                [get(here, up, 3), get(beside, up, 2), own(now, 0)]
            }
            Some(2) => [own(now, 0), own(now, 1), get(before, Some(y), 3)],
            Some(_) => [own(now, 1), own(now, 0), own(now, 2)],
        };
        let has_above = up.is_some() || block.is_some_and(|own| own > 1);
        if is_only && has_above { [all[0], None, None] } else { all }
    }

    /// A motion to the field of the other lines, or to that of the same, as one to the other of the two (figures 119 and 127).
    fn turned(&self, own: [i32; 2], list: usize, to_other: bool) -> [i32; 2] {
        let is_later = self.task.is_later;
        let is_back = list == 1 && !is_later;
        let all = match (list, is_later) {
            (1, false) => &BACK,
            // (Seen from the second field on, what comes after it is as what was before the first.)
            (1, true) | (_, false) => &FIRST,
            (_, true) => &SECOND,
        };
        let far = self.task.distances.get(list).copied().unwrap_or(0).min(3);
        let turn = all.get(usize::from(far)).unwrap_or(&all[3]);
        if to_other != is_back {
            return own.map(|own| own.wrapping_mul(turn.plain).wrapping_shr(8));
        }
        let [wide, high] = self.task.told.reach.range;
        let is_shifted = to_other && self.task.is_bottom;
        let shift = [0, i32::from(is_shifted)];
        let mut all = [0; 2];
        let parts = turn.zone.into_iter().zip(turn.more).zip([wide, high.wrapping_shr(1)]);
        let each = all.iter_mut().zip(own).zip(parts).zip(FAR.into_iter().zip(shift));
        for (((to, own), ((zone, more), range)), (far, shift)) in each {
            let size = own.wrapping_abs();
            let turned = if size > far {
                own
            } else if size < zone {
                own.wrapping_mul(turn.small).wrapping_shr(8)
            } else {
                let turned = own.wrapping_mul(turn.large).wrapping_shr(8);
                turned.wrapping_add(more.wrapping_mul(own.signum()))
            };
            let least = range.wrapping_neg().wrapping_add(shift);
            *to = turned.max(least).min(range.wrapping_sub(1).wrapping_add(shift));
        }
        all
    }

    /// The motion of a macroblock or a block: of what is expected, and how far it is from that and whether to the field that is less
    /// expected (§10.3.5.4).
    fn moved_field(
        &mut self,
        at: At,
        now: &Own,
        (list, block): (usize, Option<usize>),
        (by, is_turned): ([i32; 2], bool),
    ) -> Moved {
        let told = self.task.told;
        let half = u32::from(told.mode.is_half);
        let around = self.around_field(at, now, (list, block));
        let around = around.map(|own| {
            own.map(|(own, is_other)| (own.map(|own| i32::from(own).wrapping_shr(half)), is_other))
        });
        let is_other = told.only.unwrap_or_else(|| {
            let count = |is: bool| {
                around.iter().flatten().fold(0u8, |sum, own| sum.wrapping_add((own.1 == is).into()))
            };
            (count(false) <= count(true)) != is_turned
        });
        let [above, beside, left] = around.map(|own| {
            own.map(|(own, is)| {
                if is == is_other || told.only.is_some() {
                    own
                } else {
                    self.turned(own, list, is_other)
                }
            })
        });
        let mut there = [above, beside, left].into_iter().flatten();
        let mut expected = match (there.next(), there.next(), there.next()) {
            (Some(one), Some(two), third) => {
                let [one, two, three] =
                    [one, two, third.unwrap_or_default()].map(|own| own.map(low));
                middle_of(one, two, three).map(i32::from)
            }
            (first, _, _) => first.unwrap_or_default(),
        };
        if let (Kind::Past, Some(above), Some(left)) = (told.kind, above, left) {
            let is_far = |other| steps(expected, other) > UNLIKE.wrapping_shr(half);
            if is_far(above) || is_far(left) {
                expected = if self.bits.flag() { above } else { left };
            }
        }
        let [wide, high] = told.reach.range;
        let high = if told.only.is_none() { high.wrapping_shr(1) } else { high };
        // (Figure 112: from the lower field to the upper there is one step more down than up.)
        let shift = i32::from(is_other && self.task.is_bottom);
        let sum = |a: i32, b: i32, range: i32, shift: i32| {
            let mask = range.wrapping_mul(2).wrapping_sub(1);
            let own = a.wrapping_add(b).wrapping_sub(shift).wrapping_add(range) & mask;
            low(own.wrapping_sub(range).wrapping_add(shift).wrapping_shl(half))
        };
        let own = [sum(expected[0], by[0], wide, 0), sum(expected[1], by[1], high, shift)];
        (own, is_other)
    }

    /// Makes a macroblock of the fields before it, or of those after it.
    fn make_field(&mut self, at: At, own: &mut Own, (list, mix): (usize, bool)) {
        let source = |is_other: bool| Source { is_next: list == 1, is_other, mix };
        let (motions, others) = own.list(list);
        let (motion, is_other) = pick(&motions, others);
        if own.has_four {
            for (motion, block) in motions.into_iter().zip(0..usize::MAX) {
                let is_other = others & bit(block) != 0;
                self.predict(at, Which::Block(block), motion, source(is_other));
            }
        } else {
            self.predict(at, Which::All, motion, source(is_other));
        }
        let motion = halved(motion);
        let shift =
            if is_other && !own.has_four { if self.task.is_bottom { 2 } else { -2 } } else { 0 };

        if list == 0 {
            own.colour = motion;
            if is_other {
                own.others[0] |= 0b11_0000;
            }
        }
        let motion = self.rounded(motion, mix, shift);
        for block in 4..6 {
            self.predict(at, Which::Block(block), motion, source(is_other));
        }
    }
}

impl Own {
    /// Its four motions to one of the two others, and which of them are to the field of the other lines.
    fn list(&self, list: usize) -> ([[i16; 2]; 4], u8) {
        let [first, second] = self.others;
        if list == 0 { (self.motions, first) } else { (self.seconds, second) }
    }

    fn get(&self, list: usize, block: usize) -> Option<Moved> {
        let (motions, others) = self.list(list);
        Some((*motions.get(block)?, others & bit(block) != 0))
    }

    /// Notes the motion of a block, or of all.
    fn set(&mut self, list: usize, block: Option<usize>, (motion, is_other): Moved) {
        let [first, second] = &mut self.others;
        let (all, others) =
            if list == 0 { (&mut self.motions, first) } else { (&mut self.seconds, second) };
        for (to, i) in all.iter_mut().zip(0..usize::MAX) {
            if block.is_none_or(|own| own == i) {
                *to = motion;
                *others &= !bit(i);
                if is_other {
                    *others |= bit(i);
                }
            }
        }
    }
}
