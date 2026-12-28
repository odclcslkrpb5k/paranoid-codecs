//! Pictures whose lines are of two moments, but are stored together (§10.5 to §10.10): their macroblocks, each of which can have the lines
//! of both fields apart, and where steps are made smaller in them.

use crate::Error;
use crate::blocks::{At, DAMAGED, Own, Reader, Source, State, Which, bit, halved, middle_of};
use crate::frame::{Frame, Shape};
use crate::header::Kind;
use crate::lines::{FOURS, MIXED_FOUR, MIXED_ONE, MOTIONS_BOTH, MOTIONS_ONE, PATTERNS_LINES, TWOS};
use crate::motion::{Place, Put, fine, low, plain};
use crate::turn::{Cut, filter};

/// What each motion of a macroblock is of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Form {
    /// All of it.
    #[default]
    One,
    /// One of its fields.
    Fields,
    /// One of its blocks.
    Four,
    /// The left or the right half of one of its fields.
    Halves,
}

impl Form {
    fn is_by_field(self) -> bool {
        matches!(self, Self::Fields | Self::Halves)
    }
}

/// Figure 148: the motion of colours down, of one of a field, for the lowest four bits of that of brightness.
const COLOUR_DOWN: [i16; 16] = [0, 0, 1, 2, 4, 4, 5, 6, 2, 2, 3, 8, 6, 6, 7, 12];

fn halved_by_field([x, y]: [i16; 2]) -> [i16; 2] {
    let [x, _] = halved([x, 0]);
    let more = usize::try_from(y & 15).ok().and_then(|at| COLOUR_DOWN.get(at)).copied();
    [x, y.wrapping_shr(4).wrapping_mul(8).wrapping_add(more.unwrap_or(0))]
}

/// The motions of a macroblock to one of the pictures it is made of: of the left and the right above, and of the left and the right below;
/// or of the first field and of the second.
fn laid(own: &Own, is_both: bool, list: usize) -> [[i16; 2]; 4] {
    if !is_both {
        return own.motions;
    }
    let [a, b, c, d] = own.motions;
    let (first, second) = if list == 0 { (a, b) } else { (c, d) };
    [first, first, second, second]
}

/// The mean of two (§10.7.3.5.5).
fn mean([a, b]: [i16; 2], [c, d]: [i16; 2]) -> [i16; 2] {
    let own =
        |a: i16, b: i16| low(i32::from(a).wrapping_add(b.into()).wrapping_add(1).wrapping_shr(1));
    [own(a, c), own(b, d)]
}

/// What is expected of up to three others (§10.7.3.5.6, §10.7.3.5.7).
fn expected(all: [Option<[i16; 2]>; 3], by_field: bool) -> [i32; 2] {
    let mut there = all.into_iter().flatten();
    let (first, second, third) = (there.next(), there.next(), there.next());
    let (Some(one), Some(two)) = (first, second) else {
        return first.unwrap_or_default().map(i32::from);
    };
    let middle = middle_of(one, two, third.unwrap_or_default());
    // (Of a motion of whole lines the lowest bit says whether it goes to the other field.)
    let is_other = |own: [i16; 2]| own[1] & 4 != 0;
    let alike = is_other(one) == is_other(two);
    let own = match third.map(is_other) {
        _ if !by_field => middle, // The first of those that are more, or what is in the middle if they are all of one kind.
        Some(own) if own == is_other(one) => {
            if alike {
                middle
            } else {
                one
            }
        }
        Some(_) => {
            if alike {
                one
            } else {
                two
            }
        } // The first that stays in its field, if any does.
        None => {
            if is_other(one) && !alike {
                two
            } else {
                one
            }
        }
    };
    own.map(i32::from)
}

/// Which macroblocks around one there are: at its left, above, and beside that; and whether the last is at the right.
struct Near {
    left: Option<Own>,
    above: Option<Own>,
    beside: Option<Own>,
    is_right: bool,
}

impl Reader<'_, '_> {
    /// One of a picture that is made of others.
    pub(crate) fn mixed(&mut self, at: At, index: usize, own: &mut Own) -> Result<(), Error> {
        let head = self.task.head;
        let is_skipped = head.skipped.of(index, &mut self.bits);
        let mut mode = 2 << 3;
        if !is_skipped {
            let books = if self.task.told.mode.has_four { &MIXED_FOUR } else { &MIXED_ONE };
            let book = books.get(head.kinds).ok_or(DAMAGED)?;
            mode = book.read(&mut self.bits).ok_or(DAMAGED)?;
        }
        own.form = match mode & 7 {
            0 => Form::One,
            1 => Form::Fields,
            2 => Form::Four,
            3 => Form::Halves,
            _ => {
                own.alone = 0b11_1111;
                own.by_lines = self.bits.flag();
                if self.bits.flag() {
                    own.coded = self.pattern_lines()?;
                }
                let is_expected = self.bits.flag();
                own.scale = self.scale(at)?;
                return self.all(at, own, is_expected, None);
            }
        };
        let has_numbers = mode & 16 == 0;
        own.by_lines = if has_numbers { mode & 8 != 0 } else { own.form.is_by_field() };
        let is_apart = mode & 32 != 0;
        if self.task.told.kind == Kind::Both {
            self.mixed_between((at, index), own, is_skipped, (has_numbers, is_apart))?;
        } else {
            self.mixed_moved(at, own, (has_numbers, is_apart))?;
        }
        if own.coded == 0 {
            return Ok(());
        }
        own.scale = self.scale(at)?;
        let cut = self.cut()?;
        self.all(at, own, false, cut)
    }

    /// Which blocks have numbers: the first the lowest bit.
    pub(crate) fn pattern_lines(&mut self) -> Result<u8, Error> {
        let book = PATTERNS_LINES.get(self.task.head.patterns).ok_or(DAMAGED)?;
        let own = book.read(&mut self.bits).ok_or(DAMAGED)?;
        Ok(own.reverse_bits().wrapping_shr(2))
    }

    /// How far a motion is from what is expected (figures 113 and 114); and whether it is to that of two fields that is less expected.
    pub(crate) fn apart_lines(&mut self, is_both: bool) -> Result<([i32; 2], bool), Error> {
        let table = self.task.head.motions;
        let books = if is_both { MOTIONS_BOTH.get(table) } else { MOTIONS_ONE.get(table) };
        let own = books.ok_or(DAMAGED)?.read(&mut self.bits).ok_or(DAMAGED)?;
        let [long, high] = self.task.told.reach.bits;
        if own == if is_both { 125 } else { 71 } {
            let (x, y) = (self.bits.number(long), self.bits.number(high));
            if !is_both {
                return Ok(([x, y], false));
            }
            let other = y & 1;
            return Ok(([x, y.wrapping_add(other).wrapping_shr(1)], other == 1));
        }
        let own = own.wrapping_add(1);
        let (across, down) = (u32::from(own % 9), u32::from(own / 9));
        let (down, is_other) =
            if is_both { (down.wrapping_shr(1), down & 1 == 1) } else { (down, false) };
        let mut by = [0; 2];
        for ((to, kind), is_far) in by.iter_mut().zip([across, down]).zip(self.task.told.far) {
            if kind == 0 {
                continue;
            }
            let least = 1i32.wrapping_shl(kind.wrapping_sub(1));
            let least = if is_far { least.wrapping_mul(2).wrapping_sub(1) } else { least };
            let own = self.bits.number(kind.wrapping_add(is_far.into()));
            let size = own.wrapping_shr(1).wrapping_add(least);
            *to = if own & 1 == 1 { size.wrapping_neg() } else { size };
        }
        Ok((by, is_other))
    }

    fn near_mixed(&self, (x, y): At) -> Near {
        let get = |at: At| Some(self.state.own(at)).filter(|own| own.alone == 0);
        let up = y.checked_sub(1).filter(|own| *own >= self.first);
        let right = x.saturating_add(1);
        let is_right = right < self.state.shape.across;
        let beside = if is_right { Some(right) } else { x.checked_sub(1) };
        Near {
            left: x.checked_sub(1).and_then(|x| get((x, y))),
            above: up.and_then(|y| get((x, y))),
            beside: up.zip(beside).and_then(|(y, x)| get((x, y))),
            is_right,
        }
    }

    /// The motion that is expected of a macroblock, or of a part of it (figures 134 to 144): that at the left or right, above or below; or in
    /// the first field or the second.
    fn likely_mixed(&self, near: &Near, now: &Own, (list, block): (usize, usize)) -> [i32; 2] {
        let is_both = self.task.told.kind == Kind::Both;
        let by_field = now.form.is_by_field();
        let (row, column) = (block.wrapping_shr(1), block & 1);
        let pick = |own: &Option<Own>, of: usize, column: usize| {
            let own = own.as_ref()?;
            let all = laid(own, is_both, list);
            let get = |row: usize| all.get(row.wrapping_mul(2).wrapping_add(column)).copied();
            match (own.form.is_by_field(), by_field) {
                (true, true) => get(row),
                (true, false) => Some(mean(get(0)?, get(1)?)),
                (false, _) => get(of),
            }
        };
        let above = pick(&near.above, 1, column);
        let beside = pick(&near.beside, 1, usize::from(!near.is_right));
        let [first, second, third, _] = now.motions.map(Some);
        let all = match (block, now.form) {
            (1, _) => [first, above, beside],
            (3, Form::Halves) => [third, above, beside],
            (3, _) => [third, first, second],
            (2, Form::Four) => [pick(&near.left, 1, 1), first, second],
            _ => [pick(&near.left, row, 1), above, beside],
        };
        expected(all, by_field)
    }

    fn mixed_moved(
        &mut self,
        at: At,
        own: &mut Own,
        (has_numbers, is_apart): (bool, bool),
    ) -> Result<(), Error> {
        if has_numbers {
            own.coded = self.pattern_lines()?;
        }
        let head = self.task.head;
        // Those that differ from what is expected, the first the highest of 4 bits.
        let mut differ = match own.form {
            Form::One => u8::from(is_apart).wrapping_shl(3),
            Form::Fields => {
                let book = TWOS.get(head.twos).ok_or(DAMAGED)?;
                let own = book.read(&mut self.bits).ok_or(DAMAGED)?;
                (own & 2).wrapping_shl(2) | (own & 1).wrapping_shl(1)
            }
            Form::Four | Form::Halves => {
                let book = FOURS.get(head.fours).ok_or(DAMAGED)?;
                book.read(&mut self.bits).ok_or(DAMAGED)?
            }
        };
        let near = self.near_mixed(at);
        let (count, step) = match own.form {
            Form::One => (1, 4),
            Form::Fields => (4, 2),
            Form::Four | Form::Halves => (4, 1usize),
        };
        for block in 0..4usize {
            let is_apart = differ & 8 != 0;
            differ = differ.wrapping_shl(1);
            if block >= count || block & step.wrapping_sub(1) != 0 {
                continue;
            }
            let by = if is_apart { self.apart_lines(false)?.0 } else { [0; 2] };
            let motion = self.sum(self.likely_mixed(&near, own, (0, block)), by);
            // (It is that of all after it, until another is.)
            for to in own.motions.iter_mut().skip(block).take(step) {
                *to = motion;
            }
        }
        self.make_mixed(at, own, (0, false), [true; 2]);
        Ok(())
    }

    /// One of a picture between two others (§10.8).
    fn mixed_between(
        &mut self,
        (at, index): (At, usize),
        own: &mut Own,
        is_skipped: bool,
        (has_numbers, is_apart): (bool, bool),
    ) -> Result<(), Error> {
        let head = self.task.head;
        let by_field = own.form == Form::Fields;
        let is_direct = head.direct.of(index, &mut self.bits);
        let (mut uses, mut turns) = ([true; 2], false);
        if !is_direct {
            uses = self.uses();
            turns = by_field && uses != [true; 2] && !is_skipped && self.bits.flag();
        }
        let is_both = uses == [true; 2];
        if has_numbers {
            own.coded = self.pattern_lines()?;
        }
        if is_direct {
            own.motions = self.direct_mixed(index, by_field);
            self.make_mixed(at, own, (0, false), [true; 2]);
            self.make_mixed(at, own, (1, true), [true; 2]);
            return Ok(());
        }
        // Whether the motions differ from what is expected: of the first field that to the past and that to the next, and of the second.
        let differ = match (by_field, is_both) {
            (true, true) => {
                let book = FOURS.get(head.fours).ok_or(DAMAGED)?;
                book.read(&mut self.bits).ok_or(DAMAGED)?
            }
            (false, false) => {
                if is_apart {
                    0b1100
                } else {
                    0
                }
            }
            _ if is_skipped => 0,
            (by_field, _) => {
                let book = TWOS.get(head.twos).ok_or(DAMAGED)?;
                let own = book.read(&mut self.bits).ok_or(DAMAGED)?;
                let first = (own & 2).wrapping_mul(4) | (own & 1).wrapping_mul(4);
                if by_field { (own & 2).wrapping_mul(6) | (own & 1).wrapping_mul(3) } else { first }
            }
        };
        let near = self.near_mixed(at);
        let [past, next] = uses;
        let fields = if by_field { 2 } else { 1usize };
        let mut all = [[[0i16; 2]; 2]; 2];
        for field in 0..fields {
            // (Which of the two this field is made of, if it is of one.)
            let is_turned = turns && field == 1;
            for (list, is_used) in
                [(0usize, past != is_turned || is_both), (1, next != is_turned || is_both)]
            {
                let block = field.wrapping_mul(2);
                let expected = self.likely_as(&near, own, (list, block), is_used);
                let mut motion = expected.map(low);
                if is_used {
                    let bit = 8u8.wrapping_shr(
                        u32::from(field == 1).wrapping_mul(2).wrapping_add(u32::from(list == 1)),
                    );
                    let by = if differ & bit != 0 { self.apart_lines(false)?.0 } else { [0; 2] };
                    motion = self.sum(expected, by);
                }
                if let Some(to) = all.get_mut(list).and_then(|own| own.get_mut(field)) {
                    *to = motion;
                }
            }
        }
        let [[a, mut b], [c, mut d]] = all;
        let (mut a, mut c) = (a, c);
        if !by_field {
            (b, d) = (a, c);
        }
        if turns {
            // (Each of the two pictures has one motion: of the field that is made of it.)
            if past { (b, c) = (a, d) } else { (a, d) = (b, c) }
        }
        own.motions = [a, b, c, d];
        let mut mix = false;
        for (list, is_used) in [(0usize, past), (1, next)] {
            let fields = if turns { [is_used, !is_used] } else { [is_used; 2] };
            if fields != [false; 2] {
                self.make_mixed(at, own, (list, mix), fields);
                mix = is_both;
            }
        }
        Ok(())
    }

    /// What is expected of a motion; of one that is not used, as if it were of a field (§10.8.6.7.1).
    fn likely_as(&self, near: &Near, now: &Own, of: (usize, usize), is_used: bool) -> [i32; 2] {
        if is_used {
            return self.likely_mixed(near, now, of);
        }
        let now = Own { form: Form::Fields, ..*now };
        self.likely_mixed(near, &now, of)
    }

    /// The motions of one that has those of the picture after it, each a part of it (figure 150).
    fn direct_mixed(&self, index: usize, by_field: bool) -> [[i16; 2]; 4] {
        let next = self.task.next.and_then(|own| own.pairs.get(index)).copied();
        let [first, second] = next.unwrap_or_default();
        let second = if by_field { second } else { first };
        let way = self.task.told.way;
        let part = |own: [i16; 2], way: i32| {
            own.map(|own| low(i32::from(own).wrapping_mul(way).wrapping_add(128).wrapping_shr(8)))
        };
        let back = way.wrapping_sub(256);
        [part(first, way), part(second, way), part(first, back), part(second, back)]
    }

    /// Makes a macroblock of another picture, or those of its fields that are said (§10.7.4.1).
    fn make_mixed(&mut self, at: At, own: &Own, (list, mix): (usize, bool), fields: [bool; 2]) {
        let all = laid(own, self.task.told.kind == Kind::Both, list);
        let source = Source { is_next: list == 1, is_other: false, mix };
        match own.form {
            Form::One => {
                let [motion, ..] = all;
                self.predict(at, Which::All, motion, source);
                let motion = halved(motion);
                // (Quarters of samples count here whatever the film says of them, as at figure 148. `FFmpeg` has them in the first of two motions only.)
                let motion =
                    if mix && !crate::is_strict() { self.rounded(motion, mix, 0) } else { motion };
                for block in 4..6 {
                    self.predict(at, Which::Block(block), motion, source);
                }
            }
            Form::Four => {
                for (motion, block) in all.into_iter().zip(0..usize::MAX) {
                    self.predict(at, Which::Block(block), motion, source);
                    let first = ((block & 1).wrapping_mul(4), (block >> 1).wrapping_mul(4));
                    for plane in 1..3 {
                        let part = Part { plane, first, wide: 4, by_field: false };
                        self.part(at, part, halved(motion), source);
                    }
                }
            }
            Form::Fields | Form::Halves => {
                let is_whole = own.form == Form::Fields;
                for (motion, block) in all.into_iter().zip(0..usize::MAX) {
                    let (field, column) = (block >> 1, block & 1);
                    if (is_whole && column == 1) || fields.get(field) != Some(&true) {
                        continue;
                    }
                    for plane in 0..3 {
                        let wide = if plane == 0 { 8 } else { 4usize };
                        let first = (column.wrapping_mul(wide), field);
                        let wide = if is_whole { wide.wrapping_mul(2) } else { wide };
                        let motion = if plane == 0 { motion } else { halved_by_field(motion) };
                        let part = Part { plane, first, wide, by_field: true };
                        self.part(at, part, motion, source);
                    }
                }
            }
        }
    }

    /// Makes a part of a macroblock in one plane.
    fn part(&mut self, (x, y): At, part: Part, [mx, my]: [i16; 2], source: Source) {
        let Part { plane, first, wide, by_field } = part;

        let size = Shape::block(plane);
        let whole = |at: usize, first: usize| {
            i32::try_from(at.saturating_mul(size).saturating_add(first)).unwrap_or(0)
        };
        let (mx, my) = (i32::from(mx), i32::from(my));
        let x4 = whole(x, first.0).wrapping_mul(4).wrapping_add(mx);
        let line = whole(y, first.1).wrapping_add(my.wrapping_shr(2));
        // (Which field that line is of is that of all.)
        let field = by_field.then_some(line & 1 == 1);
        let line = if by_field { line.wrapping_shr(1) } else { line };
        let lines = if by_field { size.wrapping_shr(1) } else { wide };
        let place = Place { x: x4, y: line.wrapping_mul(4).wrapping_add(my & 3), lines };
        let Some(view) = self.sight(source, plane) else { return };
        let view = view.of(field);
        let put = Put { less: self.task.told.rounds.into(), mix: source.mix };
        let (to, step) = self.frame.at(plane, (x, y));
        let start = first.1.saturating_mul(step).saturating_add(first.0);
        let to = to.get_mut(start..).unwrap_or_default();
        let step = if by_field { step.saturating_mul(2) } else { step };
        match (plane, wide) {
            (0, 16) => fine::<16, 19>(view, place, to, step, put),
            (0, _) => fine::<8, 11>(view, place, to, step, put),
            (_, 8) => plain::<8>(view, place, to, step, put),
            _ => plain::<4>(view, place, to, step, put),
        }
    }
}

/// A part of a macroblock: from which sample and line on, and how wide.
#[derive(Clone, Copy)]
struct Part {
    plane: usize,
    first: (usize, usize),
    wide: usize,
    by_field: bool,
}

/// Makes the steps smaller between blocks, always among the lines of one field (§10.10.4).
pub(crate) fn edges(state: &State, frame: &mut Frame, scale: i32) {
    let Shape { across, down, .. } = state.shape;
    for plane in 0..3 {
        let (step, _) = state.shape.plane(plane);
        let size = Shape::block(plane);
        let Some(data) = frame.planes.get_mut(plane) else { return };
        let at = |x: usize, y: usize| {
            let line = y.saturating_mul(size).saturating_mul(step);
            line.saturating_add(x.saturating_mul(size))
        };
        let twice = step.saturating_mul(2);
        for y in 0..down {
            let is_first = y == 0 || state.is_start(y);
            let is_last = y.saturating_add(1) >= down || state.is_start(y.saturating_add(1));
            for x in 0..across {
                let own = state.own((x, y));
                for column in 0..size.wrapping_shr(3) {
                    let start = at(x, y).saturating_add(column.wrapping_mul(8));
                    // Eight samples of a line, and those of the line of the same field before it.
                    let mut line = |line: usize| {
                        let first = start.saturating_add(line.saturating_mul(step));
                        for half in [0, 4] {
                            filter(data, first.saturating_add(half), (1, twice), scale);
                        }
                    };
                    let blocks = if plane == 0 {
                        [column, column.wrapping_add(2)]
                    } else {
                        [plane.wrapping_add(3); 2]
                    };
                    let [upper, lower] = blocks.map(|own_block| own.is_cut(own_block, Cut::Halves));
                    if plane > 0 {
                        if upper && !is_first && !is_last {
                            line(4);
                            line(5);
                        }
                    } else if own.by_lines {
                        if upper {
                            line(8);
                        }
                        if lower {
                            line(9);
                        }
                    } else {
                        if upper && !is_first {
                            line(4);
                            line(5);
                        }
                        line(8);
                        line(9);
                        if lower && !is_last {
                            line(12);
                            line(13);
                        }
                    }
                    if !is_last {
                        line(size);
                        line(size.wrapping_add(1));
                    }
                }
            }
        }
        for y in 0..down {
            for x in 0..across {
                let own = state.own((x, y));
                let start = at(x, y);
                for (block, column) in [(0usize, 4usize), (0, 8), (1, 12), (1, 16)] {
                    let is_inside = column & 7 != 0;
                    if (plane > 0 && block == 1)
                        || (column == size && x.saturating_add(1) >= across)
                    {
                        continue;
                    }
                    // Four lines of one field at a time: the first line of each, and of which half of the macroblock it is.
                    for (first, half) in [(0usize, 0usize), (1, 0), (8, 1), (9, 1)] {
                        if first >= size {
                            continue;
                        }
                        let row = if own.by_lines { first & 1 } else { half };
                        let block = if plane > 0 {
                            plane.wrapping_add(3)
                        } else {
                            row.wrapping_mul(2).wrapping_add(block)
                        };
                        if is_inside && !own.is_cut(block, Cut::Columns) {
                            continue;
                        }
                        let first =
                            start.saturating_add(first.wrapping_mul(step)).saturating_add(column);
                        filter(data, first, (twice, 1), scale);
                    }
                }
            }
        }
    }
}

impl Own {
    /// Whether a block is cut one way.
    fn is_cut(&self, block: usize, cut: Cut) -> bool {
        self.coded & !self.alone & bit(block) != 0
            && self.cuts.get(block).is_some_and(|own| *own == cut || *own == Cut::Quarters)
    }
}
