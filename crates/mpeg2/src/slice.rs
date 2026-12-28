//! The macroblocks of a slice, each read and made at once (§6.2.4 to §6.2.6, §7).

use crate::Chroma;
use crate::bits::Bits;
use crate::frame::{GREY, Others, Shape};
use crate::header::{Head, Kind, Lines};
use crate::motion::{Place, fetch};
use crate::tables::{
    ADDRESSES, BACKWARD, Code, END, ESCAPE, FAR, FORWARD, INTRA, KINDS, MOTIONS, PATTERN,
    PATTERN_CODES, QUANT, SCALES, SIZES_CHROMA, SIZES_LUMA, STEPS_ZERO, Steps,
};
use paranoid_dct as transform;
use std::sync::atomic::{AtomicBool, Ordering};

/// A slice that cannot be read to its end.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Broken;

/// What is the same for all slices of a picture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Task<'a> {
    pub(crate) head: &'a Head,
    pub(crate) shape: Shape,
    pub(crate) is_two: bool,
    pub(crate) is_tall: bool,
    /// Those of the sequence, in the order in which a block's numbers come.
    pub(crate) weights: &'a [[u16; 64]; 4],
    pub(crate) scan: &'a [u8; 64],
    /// The codes of blocks that are made of nothing else.
    pub(crate) steps: &'a Steps,
    pub(crate) others: Others<'a>,
    pub(crate) stop: &'a AtomicBool,
}

/// Some rows of a picture while it is made.
#[derive(Debug)]
pub(crate) struct Band<'a> {
    pub(crate) planes: [&'a mut [u8]; 3],
    /// Which macroblocks are done.
    pub(crate) done: &'a mut [bool],
    /// Its first row, and how many there are.
    pub(crate) first: usize,
    pub(crate) rows: usize,
    /// Something was made of a picture that was not given.
    pub(crate) lacks: bool,
    /// A slice could not be read to its end.
    pub(crate) is_broken: bool,
    /// All of its slices were read.
    pub(crate) is_done: bool,
}

impl Band<'_> {
    pub(crate) fn has(&self, row: usize) -> bool {
        row.checked_sub(self.first).is_some_and(|row| row < self.rows)
    }
}

/// How the motions of a macroblock are to be understood.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Way {
    /// One for all of it.
    Whole,
    /// One for each of its fields; or, in a field, for its upper and its lower half.
    Halves,
    /// One for both fields, and another made of it (dual prime).
    Dual,
}

/// The motions of a macroblock.
#[derive(Clone, Copy, Debug)]
struct Moves {
    way: Way,
    /// Whether it has any, forward and backward.
    has: [bool; 2],
    /// Those of the first half and those of the second; each forward and backward, across and down.
    vectors: [[[i32; 2]; 2]; 2],
    /// Which field each is taken from.
    fields: [[usize; 2]; 2],
    /// What is added to the one that is made of the other.
    more: [i32; 2],
}

/// No motion at all, from the picture before: what a macroblock has of which none is told.
const STILL: Moves = Moves {
    way: Way::Whole,
    has: [true, false],
    vectors: [[[0; 2]; 2]; 2],
    fields: [[0; 2]; 2],
    more: [0; 2],
};

/// What goes from one macroblock to the next.
struct Slice<'a, 'b, 'c> {
    task: &'b Task<'a>,
    band: &'b mut Band<'c>,
    bits: Bits<'a>,
    /// The scale of the numbers.
    scale: i32,
    /// The last first number of a block, of brightness and of each colour.
    firsts: [i32; 3],
    /// The last motions, as they are kept for the next.
    last: [[[i32; 2]; 2]; 2],
    /// Which ways the last macroblock had motions.
    had: [bool; 2],
}

fn code(table: &[Code], next: u32, bits: u32) -> Result<Code, Broken> {
    let at = usize::try_from(next.wrapping_shr(32u32.wrapping_sub(bits))).unwrap_or(0);
    table.get(at).copied().filter(|own| own.long > 0).ok_or(Broken)
}

impl<'a> Task<'a> {
    /// Reads a slice, from after its start code (and after what more of its row there is).
    pub(crate) fn slice(
        &self,
        band: &mut Band<'_>,
        row: usize,
        data: &'a [u8],
    ) -> Result<(), Broken> {
        let mut own = Slice {
            task: self,
            band,
            bits: Bits::new(data),
            scale: 0,
            firsts: [0; 3],
            last: [[[0; 2]; 2]; 2],
            had: [false; 2],
        };
        own.renew();
        if self.is_tall {
            own.bits.skip(3);
        }
        own.read_scale()?;
        // (Nothing here is of use: whether all is made of nothing else, which picture it is of, and what is not known yet.)
        while own.bits.flag() {
            own.bits.skip(8);
        }
        own.blocks(row)
    }
}

impl Slice<'_, '_, '_> {
    /// The first number of a block is told from the middle again.
    fn renew(&mut self) {
        self.firsts = [1i32.wrapping_shl(10u32.wrapping_sub(self.task.head.coarse)); 3];
    }

    fn read_scale(&mut self) -> Result<(), Broken> {
        let own = usize::try_from(self.bits.read(5)).unwrap_or(0);
        let table = SCALES.get(usize::from(self.task.head.other_scales)).ok_or(Broken)?;
        let scale = table.get(own).copied().filter(|own| *own > 0).ok_or(Broken)?;
        self.scale = scale.into();
        Ok(())
    }

    fn blocks(&mut self, row: usize) -> Result<(), Broken> {
        let across = self.task.shape.across;
        let mut at = row.saturating_mul(across);
        // (In MPEG-1 a slice goes on in the next row.)
        let rows = if self.task.is_two { row.saturating_add(1) } else { self.task.shape.down };
        let end = rows.min(self.task.shape.down).saturating_mul(across);
        let mut is_first = true;
        loop {
            let far = self.far()?;
            if is_first {
                at = at.saturating_add(far);
            } else {
                for _ in 0..far {
                    self.one(at, end, Self::skipped)?;
                    at = at.saturating_add(1);
                }
            }
            self.one(at, end, Self::macroblock)?;
            at = at.saturating_add(1);
            is_first = false;
            // A start code comes, or there is no more.
            if self.bits.next().wrapping_shr(9) == 0 {
                return if self.bits.is_over() { Err(Broken) } else { Ok(()) };
            }
        }
    }

    /// How many macroblocks are left out before the next.
    fn far(&mut self) -> Result<usize, Broken> {
        /// What only fills a slice up, in MPEG-1: 11 bits.
        const FILLING: u32 = 0b1111;
        let mut far = 0usize;
        loop {
            let next = self.bits.next();
            if next.wrapping_shr(21) == FILLING && !self.task.is_two {
                self.bits.skip(11);
                continue;
            }
            let own = code(&ADDRESSES, next, 11)?;
            self.bits.skip(own.long.into());
            if own.value != FAR {
                return Ok(far.saturating_add(own.value.saturating_sub(1).into()));
            }
            far = far.saturating_add(33);
        }
    }

    /// One macroblock, if it is not done already: so none costs more than once, whatever slices there are.
    #[inline]
    fn one(
        &mut self,
        at: usize,
        end: usize,
        make: impl FnOnce(&mut Self, (usize, usize)) -> Result<(), Broken>,
    ) -> Result<(), Broken> {
        let across = self.task.shape.across;
        if at >= end || self.task.stop.load(Ordering::Relaxed) {
            return Err(Broken);
        }
        let place = at.checked_sub(self.band.first.saturating_mul(across)).ok_or(Broken)?;
        let slot = self.band.done.get_mut(place).filter(|own| !**own).ok_or(Broken)?;
        *slot = true;
        let (x, y) = (place.checked_rem(across), place.checked_div(across));
        let own = make(self, (x.ok_or(Broken)?, y.ok_or(Broken)?));
        if own.is_err() {
            // (Something is put there later.)
            if let Some(slot) = self.band.done.get_mut(place) {
                *slot = false;
            }
        }
        own
    }

    /// A macroblock of which nothing is said (§7.6.6).
    fn skipped(&mut self, place: (usize, usize)) -> Result<(), Broken> {
        self.renew();
        let own = self.task.head.lines.first().unwrap_or(0);
        let still = Moves { fields: [[own; 2]; 2], ..STILL };
        match self.task.head.kind {
            Kind::Forward => {
                self.last = STILL.vectors;
                self.predict(place, &still)
            }
            Kind::Both if self.had != [false; 2] => {
                self.predict(place, &Moves { has: self.had, vectors: self.last, ..still })
            }
            Kind::Both | Kind::Intra | Kind::Rough => Err(Broken),
        }
    }

    fn macroblock(&mut self, place: (usize, usize)) -> Result<(), Broken> {
        let head = self.task.head;
        let table = match head.kind {
            Kind::Intra | Kind::Rough => 0,
            Kind::Forward => 1,
            Kind::Both => 2,
        };
        let own = code(KINDS.get(table).ok_or(Broken)?, self.bits.next(), 6)?;
        self.bits.skip(own.long.into());
        let is = |what: u8| own.value & what != 0;
        let is_frame = head.lines == Lines::All;
        let has = [is(FORWARD), is(BACKWARD)];
        let mut way = Way::Whole;
        if has != [false; 2] && !(is_frame && head.no_fields) {
            way = match (self.bits.read(2), is_frame) {
                (1, true) | (2, false) => Way::Halves,
                (2, true) | (1, false) => Way::Whole,
                (3, _) => Way::Dual,
                _ => return Err(Broken),
            };
        }
        // (Only where all is made of earlier pictures.)
        if way == Way::Dual && head.kind != Kind::Forward {
            return Err(Broken);
        }
        let by_field = is_frame && !head.no_fields && is(INTRA | PATTERN) && self.bits.flag();
        if is(QUANT) {
            self.read_scale()?;
        }
        if is(INTRA) {
            if head.spare_motion {
                self.moves(Way::Whole, [true, false])?;
                self.bits.skip(1);
            } else {
                self.last = STILL.vectors;
            }
            self.had = [false; 2];
            // (All bits, however many blocks there are.)
            return self.numbers::<true>(place, u32::MAX, by_field);
        }
        self.renew();
        if has == [false; 2] {
            self.last = STILL.vectors;
            let own = head.lines.first().unwrap_or(0);
            self.predict(place, &Moves { fields: [[own; 2]; 2], ..STILL })?;
        } else {
            let moves = self.moves(way, has)?;
            self.had = has;
            self.predict(place, &moves)?;
        }
        if is(PATTERN) {
            let own = code(&PATTERN_CODES, self.bits.next(), 9)?;
            self.bits.skip(own.long.into());
            // A bit for each of 12 blocks, the first the highest.
            let more = match self.task.shape.chroma {
                Chroma::Quarter => 0,
                Chroma::Half => self.bits.read(2).wrapping_shl(4),
                Chroma::Full => self.bits.read(6),
            };
            let which = u32::from(own.value).wrapping_shl(6) | more;
            self.numbers::<false>(place, which, by_field)?;
        }
        Ok(())
    }

    /// The motions of a macroblock (§6.2.5.2, §7.6.3).
    fn moves(&mut self, way: Way, has: [bool; 2]) -> Result<Moves, Broken> {
        let is_frame = self.task.head.lines == Lines::All;
        let mut own = Moves { way, has, ..STILL };
        let halves = if way == Way::Halves { 2 } else { 1 };
        for (dir, _) in (0..usize::MAX).zip(has).filter(|own| own.1) {
            for half in 0..halves {
                // (Where all of a frame has one motion, or two are made of one, no field is chosen.)
                if way == Way::Halves || (way == Way::Whole && !is_frame) {
                    let field = usize::from(self.bits.flag());
                    *own.fields.get_mut(half).and_then(|own| own.get_mut(dir)).ok_or(Broken)? =
                        field;
                }
                let vector = self.vector(half, dir, way, &mut own.more)?;
                *own.vectors.get_mut(half).and_then(|own| own.get_mut(dir)).ok_or(Broken)? = vector;
            }
            if halves == 1 {
                let [first, second] = &mut self.last;
                if let (Some(from), Some(to)) = (first.get(dir), second.get_mut(dir)) {
                    *to = *from;
                }
            }
        }
        Ok(own)
    }

    /// One motion, across and down.
    fn vector(
        &mut self,
        half: usize,
        dir: usize,
        way: Way,
        more: &mut [i32; 2],
    ) -> Result<[i32; 2], Broken> {
        // (Motions of fields, in a frame, are half as large, but kept as those of frames are.)
        let is_half = self.task.head.lines == Lines::All && way != Way::Whole;
        let reach = *self.task.head.reach.get(dir).ok_or(Broken)?;
        let last = self.last.get_mut(half).and_then(|own| own.get_mut(dir)).ok_or(Broken)?;
        let mut out = [0; 2];
        for ((((out, last), reach), more), is_down) in
            out.iter_mut().zip(last).zip(reach).zip(more).zip([false, true])
        {
            if !(1..=9).contains(&reach) {
                return Err(Broken);
            }
            let bits = u32::from(reach).wrapping_sub(1);
            let own = code(&MOTIONS, self.bits.next(), 10)?;
            self.bits.skip(own.long.into());
            let mut change = i32::from(own.value);
            if change != 0 {
                let is_less = self.bits.flag();
                if bits > 0 {
                    let rest = i32::try_from(self.bits.read(bits)).unwrap_or(0);
                    change = change
                        .wrapping_sub(1)
                        .wrapping_shl(bits)
                        .wrapping_add(rest)
                        .wrapping_add(1);
                }
                if is_less {
                    change = change.wrapping_neg();
                }
            }
            let halve = u32::from(is_half && is_down);
            // It goes round: from -16 to 16, times 2 to the number of bits.
            let most = 16i32.wrapping_shl(bits);
            let mut v = last.wrapping_shr(halve).wrapping_add(change);
            if v < most.wrapping_neg() {
                v = v.wrapping_add(most.wrapping_mul(2));
            } else if v >= most {
                v = v.wrapping_sub(most.wrapping_mul(2));
            }
            *last = v.wrapping_shl(halve);
            *out = v;
            if way == Way::Dual {
                // (Table B.11: 0, 10 and 11.)
                *more = 0;
                if self.bits.flag() {
                    *more = if self.bits.flag() { -1 } else { 1 };
                }
            }
        }
        Ok(out)
    }

    /// Makes a macroblock of other pictures.
    fn predict(&mut self, place: (usize, usize), moves: &Moves) -> Result<(), Broken> {
        let head = self.task.head;
        let own = head.lines.first();
        let mut mix = false;
        let vector = |half: usize, dir: usize| {
            let own = moves.vectors.get(half).and_then(|own| own.get(dir)).ok_or(Broken)?;
            let doubled = head.whole.get(dir).copied().unwrap_or(false);
            Ok(own.map(|v| v.wrapping_shl(doubled.into())))
        };
        let field = |half: usize, dir: usize| {
            moves.fields.get(half).and_then(|own| own.get(dir)).copied().ok_or(Broken)
        };
        for (dir, _) in (0..usize::MAX).zip(moves.has).filter(|own| own.1) {
            match (moves.way, own) {
                (Way::Whole, None) => {
                    let to = To { first: 0, top: 0, step: 1, lines: 16 };
                    self.take(place, (dir, None), vector(0, dir)?, to, mix);
                }
                (Way::Whole, Some(_)) => {
                    let to = To { first: 0, top: 0, step: 1, lines: 16 };
                    self.take(place, (dir, Some(field(0, dir)?)), vector(0, dir)?, to, mix);
                }
                (Way::Halves, None) => {
                    for half in 0..2 {
                        let to = To { first: half, top: 0, step: 2, lines: 8 };
                        let from = (dir, Some(field(half, dir)?));
                        self.take(place, from, vector(half, dir)?, to, mix);
                    }
                }
                (Way::Halves, Some(_)) => {
                    for half in 0..2usize {
                        let top = half.wrapping_mul(8);
                        let to = To { first: 0, top, step: 1, lines: 8 };
                        let from = (dir, Some(field(half, dir)?));
                        self.take(place, from, vector(half, dir)?, to, mix);
                    }
                }
                (Way::Dual, None) => {
                    let v = vector(0, 0)?;
                    for half in 0..2usize {
                        let to = To { first: half, top: 0, step: 2, lines: 8 };
                        self.take(place, (0, Some(half)), v, to, false);
                        // How far apart in time the two fields are: that of the other kind may be before the last.
                        let far = if (half == 0) == head.motion.top_first { 1 } else { 3 };
                        let v = other(v, far, half, moves.more);
                        self.take(place, (0, Some(half ^ 1)), v, to, true);
                    }
                }
                (Way::Dual, Some(own)) => {
                    let v = vector(0, 0)?;
                    let to = To { first: 0, top: 0, step: 1, lines: 16 };
                    self.take(place, (0, Some(own)), v, to, false);
                    let v = other(v, 1, own, moves.more);
                    self.take(place, (0, Some(own ^ 1)), v, to, true);
                }
            }
            mix = true;
        }
        Ok(())
    }

    /// Some lines of a macroblock, out of an earlier picture or a later one, or a field of it.
    #[inline]
    fn take(
        &mut self,
        (x, y): (usize, usize),
        (dir, field): (usize, Option<usize>),
        vector: [i32; 2],
        to: To,
        mix: bool,
    ) {
        let task = self.task;
        let others = task.others;
        let from = if dir == 0 { others.past } else { others.next };
        // The second field of a frame can be made of the first (§7.6.2.1).
        let own = others
            .first
            .filter(|_| task.head.kind == Kind::Forward && field != task.head.lines.first());
        let number = |v: usize| i32::try_from(v).unwrap_or(0);
        // (In a frame, fields have half of its lines.)
        let row = self.band.first.saturating_add(y).saturating_mul(16);
        let row = if task.head.lines == Lines::All && field.is_some() {
            row.wrapping_shr(1)
        } else {
            row
        };
        let [vx, vy] = vector;
        for (plane, which) in self.band.planes.iter_mut().zip(0..usize::MAX) {
            let (wide, high) = task.shape.block(which);
            // (Whether there are half as many samples across, and down.)
            let (few, short) = (wide == 8, high == 8);
            let step = task.shape.plane(which).0;
            let halve = |v: usize| v.wrapping_shr(short.into());
            let line =
                y.saturating_mul(high).saturating_add(halve(to.top)).saturating_add(to.first);
            let start = line.saturating_mul(step).saturating_add(x.saturating_mul(wide));
            let Some(out) = plane.get_mut(start..) else { continue };
            let lines = halve(to.lines);
            let view = match own {
                Some(own) => own.view(which, None),
                None => from.and_then(|own| own.view(which, field)),
            };
            let Some(view) = view else {
                self.band.lacks = true;
                for line in out.chunks_mut(step.saturating_mul(to.step).max(1)).take(lines) {
                    line.get_mut(..wide).unwrap_or_default().fill(GREY);
                }
                continue;
            };
            // (Halves are cut off towards 0.)
            let own = |v: i32, is: bool| if is { v.wrapping_div(2) } else { v };
            let top = halve(row.saturating_add(to.top));
            let place = Place {
                x: number(x.saturating_mul(wide)).wrapping_mul(2).wrapping_add(own(vx, few)),
                y: number(top).wrapping_mul(2).wrapping_add(own(vy, short)),
                lines,
            };
            let step = step.saturating_mul(to.step);
            if few {
                fetch::<8>(view, place, out, step, mix);
            } else {
                fetch::<16>(view, place, out, step, mix);
            }
        }
    }

    /// The numbers of those blocks that have any, put or added where they belong.
    fn numbers<const ALONE: bool>(
        &mut self,
        (x, y): (usize, usize),
        which: u32,
        by_field: bool,
    ) -> Result<(), Broken> {
        let count = match self.task.shape.chroma {
            Chroma::Quarter => 6,
            Chroma::Half => 8,
            Chroma::Full => 12u32,
        };
        for i in 0..count {
            if which.wrapping_shr(11u32.wrapping_sub(i)) & 1 == 0 {
                continue;
            }
            let i = usize::try_from(i).unwrap_or(0);
            let (plane, right, low) = match i.checked_sub(4) {
                None => (0, i & 1, i.wrapping_shr(1)),
                Some(i) => ((i & 1).wrapping_add(1), i.wrapping_shr(2), i.wrapping_shr(1) & 1),
            };
            let samples = self.block::<ALONE>(plane)?;
            let (wide, high) = self.task.shape.block(plane);
            let step = self.task.shape.plane(plane).0;
            // (Colours of half the height are not divided into fields.)
            let (down, by) =
                if by_field && high == 16 { (low, 2) } else { (low.wrapping_mul(8), 1) };
            let line = y.saturating_mul(high).saturating_add(down);
            let at = x.saturating_mul(wide).saturating_add(right.wrapping_mul(8));
            let start = line.saturating_mul(step).saturating_add(at);
            let to = self
                .band
                .planes
                .get_mut(plane)
                .and_then(|own| own.get_mut(start..))
                .ok_or(Broken)?;
            let step = step.saturating_mul(by);
            if ALONE {
                transform::put(&samples, to, step);
            } else {
                transform::add(&samples, to, step);
            }
        }
        if self.task.head.kind == Kind::Rough && !self.bits.flag() {
            return Err(Broken);
        }
        Ok(())
    }

    /// The samples of a block, out of its numbers (§7.2 to §7.5).
    #[inline]
    fn block<const ALONE: bool>(&mut self, plane: usize) -> Result<[[i16; 8]; 8], Broken> {
        let task = self.task;
        let mut block = [0i16; 64];
        let table = usize::from(!ALONE).wrapping_add(if plane > 0 { 2 } else { 0 });
        let weights = task.weights.get(table).ok_or(Broken)?;
        // Which number is next; whether their sum is odd; and whether there is any but the first.
        let (mut n, mut odd, mut more) = (0usize, 0, false);
        let steps = if ALONE { task.steps } else { &STEPS_ZERO };
        if ALONE {
            let first = self.first(plane)?;
            block[0] = limited(first);
            odd = block[0].into();
            n = 1;
            if task.head.kind == Kind::Rough {
                return Ok(transform::flat(block[0]));
            }
        }
        let mut bits = self.bits;
        if !ALONE && bits.next().wrapping_shr(31) == 1 {
            // (Only here a 1 alone is a number: it cannot be the end.)
            let sign = bits.next().wrapping_shr(30) & 1;
            bits.skip(2);
            let own = self.scaled::<ALONE>(1, weights[0]);
            let own = limited(if sign == 1 { own.wrapping_neg() } else { own });
            block[0] = own;
            odd = own.into();
            n = 1;
        }
        loop {
            let next = bits.next();
            let step = steps.get(next);
            bits.skip(step.long.into());
            n = n.wrapping_add(step.run.into());
            let mut level = i32::from(step.level);
            let mut is_less = next.wrapping_shr(32u32.wrapping_sub(step.long.into())) & 1 == 1;
            if n >= 64 || level == 0 {
                match step.run {
                    END => break,
                    ESCAPE => {}
                    _ => return Err(Broken),
                }
                n = n.wrapping_sub(ESCAPE.into());
                n = n.wrapping_add(usize::try_from(bits.read(6)).unwrap_or(0));
                let own = escaped(&mut bits, task.is_two).ok_or(Broken)?;
                (level, is_less) = (own.wrapping_abs(), own < 0);
            }
            let weight = weights.get(n).copied().ok_or(Broken)?;
            let own = self.scaled::<ALONE>(level, weight);
            let own = limited(if is_less { own.wrapping_neg() } else { own });
            let turn = task.scan.get(n).copied().ok_or(Broken)?;
            if let Some(slot) = block.get_mut(usize::from(turn)) {
                *slot = own;
            }
            odd ^= i32::from(own);
            more |= n > 0;
            n = n.wrapping_add(1);
        }
        self.bits = bits;
        if task.is_two && odd & 1 == 0 {
            // So that no sum of waves comes to lie in the middle between two samples (§7.4.4).
            block[63] ^= 1;
            more = true;
        }
        Ok(if more { transform::samples(&block) } else { transform::flat(block[0]) })
    }

    /// The first number of a block that is made of nothing else (§7.2.1).
    #[inline]
    fn first(&mut self, plane: usize) -> Result<i32, Broken> {
        let next = self.bits.next();
        let own =
            if plane == 0 { code(&SIZES_LUMA, next, 9)? } else { code(&SIZES_CHROMA, next, 10)? };
        self.bits.skip(own.long.into());
        let last = self.firsts.get_mut(plane).ok_or(Broken)?;
        if own.value > 0 {
            let bits = u32::from(own.value);
            let v = i32::try_from(self.bits.read(bits)).unwrap_or(0);
            // The lower half of what the bits can be stands for what is less than 0.
            let half = 1i32.wrapping_shl(bits.wrapping_sub(1));
            let less = if v < half { half.wrapping_mul(2).wrapping_sub(1) } else { 0 };
            *last = last.wrapping_add(v).wrapping_sub(less);
        }
        Ok(last.wrapping_shl(self.task.head.coarse))
    }

    /// A number, without its sign, as large as it is meant (§7.4.2).
    #[inline]
    fn scaled<const ALONE: bool>(&self, level: i32, weight: u16) -> i32 {
        let twice = level.wrapping_mul(2).wrapping_add(i32::from(!ALONE));
        let own = twice.wrapping_mul(self.scale).wrapping_mul(weight.into()).wrapping_shr(5);
        // (In MPEG-1 each is made odd, if it is not 0.)
        if self.task.is_two || own == 0 { own } else { own.wrapping_sub(1) | 1 }
    }
}

/// Lines of a macroblock that are made at once.
#[derive(Clone, Copy, Debug)]
struct To {
    /// Which of its fields, if they are those of one: 0 or 1.
    first: usize,
    /// How many lines they are from its top, as those of brightness are counted.
    top: usize,
    /// How far each is from the next.
    step: usize,
    lines: usize,
}

/// The motion to the field of the other kind, out of that to the one of the same (§7.6.3.6).
fn other([x, y]: [i32; 2], far: i32, field: usize, more: [i32; 2]) -> [i32; 2] {
    // (To the nearest; a half away from 0.)
    let half = |v: i32| {
        let v = v.wrapping_mul(far);
        v.wrapping_add((v > 0).into()).wrapping_shr(1)
    };
    // The lines of one kind are half a line above those of the other.
    let line = if field == 0 { -1 } else { 1 };
    let [mx, my] = more;
    [half(x).wrapping_add(mx), half(y).wrapping_add(line).wrapping_add(my)]
}

/// As much as a number of a block can be (§7.4.3).
#[inline]
fn limited(v: i32) -> i16 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "it has 12 bits")]
    let v = v.clamp(-2048, 2047) as i16;
    v
}

/// A number that has no code of its own; none if it is 0, or what is not allowed.
fn escaped(bits: &mut Bits<'_>, is_two: bool) -> Option<i32> {
    let signed = |v: u32, bits: u32| {
        let left = 32u32.wrapping_sub(bits);
        v.wrapping_shl(left).cast_signed().wrapping_shr(left)
    };
    let own = if is_two {
        signed(bits.read(12), 12)
    } else {
        // (8 bits; those that would be 0 and -128 say that 8 more come.)
        match signed(bits.read(8), 8) {
            0 => i32::try_from(bits.read(8)).unwrap_or(0),
            -128 => i32::try_from(bits.read(8)).unwrap_or(0).wrapping_sub(256),
            own => own,
        }
    };
    (own != 0 && own != -2048).then_some(own)
}
