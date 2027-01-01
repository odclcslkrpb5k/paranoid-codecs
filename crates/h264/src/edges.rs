//! Smooths the edges of the squares that a picture was made of (§8.7).

use crate::bytes;
use crate::frame::{Sample, Shape, Three, each, lay, taken};
use crate::grid::{Block, Layout, Motion, NOBODY, NONE};
use crate::header::{Lines, Smoothing};
use crate::make::{Inner, Spot, colour_quantizer};
use crate::picture::Made;
use crate::rows::{Plane as Of, Strip, Whole};
use crate::split;
use std::ops::Range;

/// By how much two samples on both sides of an edge may differ for it to be smoothed, by the quantizer; and two on one side (Table
/// 8-16).
const ACROSS: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 5, 6, 7, 8, 9, 10, 12, 13, 15, 17, 20,
    22, 25, 28, 32, 36, 40, 45, 50, 56, 63, 71, 80, 90, 101, 113, 127, 144, 162, 182, 203, 226,
    255, 255,
];
const BESIDE: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 6, 6, 7, 7, 8, 8,
    9, 9, 10, 10, 11, 11, 12, 12, 13, 13, 14, 14, 15, 15, 16, 16, 17, 17, 18, 18,
];
/// The most that a sample is changed by, for the strengths 1 to 3 (Table 8-17).
const CHANGE: [[u8; 52]; 3] = [
    [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1,
        1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 4, 5, 6, 6, 7, 8, 9, 10, 11, 13,
    ],
    [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1,
        1, 2, 2, 2, 2, 3, 3, 3, 4, 4, 5, 5, 6, 7, 8, 8, 10, 11, 12, 13, 15, 17,
    ],
    [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2,
        2, 3, 3, 3, 4, 4, 4, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 23, 25,
    ],
];
/// The edge of a macroblock that is made of its own picture.
const STRONGEST: u8 = 4;

/// How the edges of a slice are smoothed.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Way {
    pub(crate) smoothing: Smoothing,
    /// What its picture adds to the quantizer for each colour.
    pub(crate) offsets: [i8; 2],
    /// Its macroblocks count as if they were made of their own picture.
    pub(crate) is_switching: bool,
    /// For planes that are stored apart.
    pub(crate) plane: u8,
}

struct Smoother<'a, T> {
    /// Of a strip, and how many lines it has above the row.
    planes: &'a mut Three<T>,
    above: usize,
    shape: Shape,
    blocks: &'a [Block],
    motion: &'a [Motion],
    layout: Layout,
    made: &'a Made,
}

/// A place in the picture: a macroblock, and a square of 4 by 4 in it.
type Square = (usize, usize);

/// Smooths macroblocks of a row: those in some columns.
pub(crate) fn smooth_row<T: Smooth>(
    whole: &Whole<'_>,
    of: Of<'_>,
    strip: &mut Strip<T>,
    row: usize,
    columns: Range<usize>,
) {
    let Whole { shape, layout, made, .. } = *whole;
    let Strip { planes, above, .. } = strip;
    let (blocks, motion) = (&of.read.blocks[..], of.motion);
    let mut own = Smoother { planes, above: *above, shape, blocks, motion, layout, made };
    for at in layout.places(row, columns) {
        let Some(block) = blocks.get(at) else { continue };
        let Some(way) = own.way(block) else { continue };
        if way.smoothing.is_on {
            own.one(at, block, way);
        }
    }
}

impl<T: Smooth> Smoother<'_, T> {
    fn way(&self, block: &Block) -> Option<Way> {
        self.made.slice(block.slice).map(|own| own.0.way)
    }

    /// A macroblock next to one, if edges to it are smoothed.
    fn next(&self, at: Option<usize>, block: &Block, way: Way) -> Option<usize> {
        let other = at.and_then(|at| self.blocks.get(at))?;
        let is_there =
            if way.smoothing.is_inside { other.slice == block.slice } else { other.slice != NONE };
        at.filter(|_| is_there)
    }

    fn one(&mut self, at: usize, block: &Block, way: Way) {
        let across = self.shape.across.max(1);
        let (column, row) = split(at, across);
        let is_mixed = self.layout.is_mixed;
        let is_lower = row & 1;
        let is_apart = block.is_field || self.layout.lines != Lines::All;
        let place = Place { at, column, row, is_apart };
        let upper = if is_mixed { at.wrapping_sub(is_lower.wrapping_mul(across)) } else { at };
        let left = self.next(upper.checked_sub(1).filter(|_| column > 0), block, way);
        if let Some(left) = left {
            self.left(place, block, way, left);
        }
        let inside = self.inside(block, at, is_apart, way);
        // (The same for all edges inside.)
        let limits = inside.as_ref().map(|_| self.all_limits((block, block), way));
        if let Some(((upright, _), limits)) = inside.as_ref().zip(limits.as_ref()) {
            for (edge, strengths) in (1usize..).zip(upright) {
                self.across(place, edge, *strengths, (limits, block), way);
            }
        }
        self.top(place, block, way);
        if let Some(((_, flat), limits)) = inside.as_ref().zip(limits.as_ref()) {
            for (edge, strengths) in (1usize..).zip(flat) {
                self.down(place, (edge, None), *strengths, (limits, block), way);
            }
        }
    }

    /// The strengths of the edges inside of a macroblock: of three that stand upright and three that lie flat, if there are any.
    fn inside(&self, block: &Block, at: usize, is_apart: bool, way: Way) -> Option<Inside> {
        if block.is_own() || way.is_switching {
            return Some(([[3; 4]; 3], [[3; 4]; 3]));
        }
        let any = all_any(block);
        let motion = self.motion.get(at)?;
        let is_plain = motion.is_even();
        if is_plain && any == [false; 16] {
            return None;
        }
        let get = |own: usize| any.get(own).copied().unwrap_or(false);
        let strength = |before: usize, spot: usize| {
            if get(before) || get(spot) {
                return 2;
            }
            u8::from(!is_plain && self.differs((at, before), (at, spot), is_apart))
        };
        let mut own = ([[0u8; 4]; 3], [[0u8; 4]; 3]);
        // (Between those of 8 by 8 only, where transforms are as large.)
        let by = if block.is_large { 2 } else { 1 };
        for edge in 1..4usize {
            if edge & 1 == 1 && by == 2 {
                continue;
            }
            let which = edge.wrapping_sub(1);
            if let Some(to) = own.0.get_mut(which) {
                *to = [0usize, 4, 8, 12].map(|row| {
                    let spot = row.wrapping_add(edge);
                    strength(spot.wrapping_sub(1), spot)
                });
            }
        }
        for edge in 1..4usize {
            if let Some(to) = own.1.get_mut(edge.wrapping_sub(1)) {
                *to = [0usize, 1, 2, 3].map(|column| {
                    let spot = edge.wrapping_mul(4).wrapping_add(column);
                    strength(spot.wrapping_sub(4), spot)
                });
            }
        }
        Some(own)
    }

    /// The strengths of an edge between two macroblocks, where these squares of both are next to each other.
    fn four(
        &self,
        (one, before): (usize, [usize; 4]),
        (other, after): (usize, [usize; 4]),
        kind: (u8, bool, bool),
    ) -> [u8; 4] {
        // (Most have no coefficients, and are made from one place each: then all four are as the first.)
        let is_plain = |at: usize| {
            let has_none = |own: &Block| !own.is_own() && own.counts[0] == [0; 16];
            self.blocks.get(at).is_some_and(has_none)
                && self.motion.get(at).is_some_and(Motion::is_even)
        };
        if is_plain(one) && is_plain(other) {
            return [self.between((one, before[0]), (other, after[0]), kind); 4];
        }
        let mut own = [0; 4];
        for ((to, before), after) in own.iter_mut().zip(before).zip(after) {
            *to = self.between((one, before), (other, after), kind);
        }
        own
    }

    /// The strength between two macroblocks: `most` if one of them is made of its own picture.
    fn between(
        &self,
        one: Square,
        other: Square,
        (most, is_mixed, is_apart): (u8, bool, bool),
    ) -> u8 {
        let get = |own: Square| self.blocks.get(own.0);
        let (Some(first), Some(second)) = (get(one), get(other)) else { return 0 };
        let is_own =
            |own: &Block| own.is_own() || self.way(own).is_some_and(|own| own.is_switching);
        if is_own(first) || is_own(second) {
            return most;
        }
        if has_any(first, one.1) || has_any(second, other.1) {
            return 2;
        }
        u8::from(is_mixed || self.differs(one, other, is_apart))
    }

    /// Whether two squares are made of other pictures, or from places that are a pixel or more apart.
    fn differs(&self, one: Square, other: Square, is_apart: bool) -> bool {
        let get = |own: Square| self.motion.get(own.0).map(|motion| Taken::of(motion, own.1));
        let (Some(one), Some(other)) = (get(one), get(other)) else { return true };
        let most = if is_apart { 2 } else { 4 };
        let [a, b] = one.who;
        let far = |own: [i16; 2], to: [i16; 2]| {
            own[0].abs_diff(to[0]) >= 4 || own[1].abs_diff(to[1]) >= most
        };
        let pairs = |first: usize, second: usize| {
            let to = |own: usize| other.vectors.get(own).copied().unwrap_or_default();
            a != NOBODY && far(one.vectors[0], to(first))
                || b != NOBODY && far(one.vectors[1], to(second))
        };
        let is_same = other.who == [a, b];
        let is_turned = other.who == [b, a];
        match (is_same, is_turned) {
            (true, true) => pairs(0, 1) && pairs(1, 0),
            (true, false) => pairs(0, 1),
            (false, true) => pairs(1, 0),
            (false, false) => true,
        }
    }

    /// The planes that are smoothed: where each is stored, of which kind it is, and how large a macroblock is in it.
    fn planes(&self, way: Way) -> [Option<Plane>; 3] {
        [0usize, 1, 2].map(|kind| {
            if self.shape.is_apart {
                let to = usize::from(way.plane);
                return (kind == 0).then_some(Plane { to, kind, wide: 16, high: 16 });
            }
            let (wide, high) = self.shape.block(kind);
            (wide > 0).then_some(Plane { to: kind, kind, wide, high })
        })
    }

    /// The edge to the left macroblock, or, where lines are shared differently, to both of the pair, whose upper one is `left`.
    fn left(&mut self, place: Place, block: &Block, way: Way, left: usize) {
        let across = self.shape.across.max(1);
        let is_field = self.blocks.get(left).is_some_and(|own| own.is_field);
        let lower = place.row & 1;
        if !self.layout.is_mixed || is_field == block.is_field {
            let by = if self.layout.is_mixed { lower.wrapping_mul(across) } else { 0 };
            let left = left.wrapping_add(by);
            let kind = (STRONGEST, false, place.is_apart);
            let strengths = self.four((left, [3, 7, 11, 15]), (place.at, [0, 4, 8, 12]), kind);
            let Some(other) = self.blocks.get(left) else { return };
            if strengths == [0; 4] {
                return;
            }
            let limits = self.all_limits((other, block), way);
            return self.across(place, 0, strengths, (&limits, block), way);
        }
        for plane in self.planes(way).into_iter().flatten() {
            for line in 0..plane.high {
                // The line of brightness that it goes by, which is one of the same field.
                let by = if plane.high == 16 {
                    line
                } else if block.is_field {
                    line.wrapping_mul(2)
                } else {
                    (line & !1).wrapping_mul(2) | (line & 1)
                };
                let (which, row) = if is_field {
                    let line = by.wrapping_add(lower.wrapping_mul(16));
                    (line & 1, line.wrapping_shr(3))
                } else {
                    let line = by.wrapping_mul(2).wrapping_add(lower);
                    (line.wrapping_shr(4), (line & 15).wrapping_shr(2))
                };
                let from = left.wrapping_add(which.wrapping_mul(across));
                let one = (from, row.wrapping_mul(4).wrapping_add(3));
                let own = (place.at, (by & !3));
                let strength = self.between(one, own, (STRONGEST, true, true));
                let Some(other) = self.blocks.get(from) else { continue };
                let limits = self.limits(plane.kind, (other, block), way);
                let (first, step) = self.origin(plane, place);
                let at = first.wrapping_add(line.wrapping_mul(step));
                self.run_one(plane, at, strength, &limits);
            }
        }
    }

    /// The edge to the macroblock above.
    fn top(&mut self, place: Place, block: &Block, way: Way) {
        let across = self.shape.across.max(1);
        let is_lower = place.row & 1 == 1;
        let is_field = |own: usize| self.blocks.get(own).is_some_and(|own| own.is_field);
        let (above, kind) = if !self.layout.is_mixed {
            let most = if place.is_apart { 3 } else { STRONGEST };
            (place.at.checked_sub(self.layout.step()), (most, false, place.is_apart))
        } else if is_lower && !block.is_field {
            (place.at.checked_sub(across), (STRONGEST, false, false))
        } else {
            let upper = if is_lower { place.at.wrapping_sub(across) } else { place.at };
            let Some(up) = upper.checked_sub(across.wrapping_mul(2)) else { return };
            let next = up.wrapping_add(across);
            match (block.is_field, is_field(up)) {
                (false, true) => {
                    // Both fields, each to its own macroblock above.
                    if self.next(Some(up), block, way).is_some() {
                        self.edge(place, block, way, (up, (3, true, true)), Some(0));
                        self.edge(place, block, way, (next, (3, true, true)), Some(1));
                    }
                    return;
                }
                (false, false) => (Some(next), (STRONGEST, false, false)),
                (true, true) if !is_lower => (Some(up), (3, false, true)),
                (true, is_field) => (Some(next), (3, !is_field, true)),
            }
        };
        if let Some(above) = self.next(above, block, way) {
            self.edge(place, block, way, (above, kind), None);
        }
    }

    fn edge(
        &mut self,
        place: Place,
        block: &Block,
        way: Way,
        (above, kind): (usize, (u8, bool, bool)),
        field: Option<usize>,
    ) {
        let strengths = self.four((above, [12, 13, 14, 15]), (place.at, [0, 1, 2, 3]), kind);
        let Some(other) = self.blocks.get(above) else { return };
        if strengths == [0; 4] {
            return;
        }
        let limits = self.all_limits((other, block), way);
        self.down(place, (0, field), strengths, (&limits, block), way);
    }

    /// Where a macroblock begins in a plane, and from one of its lines to the next.
    fn origin(&self, plane: Plane, at: Place) -> (usize, usize) {
        let is_mixed = self.layout.is_mixed;
        let own = Inner {
            above: self.above,
            is_lower: is_mixed && at.row & 1 == 1,
            is_field: is_mixed && at.is_apart,
        };
        let Spot { first, step } = own.spot(&self.shape, plane.to, at.column);
        (first, step)
    }

    /// Smooths across an upright edge: after so many squares of 4 pixels, with a strength for each four lines of brightness.
    fn across(
        &mut self,
        place: Place,
        edge: usize,
        strengths: [u8; 4],
        (limits, block): (&AllLimits, &Block),
        way: Way,
    ) {
        if strengths == [0; 4] {
            return;
        }
        for plane in self.planes(way).into_iter().flatten() {
            if edge & 1 == 1 && (plane.wide == 8 || block.is_large) {
                continue;
            }
            if self.is_done_before(plane) {
                continue;
            }
            let Some(own) = limits.get(plane.kind) else { continue };
            let (first, step) = self.origin(plane, place);
            let x = edge.wrapping_mul(plane.wide.wrapping_shr(2));
            let at = first.wrapping_add(x);
            let line = Line { at, across: 1, along: step };
            if self.is_double(plane) {
                self.run_two(plane, line, strengths, limits);
            } else {
                self.run(plane, line, strengths, own);
            }
        }
    }

    /// The same for an edge that lies flat; `field` if it is one of the two above a macroblock that has all lines.
    fn down(
        &mut self,
        place: Place,
        (edge, field): (usize, Option<usize>),
        strengths: [u8; 4],
        (limits, block): (&AllLimits, &Block),
        way: Way,
    ) {
        if strengths == [0; 4] {
            return;
        }
        for plane in self.planes(way).into_iter().flatten() {
            let is_tall = plane.wide == 8 && plane.high == 16;
            if edge & 1 == 1 && !is_tall && (plane.high == 8 || block.is_large) {
                continue;
            }
            if self.is_done_before(plane) {
                continue;
            }
            let Some(own) = limits.get(plane.kind) else { continue };
            let (first, step) = self.origin(plane, place);
            let y = edge.wrapping_mul(plane.high.wrapping_shr(2)).wrapping_add(field.unwrap_or(0));
            let at = first.wrapping_add(y.wrapping_mul(step));
            let across = if field.is_some() { step.wrapping_mul(2) } else { step };
            let line = Line { at, across, along: 1 };
            if self.is_double(plane) {
                self.run_two(plane, line, strengths, limits);
            } else {
                self.run(plane, line, strengths, own);
            }
        }
    }

    /// [`Self::limits`] of brightness and of both colours. (Those are not asked for where there are none.)
    fn all_limits(&self, blocks: (&Block, &Block), way: Way) -> AllLimits {
        [0usize, 1, 2].map(|kind| self.limits(kind, blocks, way))
    }

    fn limits(&self, kind: usize, (one, other): (&Block, &Block), way: Way) -> Limits {
        let [light, colour] = self.shape.depths;
        let depth = (if kind > 0 { colour } else { light }).saturating_sub(8);
        let quantizer = |own: &Block| match kind.checked_sub(1) {
            None => i32::from(own.quantizer),
            Some(at) => {
                let offset = way.offsets.get(at).copied().unwrap_or(0);
                colour_quantizer(own.quantizer, offset, i32::from(depth).wrapping_mul(6))
            }
        };
        let mean = quantizer(one).wrapping_add(quantizer(other)).wrapping_add(1).wrapping_shr(1);
        let [first, second] = way
            .smoothing
            .offsets
            .map(|own| usize::try_from(mean.wrapping_add(own.into()).clamp(0, 51)).unwrap_or(0));
        let get = |table: &[u8; 52], at: usize| {
            i32::from(table.get(at).copied().unwrap_or(0)).wrapping_shl(depth.into())
        };
        Limits {
            across: get(&ACROSS, first),
            beside: get(&BESIDE, second),
            change: CHANGE.each_ref().map(|own| get(own, first)),
        }
    }

    /// Whether a plane has less samples than brightness: then the one of the other colour is just like it, and both are smoothed as one.
    fn is_double(&self, plane: Plane) -> bool {
        plane.kind > 0 && self.shape.colours != 3
    }

    fn is_done_before(&self, plane: Plane) -> bool {
        plane.kind == 2 && self.is_double(plane)
    }

    /// Smooths an edge in the planes of both colours. The first is given, and the limits of all.
    fn run_two(
        &mut self,
        plane: Plane,
        line: Line,
        strengths: [u8; 4],
        [_, limits @ ..]: &AllLimits,
    ) {
        if limits.iter().all(|own| own.across == 0) {
            return;
        }
        let most = self.shape.most(1);
        let [_, first, second] = &mut *self.planes;
        let [a, b, c, d] = strengths;
        let limits = (limits, most);
        if line.across == 1 && plane.high == 16 {
            // (Twice as many lines, eight at a time.)
            let next = Line { at: line.at.wrapping_add(line.along.wrapping_mul(8)), ..line };
            T::smooth_two([first, second], line, [a, a, b, b], limits);
            T::smooth_two([first, second], next, [c, c, d, d], limits);
        } else {
            T::smooth_two([first, second], line, strengths, limits);
        }
    }

    /// Smooths a whole edge of 16 samples, of which each quarter has a strength.
    fn run(&mut self, plane: Plane, line: Line, strengths: [u8; 4], limits: &Limits) {
        if limits.across == 0 {
            return;
        }
        let most = self.shape.most(plane.kind);
        let Some(samples) = self.planes.get_mut(plane.to) else { return };
        T::smooth(samples, line, strengths, (limits, most));
    }

    /// The same for one line across an edge.
    fn run_one(&mut self, plane: Plane, at: usize, strength: u8, limits: &Limits) {
        if strength == 0 || limits.across == 0 {
            return;
        }
        let is_colour = plane.kind > 0 && self.shape.colours != 3;
        let most = self.shape.most(plane.kind);
        let Some(samples) = self.planes.get_mut(plane.to) else { return };
        T::smooth_one(samples, at, strength, (limits, is_colour, most));
    }
}

/// Samples whose edges can be smoothed.
pub(crate) trait Smooth: Sample {
    /// 16 lines across an edge, of which each quarter has a strength.
    fn smooth(samples: &mut [Self], line: Line, strengths: [u8; 4], how: (&Limits, i32));
    /// Eight in the planes of both colours, of which each has limits of its own.
    fn smooth_two(
        planes: [&mut [Self]; 2],
        line: Line,
        strengths: [u8; 4],
        how: (&[Limits; 2], i32),
    );
    /// One across an upright edge.
    fn smooth_one(samples: &mut [Self], at: usize, strength: u8, how: (&Limits, bool, i32));
}

/// Two halves laid together like teeth: the first of each, the second of each and so on.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
fn teeth<L: Copy, const N: usize>(from: &[L; N], to: &mut [L; N]) {
    let (one, other) = from.split_at(N / 2);
    for ((to, a), b) in to.as_chunks_mut::<2>().0.iter_mut().zip(one).zip(other) {
        *to = [*a, *b];
    }
}

/// 16 rows of 8 as 8 rows of 16. (Each time teeth are laid together, the number of a place loses its highest digit, which becomes the
/// lowest: after four times those of the row have changed places with those of the column. As one loop over all, this becomes the
/// instructions that there are for it; by rows and columns it would be done one by one.)
#[inline(never)]
fn turned<L: Copy + Default>(own: &[[L; 8]; 16]) -> [[L; 16]; 8] {
    let [mut flat, mut other] = [[L::default(); 128]; 2];
    for (to, from) in flat.as_chunks_mut::<8>().0.iter_mut().zip(own) {
        *to = *from;
    }
    teeth(&flat, &mut other);
    teeth(&other, &mut flat);
    teeth(&flat, &mut other);
    teeth(&other, &mut flat);
    let mut to = [[L::default(); 16]; 8];
    for (to, from) in to.iter_mut().zip(flat.as_chunks::<16>().0) {
        *to = *from;
    }
    to
}

/// 4 rows of 16 as 16 rows of 4, in the same way. (To another place each time: where it was the same, it was done one by one.)
#[inline]
fn across_again<L: Copy + Default>(own: &[[L; 16]; 4]) -> [L; 64] {
    let [mut flat, mut one, mut other] = [[L::default(); 64]; 3];
    for (to, from) in flat.as_chunks_mut::<16>().0.iter_mut().zip(own) {
        *to = *from;
    }
    teeth(&flat, &mut one);
    teeth(&one, &mut other);
    other
}

/// [`turned`] back.
#[inline(never)]
fn turned_back<L: Copy + Default>(own: &[[L; 16]; 8]) -> [[L; 8]; 16] {
    let [mut flat, mut other] = [[L::default(); 128]; 2];
    for (to, from) in flat.as_chunks_mut::<16>().0.iter_mut().zip(own) {
        *to = *from;
    }
    teeth(&flat, &mut other);
    teeth(&other, &mut flat);
    teeth(&flat, &mut other);
    let mut to = [[L::default(); 8]; 16];
    for (to, from) in to.iter_mut().zip(other.as_chunks::<8>().0) {
        *to = *from;
    }
    to
}

/// All of it for samples of a type, reckoned in numbers of another: each step is done for all lines before the next, so that one
/// instruction does it for many.
macro_rules! smooth {
    ($sample:ty, $lane:ty, $back:expr) => {
        impl Smooth for $sample {
            fn smooth(
                samples: &mut [Self],
                line: Line,
                strengths: [u8; 4],
                (limits, most): (&Limits, i32),
            ) {
                let is_strong = strengths[0] >= STRONGEST;
                let (is_upright, across, along) = (line.across == 1, line.across, line.along);
                let Some(from) = line.at.checked_sub(across.wrapping_mul(4)) else { return };
                let own = if is_upright {
                    taken(samples, from, along).map(|own| turned(&own))
                } else {
                    taken(samples, from, across)
                };
                let Some(mut own) = own else { return };
                if !is_strong {
                    // (Only the two next to the edge on both sides are others then.)
                    let Some(own) = Self::weak(&own, strengths, limits, most) else { return };
                    let first = from.wrapping_add(across.wrapping_mul(2));
                    if is_upright {
                        lay(samples, first, along, across_again(&own).as_chunks::<4>().0);
                    } else {
                        lay(samples, first, across, &own);
                    }
                    return;
                }
                if !Self::eight(&mut own, &[0; 16], true, limits, most) {
                    return;
                }
                if is_upright {
                    lay(samples, from, along, &turned_back(&own));
                } else {
                    lay(samples, from, across, &own);
                }
            }

            fn smooth_two(
                planes: [&mut [Self]; 2],
                line: Line,
                strengths: [u8; 4],
                (limits, most): (&[Limits; 2], i32),
            ) {
                // (Of an upright edge as many as of brightness: the macroblock before it has them.)
                let before = if line.across == 1 { 4 } else { line.across.wrapping_mul(2) };
                let Some(from) = line.at.checked_sub(before) else { return };
                let [first, second] = planes;
                let mut own: [[$sample; 16]; 4] = [[0; 16]; 4];
                if line.across == 1 {
                    // (Eight of each row, though only four are of use: for so many there is a quick way.)
                    let mut lines: [[$sample; 8]; 16] = [[0; 8]; 16];
                    let halves = lines.as_chunks_mut::<8>().0;
                    for (to, plane) in halves.iter_mut().zip([&*first, &*second]) {
                        let Some(rows) = taken(plane, from, line.along) else { return };
                        *to = rows;
                    }
                    let [_, _, rows @ .., _, _] = turned(&lines);
                    own = rows;
                } else {
                    for (which, plane) in [&*first, &*second].into_iter().enumerate() {
                        let Some(rows) = taken::<_, 8, 4>(plane, from, line.across) else { return };
                        for (to, from) in own.iter_mut().zip(rows) {
                            if let Some(to) = to.as_chunks_mut::<8>().0.get_mut(which) {
                                *to = from;
                            }
                        }
                    }
                }
                let near = if strengths[0] >= STRONGEST {
                    Self::two(&own, strengths, limits, most)
                } else {
                    Self::weak_two(&own, strengths, limits, most)
                };
                let Some(near) = near else { return };
                let at = line.at.wrapping_sub(line.across);
                if line.across == 1 {
                    let (mut flat, mut pairs): ([$sample; 32], [$sample; 32]) = ([0; 32], [0; 32]);
                    for (to, from) in flat.as_chunks_mut::<16>().0.iter_mut().zip(&near) {
                        *to = *from;
                    }
                    teeth(&flat, &mut pairs);
                    let (one, other) = pairs.as_chunks::<2>().0.split_at(8);
                    lay(first, at, line.along, one);
                    lay(second, at, line.along, other);
                    return;
                }
                for (which, plane) in [first, second].into_iter().enumerate() {
                    let rows = near
                        .each_ref()
                        .map(|own| own.as_chunks::<8>().0.get(which).copied().unwrap_or_default());
                    lay(plane, at, line.across, &rows);
                }
            }

            fn smooth_one(
                samples: &mut [Self],
                at: usize,
                strength: u8,
                (limits, is_colour, most): (&Limits, bool, i32),
            ) {
                let row = at.checked_sub(4).and_then(|at| samples.get_mut(at..));
                let Some(row) = row.and_then(|own| own.first_chunk_mut::<8>()) else { return };
                let mut own = row.map(|own| [<$lane>::from(own)]);
                let at = usize::from(strength).wrapping_sub(1);
                let change = limits.change.get(at).copied().unwrap_or(0);
                let change = [<$lane>::try_from(change).unwrap_or(0)];
                let is_strong = strength >= STRONGEST;
                if is_colour {
                    let [_, _, p1, p0, q0, q1, _, _] = own;
                    let mut four = [p1, p0, q0, q1];
                    let small = |own: i32| [<$lane>::try_from(own).unwrap_or(<$lane>::MAX)];
                    let how = (is_strong, small(limits.across), small(limits.beside), most);
                    if Self::tints(&mut four, &change, how) {
                        let [_, p0, q0, _] =
                            four.map(|[own]| <$sample>::try_from(own).unwrap_or(0));
                        (row[3], row[4]) = (p0, q0);
                    }
                    return;
                }
                if Self::lanes(&mut own, &change, is_strong, limits, most) {
                    *row = own.map(|[own]| <$sample>::try_from(own).unwrap_or(0));
                }
            }
        }

        impl Lanes<$lane> for $sample {
            #[inline(always)]
            fn eight(
                own: &mut [[Self; 16]; 8],
                change: &[$lane; 16],
                is_strong: bool,
                limits: &Limits,
                most: i32,
            ) -> bool {
                let mut lanes: [[$lane; 16]; 8] = [[0; 16]; 8];
                for (to, from) in lanes.iter_mut().zip(own.iter()) {
                    *to = each(from, <$lane>::from);
                }
                let is_other = Self::lanes(&mut lanes, change, is_strong, limits, most);
                if is_other {
                    // (Sixteen at a time: for less there is no instruction.)
                    for (to, from) in own.iter_mut().zip(&lanes) {
                        *to = each(from, $back);
                    }
                }
                is_other
            }

            #[inline(always)]
            fn two(
                own: &[[Self; 16]; 4],
                strengths: [u8; 4],
                limits: &[Limits; 2],
                most: i32,
            ) -> Option<[[Self; 16]; 2]> {
                let is_strong = strengths[0] >= STRONGEST;
                let small = |own: i32| <$lane>::try_from(own).unwrap_or(<$lane>::MAX);
                let [mut across, mut beside, mut change]: [[$lane; 16]; 3] = [[0; 16]; 3];
                for (((across, beside), change), limits) in across
                    .as_chunks_mut::<8>()
                    .0
                    .iter_mut()
                    .zip(beside.as_chunks_mut::<8>().0)
                    .zip(change.as_chunks_mut::<8>().0)
                    .zip(limits)
                {
                    *across = [small(limits.across); 8];
                    *beside = [small(limits.beside); 8];
                    if !is_strong {
                        let [a, b, c, d] = Self::changes(limits, strengths);
                        *change = [a, a, b, b, c, c, d, d];
                    }
                }
                let mut lanes: [[$lane; 16]; 4] = [[0; 16]; 4];
                for (to, from) in lanes.iter_mut().zip(own) {
                    *to = each(from, <$lane>::from);
                }
                let is_other = Self::tints(&mut lanes, &change, (is_strong, across, beside, most));
                let [_, one, other, _] = lanes;
                is_other.then(|| [each(&one, $back), each(&other, $back)])
            }

            fn changes(limits: &Limits, strengths: [u8; 4]) -> [$lane; 4] {
                // (None for the strength 0, by which nothing is done.)
                let [one, two, three] =
                    limits.change.map(|own| <$lane>::try_from(own).unwrap_or(0));
                strengths.map(|own| match own {
                    0 => -1,
                    1 => one,
                    2 => two,
                    _ => three,
                })
            }

            #[inline(always)]
            #[expect(clippy::indexing_slicing, reason = "one loop over places that all rows have")]
            fn tints<const W: usize>(
                own: &mut [[$lane; W]; 4],
                change: &[$lane; W],
                (is_strong, across, beside, most): (bool, [$lane; W], [$lane; W], i32),
            ) -> bool {
                let most = <$lane>::try_from(most).unwrap_or(<$lane>::MAX);
                let far = |a: $lane, b: $lane| a.wrapping_sub(b).wrapping_abs();
                let mask = |own: bool| <$lane>::from(own).wrapping_neg();
                let [p1, p0, q0, q1] = *own;
                let mut on: [$lane; W] = [0; W];
                for i in 0..W {
                    on[i] = mask(far(p0[i], q0[i]) < across[i])
                        & mask(far(p1[i], p0[i]) < beside[i])
                        & mask(far(q1[i], q0[i]) < beside[i])
                        & mask(change[i] >= 0);
                }
                if on.iter().fold(0, |any, own| any | *own) == 0 {
                    return false;
                }
                if is_strong {
                    let weak = |one: $lane, own: $lane, far: $lane| {
                        let sum = one.wrapping_mul(2).wrapping_add(own).wrapping_add(far);
                        sum.wrapping_add(2).wrapping_shr(2)
                    };
                    for i in 0..W {
                        let (a1, a0, b0, b1) = (p1[i], p0[i], q0[i], q1[i]);
                        own[1][i] = (weak(a1, a0, b1) & on[i]) | (a0 & !on[i]);
                        own[2][i] = (weak(b1, b0, a1) & on[i]) | (b0 & !on[i]);
                    }
                    return true;
                }
                for i in 0..W {
                    let (a1, a0, b0, b1) = (p1[i], p0[i], q0[i], q1[i]);
                    let limit = change[i].wrapping_add(1) & on[i];
                    let by = Self::by([a1, a0, b0, b1], limit);
                    own[1][i] = a0.wrapping_add(by).max(0).min(most);
                    own[2][i] = b0.wrapping_sub(by).max(0).min(most);
                }
                true
            }

            #[inline(always)]
            fn by([a1, a0, b0, b1]: [$lane; 4], limit: $lane) -> $lane {
                b0.wrapping_sub(a0)
                    .wrapping_mul(4)
                    .wrapping_add(a1)
                    .wrapping_sub(b1)
                    .wrapping_add(4)
                    .wrapping_shr(3)
                    .max(limit.wrapping_neg())
                    .min(limit)
            }

            #[inline(always)]
            #[expect(clippy::indexing_slicing, reason = "one loop over places that all rows have")]
            fn lanes<const W: usize>(
                own: &mut [[$lane; W]; 8],
                change: &[$lane; W],
                is_strong: bool,
                limits: &Limits,
                most: i32,
            ) -> bool {
                let small = |own: i32| <$lane>::try_from(own).unwrap_or(<$lane>::MAX);
                let (across, beside) = (small(limits.across), small(limits.beside));
                let near = small(limits.across.wrapping_shr(2).wrapping_add(2));
                let most = small(most);
                let far = |a: $lane, b: $lane| a.wrapping_sub(b).wrapping_abs();
                // All bits, or none.
                let mask = |own: bool| <$lane>::from(own).wrapping_neg();
                let [p3, p2, p1, p0, q0, q1, q2, q3] = *own;
                let mut on: [$lane; W] = [0; W];
                for i in 0..W {
                    on[i] = mask(far(p0[i], q0[i]) < across)
                        & mask(far(p1[i], p0[i]) < beside)
                        & mask(far(q1[i], q0[i]) < beside)
                        & mask(change[i] >= 0);
                }
                if on.iter().fold(0, |any, own| any | *own) == 0 {
                    return false;
                }
                // (One of two, by a mask.)
                let pick = |mask: $lane, yes: $lane, no: $lane| (yes & mask) | (no & !mask);
                if is_strong {
                    for i in 0..W {
                        let (a3, a2, a1, a0) = (p3[i], p2[i], p1[i], p0[i]);
                        let (b0, b1, b2, b3) = (q0[i], q1[i], q2[i], q3[i]);
                        let is_near = mask(far(a0, b0) < near) & on[i];
                        let a = is_near & mask(far(a2, a0) < beside);
                        let b = is_near & mask(far(b2, b0) < beside);
                        let middle = a0.wrapping_add(b0);
                        let one = middle.wrapping_add(a1);
                        let two = middle.wrapping_add(b1);
                        let round = |own: $lane, bits: u32| {
                            let one: $lane = 1;
                            let half = one.wrapping_shl(bits.wrapping_sub(1));
                            own.wrapping_add(half).wrapping_shr(bits)
                        };
                        let twice = |own: $lane| own.wrapping_mul(2);
                        let own3 = round(
                            twice(a3).wrapping_add(twice(a2)).wrapping_add(a2).wrapping_add(one),
                            3,
                        );
                        own[1][i] = pick(a, own3, a2);
                        own[2][i] = pick(a, round(a2.wrapping_add(one), 2), a1);
                        let flat = round(a2.wrapping_add(twice(one)).wrapping_add(b1), 3);
                        let weak = round(twice(a1).wrapping_add(a0).wrapping_add(b1), 2);
                        own[3][i] = pick(a, flat, pick(on[i], weak, a0));
                        let flat = round(b2.wrapping_add(twice(two)).wrapping_add(a1), 3);
                        let weak = round(twice(b1).wrapping_add(b0).wrapping_add(a1), 2);
                        own[4][i] = pick(b, flat, pick(on[i], weak, b0));
                        own[5][i] = pick(b, round(b2.wrapping_add(two), 2), b1);
                        let own3 = round(
                            twice(b3).wrapping_add(twice(b2)).wrapping_add(b2).wrapping_add(two),
                            3,
                        );
                        own[6][i] = pick(b, own3, b2);
                    }
                    return true;
                }
                for i in 0..W {
                    let (a2, a1, a0) = (p2[i], p1[i], p0[i]);
                    let (b0, b1, b2) = (q0[i], q1[i], q2[i]);
                    let a = mask(far(a2, a0) < beside);
                    let b = mask(far(b2, b0) < beside);
                    let change = change[i] & on[i];
                    // (A mask is -1.)
                    let limit = change.wrapping_sub(a).wrapping_sub(b) & on[i];
                    let by = Self::by([a1, a0, b0, b1], limit);
                    let middle = a0.wrapping_add(b0).wrapping_add(1).wrapping_shr(1);
                    let second = |two: $lane, one: $lane| {
                        two.wrapping_add(middle)
                            .wrapping_sub(one.wrapping_mul(2))
                            .wrapping_shr(1)
                            .max(change.wrapping_neg())
                            .min(change)
                    };
                    own[2][i] = a1.wrapping_add(second(a2, a1) & a);
                    own[3][i] = a0.wrapping_add(by).max(0).min(most);
                    own[4][i] = b0.wrapping_sub(by).max(0).min(most);
                    own[5][i] = b1.wrapping_add(second(b2, b1) & b);
                }
                true
            }
        }
    };
}

/// See [`Smooth`]: whether any sample is another now.
trait Lanes<L>: Sized {
    /// [`Self::lanes`] of samples.
    fn eight(
        own: &mut [[Self; 16]; 8],
        change: &[L; 16],
        is_strong: bool,
        limits: &Limits,
        most: i32,
    ) -> bool;
    /// [`Self::tints`] of samples, eight lines of both colours: what the two next to the edge are then, if any is another.
    fn two(
        own: &[[Self; 16]; 4],
        strengths: [u8; 4],
        limits: &[Limits; 2],
        most: i32,
    ) -> Option<[[Self; 16]; 2]>;
    fn lanes<const W: usize>(
        own: &mut [[L; W]; 8],
        change: &[L; W],
        is_strong: bool,
        limits: &Limits,
        most: i32,
    ) -> bool;
    /// The most that samples are changed by, for each of four strengths.
    fn changes(limits: &Limits, strengths: [u8; 4]) -> [L; 4];
    /// [`Self::lanes`] for colours that have less samples than brightness, with limits for each line: only the two samples next to an edge are changed, by one more on both sides.
    fn tints<const W: usize>(
        own: &mut [[L; W]; 4],
        change: &[L; W],
        how: (bool, [L; W], [L; W], i32),
    ) -> bool;
    /// By how much the two samples next to an edge come nearer to each other (8-470).
    fn by(own: [L; 4], limit: L) -> L;
}

smooth!(u8, i16, |own: i16| own.to_le_bytes()[0]);
smooth!(u16, i32, |own: i32| {
    let [low, high, ..] = own.to_le_bytes();
    u16::from_le_bytes([low, high])
});

/// Edges that are not of the strongest kind, as all are of a picture made of others, but for those at macroblocks that are not.
trait Weak: Sized {
    /// What the two samples on both sides next to an edge are then, if any is another.
    fn weak(
        own: &[[Self; 16]; 8],
        strengths: [u8; 4],
        limits: &Limits,
        most: i32,
    ) -> Option<[[Self; 16]; 4]>;
    /// The same of eight lines of both colours: of the one sample on both sides.
    fn weak_two(
        own: &[[Self; 16]; 4],
        strengths: [u8; 4],
        limits: &[Limits; 2],
        most: i32,
    ) -> Option<[[Self; 16]; 2]>;
}

impl Weak for u16 {
    #[inline]
    fn weak(
        own: &[[Self; 16]; 8],
        strengths: [u8; 4],
        limits: &Limits,
        most: i32,
    ) -> Option<[[Self; 16]; 4]> {
        let mut change = [0i32; 16];
        let four = Self::changes(limits, strengths);
        for (to, own) in change.as_chunks_mut::<4>().0.iter_mut().zip(four) {
            *to = [own; 4];
        }
        let mut own = *own;
        let is_other = Self::eight(&mut own, &change, false, limits, most);
        let [_, _, p1, p0, q0, q1, _, _] = own;
        is_other.then_some([p1, p0, q0, q1])
    }

    #[inline]
    fn weak_two(
        own: &[[Self; 16]; 4],
        strengths: [u8; 4],
        limits: &[Limits; 2],
        most: i32,
    ) -> Option<[[Self; 16]; 2]> {
        Self::two(own, strengths, limits, most)
    }
}

impl Weak for u8 {
    #[inline]
    fn weak(
        own: &[[Self; 16]; 8],
        strengths: [u8; 4],
        limits: &Limits,
        _most: i32,
    ) -> Option<[[Self; 16]; 4]> {
        let (mut change, mut on) = ([0u8; 16], [0u8; 16]);
        let quarters = change.as_chunks_mut::<4>().0.iter_mut().zip(on.as_chunks_mut::<4>().0);
        for ((change, on), strength) in quarters.zip(strengths) {
            *change = [changed(limits, strength); 4];
            *on = [u8::from(strength > 0).wrapping_neg(); 4];
        }
        bytes::two_each(own, (&on, &change), (byte(limits.across), byte(limits.beside)))
    }

    #[inline]
    fn weak_two(
        own: &[[Self; 16]; 4],
        strengths: [u8; 4],
        limits: &[Limits; 2],
        _most: i32,
    ) -> Option<[[Self; 16]; 2]> {
        let [mut across, mut beside, mut change, mut on] = [[0u8; 16]; 4];
        for (((across, beside), change), limits) in across
            .as_chunks_mut::<8>()
            .0
            .iter_mut()
            .zip(beside.as_chunks_mut::<8>().0)
            .zip(change.as_chunks_mut::<8>().0)
            .zip(limits)
        {
            *across = [byte(limits.across); 8];
            *beside = [byte(limits.beside); 8];
            let [a, b, c, d] = strengths.map(|own| changed(limits, own));
            *change = [a, a, b, b, c, c, d, d];
        }
        let [a, b, c, d] = strengths.map(|own| u8::from(own > 0).wrapping_neg());
        for on in on.as_chunks_mut::<8>().0 {
            *on = [a, a, b, b, c, c, d, d];
        }
        bytes::one_each(own, (&on, &change), (&across, &beside))
    }
}

/// A limit of samples of 8 bits.
fn byte(own: i32) -> u8 {
    u8::try_from(own).unwrap_or(u8::MAX)
}

/// The most that a sample is changed by at an edge of this strength. (Nothing is done at those of none.)
fn changed(limits: &Limits, strength: u8) -> u8 {
    let at = usize::from(strength).wrapping_sub(1);
    limits.change.get(at).map_or(0, |own| byte(*own))
}

/// Where a macroblock is.
#[derive(Clone, Copy)]
struct Place {
    at: usize,
    column: usize,
    row: usize,
    /// Its lines are every second one: of a field.
    is_apart: bool,
}

#[derive(Clone, Copy)]
struct Plane {
    to: usize,
    kind: usize,
    wide: usize,
    high: usize,
}

/// Samples right after an edge: the first, and how to get across the edge and along it.
#[derive(Clone, Copy)]
pub(crate) struct Line {
    at: usize,
    across: usize,
    along: usize,
}

/// See [`ACROSS`], [`BESIDE`] and [`CHANGE`].
pub(crate) struct Limits {
    across: i32,
    beside: i32,
    change: [i32; 3],
}

/// Of brightness and both colours.
type AllLimits = [Limits; 3];

/// Which pictures a square is made of, and from where.
struct Taken {
    who: [u32; 2],
    vectors: [[i16; 2]; 2],
}

impl Taken {
    fn of(motion: &Motion, spot: usize) -> Self {
        let quarter = (spot.wrapping_shr(2) & 2) | (spot.wrapping_shr(1) & 1);
        let get = |list: usize| {
            let who = motion.who.get(list).and_then(|own| own.get(quarter)).copied();
            let vector = motion.vectors.get(list).and_then(|own| own.get(spot)).copied();
            (who.unwrap_or(NOBODY), vector.unwrap_or_default())
        };
        let (first, second) = (get(0), get(1));
        Self { who: [first.0, second.0], vectors: [first.1, second.1] }
    }
}

/// The strengths of three edges that stand upright, and of three that lie flat.
type Inside = ([[u8; 4]; 3], [[u8; 4]; 3]);

/// [`has_any`] for all squares.
#[expect(clippy::many_single_char_names, reason = "sixteen squares, one after the other")]
fn all_any(block: &Block) -> [bool; 16] {
    let own = each(&block.counts[0], |own| own > 0);
    if !block.is_large {
        return own;
    }
    let [a, b, e, f, c, d, g, h, i, j, m, n, k, l, o, p] = own;
    let [a, b, c, d] = [a | b | c | d, e | f | g | h, i | j | k | l, m | n | o | p];
    [a, a, b, b, a, a, b, b, c, c, d, d, c, c, d, d]
}

/// Whether a square of 4 by 4 has coefficients, or that of 8 by 8 that it is in, if there is a transform for that as one.
fn has_any(block: &Block, spot: usize) -> bool {
    let get = |at: usize| block.counts[0].get(at).copied().unwrap_or(0) > 0;
    if block.is_large {
        let first = spot & 0b1010;
        return [0usize, 1, 4, 5].iter().any(|by| get(first.wrapping_add(*by)));
    }
    get(spot)
}

#[cfg(test)]
mod tests {
    use super::{ACROSS, BESIDE, CHANGE, Limits, Line, Smooth};

    /// Limits as they are at a quantizer.
    fn limits(quantizer: usize) -> Limits {
        Limits {
            across: ACROSS[quantizer].into(),
            beside: BESIDE[quantizer].into(),
            change: CHANGE.map(|own| own[quantizer].into()),
        }
    }

    #[test]
    fn sixteen_lines_are_as_each_by_itself_and_as_in_more_bits() {
        let mut lot = 1u32;
        let mut next = |most: u32| {
            lot = lot.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (lot >> 8) % most
        };
        let (mut others, mut kept) = (0, 0);
        for turn in 0..60_000 {
            // Samples near each other, anywhere from black to white: by chance alone hardly any edge would be smoothed.
            let base = next(256);
            let spread = [2, 5, 12, 40][turn % 4];
            let strengths = if turn % 5 == 4 {
                [4; 4]
            } else {
                [0; 4].map(|_: u8| u8::try_from(next(4)).unwrap())
            };
            let how = limits(16 + usize::try_from(next(36)).unwrap());
            let rows: [[u8; 8]; 16] = std::array::from_fn(|_| {
                std::array::from_fn(|_| {
                    let own = (base + next(2 * spread + 1)).saturating_sub(spread);
                    u8::try_from(own.min(255)).unwrap()
                })
            });
            // One line at a time, in numbers of 16 bits.
            let mut single = rows;
            for (i, row) in single.iter_mut().enumerate() {
                if strengths[i / 4] > 0 {
                    u8::smooth_one(row, 4, strengths[i / 4], (&how, false, 255));
                }
            }
            let mut upright = rows;
            let line = Line { at: 4, across: 1, along: 8 };
            u8::smooth(upright.as_flattened_mut(), line, strengths, (&how, 255));
            assert_eq!(upright, single, "{strengths:?} {rows:?}");
            let mut flat: [[u8; 16]; 8] = std::array::from_fn(|y| rows.map(|own| own[y]));
            let line = Line { at: 64, across: 16, along: 1 };
            u8::smooth(flat.as_flattened_mut(), line, strengths, (&how, 255));
            assert_eq!(flat, std::array::from_fn(|y| single.map(|own| own[y])));
            others += u32::from(single != rows);
            kept += u32::from(single == rows);

            // Eight lines of two colours, each with limits of its own.
            let both = [how, limits(16 + usize::try_from(next(36)).unwrap())];
            let mut colours = [[[0u8; 8]; 8]; 2];
            for (to, from) in colours.iter_mut().zip(rows.as_chunks::<8>().0) {
                *to = *from;
            }
            let mut single = colours;
            for (plane, how) in single.iter_mut().zip(&both) {
                for (i, row) in plane.iter_mut().enumerate() {
                    if strengths[i / 2] > 0 {
                        u8::smooth_one(row, 4, strengths[i / 2], (how, true, 255));
                    }
                }
            }
            let mut flat = colours
                .map(|own| -> [[u8; 8]; 8] { std::array::from_fn(|y| own.map(|row| row[y])) });
            let [one, other] = &mut colours;
            let planes = [one.as_flattened_mut(), other.as_flattened_mut()];
            u8::smooth_two(planes, Line { at: 4, across: 1, along: 8 }, strengths, (&both, 255));
            assert_eq!(colours, single);
            let [one, other] = &mut flat;
            let planes = [one.as_flattened_mut(), other.as_flattened_mut()];
            u8::smooth_two(planes, Line { at: 32, across: 8, along: 1 }, strengths, (&both, 255));
            assert_eq!(
                flat,
                single
                    .map(|own| -> [[u8; 8]; 8] { std::array::from_fn(|y| own.map(|row| row[y])) })
            );
        }
        assert!(others > 10_000 && kept > 1_000, "{others} {kept}");
    }
}
