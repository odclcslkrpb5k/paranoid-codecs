//! Squares made from what is above and before them (§7.11.2).
#![expect(clippy::similar_names, reason = "a place in a plane")]

use crate::tables::{
    DR_INTRA_DERIVATIVE, INTRA_EDGE_KERNEL, INTRA_FILTER_TAPS, MODE_TO_ANGLE, SM_WEIGHTS_TX_4X4,
    SM_WEIGHTS_TX_8X8, SM_WEIGHTS_TX_16X16, SM_WEIGHTS_TX_32X32, SM_WEIGHTS_TX_64X64,
};
use crate::tile::{D67_PRED, DC_PRED, V_PRED, at};

/// A plane's samples: rows of `stride`, as many as whole squares of 128 have, so that what goes past the frame's edge
/// has room. Or as much of them as a tile has; places are those of the frame all the same.
pub(crate) struct Plane {
    pub(crate) samples: Vec<u16>,
    pub(crate) stride: usize,
    /// How many samples before the first of these the first of the frame would be: 0 if all are here.
    pub(crate) before: usize,
    /// How many of the frame's columns and rows are in blocks.
    pub(crate) wide: usize,
    pub(crate) high: usize,
}

impl Plane {
    /// One without samples.
    pub(crate) const NONE: Self =
        Self { samples: Vec::new(), stride: 0, before: 0, wide: 0, high: 0 };

    /// Where a sample is.
    fn place(&self, x: usize, y: usize) -> usize {
        y.wrapping_mul(self.stride).wrapping_add(x).wrapping_sub(self.before)
    }

    pub(crate) fn sample(&self, x: usize, y: usize) -> u16 {
        at(&self.samples, self.place(x, y))
    }

    /// What there is of a row, from a sample on; and then what comes after it.
    fn line(&self, (x, y): (usize, usize)) -> &[u16] {
        self.samples.get(self.place(x, y)..).unwrap_or_default()
    }

    /// Takes so many samples of a tile, from a place on. (Those past its end may be others' places.)
    pub(crate) fn take(
        &mut self,
        part: &Self,
        (x, y): (usize, usize),
        (wide, high): (usize, usize),
    ) {
        let from = part.samples.get(part.place(x, y)..).unwrap_or_default();
        let rows = self.rows(x, y, wide).take(high).zip(from.chunks(part.stride.max(1)));
        for (row, own) in rows {
            row.iter_mut().zip(own).for_each(|(slot, v)| *slot = *v);
        }
    }

    /// Its first so many columns and rows, without what is after them.
    pub(crate) fn cut(mut self, wide: usize, high: usize) -> Vec<u16> {
        if self.stride > wide {
            for row in 1..high {
                let (to, from) = (row.wrapping_mul(wide), row.wrapping_mul(self.stride));
                if let Some((first, last)) = self.samples.split_at_mut_checked(from)
                    && let Some(slots) = first.get_mut(to..to.wrapping_add(wide))
                {
                    slots.iter_mut().zip(last).for_each(|(slot, v)| *slot = *v);
                    continue;
                }
                // (The first rows are partly where they are to be.)
                for i in 0..wide {
                    let v = at(&self.samples, from.wrapping_add(i));
                    if let Some(slot) = self.samples.get_mut(to.wrapping_add(i)) {
                        *slot = v;
                    }
                }
            }
        }
        self.samples.truncate(wide.saturating_mul(high));
        self.samples
    }

    /// From a sample on.
    pub(crate) fn from(&mut self, x: usize, y: usize) -> &mut [u16] {
        let place = self.place(x, y);
        self.samples.get_mut(place..).unwrap_or_default()
    }

    /// The rows of a square, `wide` long.
    pub(crate) fn rows(
        &mut self,
        x: usize,
        y: usize,
        wide: usize,
    ) -> impl Iterator<Item = &mut [u16]> {
        let stride = self.stride.max(1);
        self.from(x, y).chunks_mut(stride).map(move |row| row.get_mut(..wide).unwrap_or_default())
    }
}

/// What there is around a square.
#[derive(Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "four sides, each there or not")]
pub(crate) struct Around {
    pub(crate) left: bool,
    pub(crate) above: bool,
    pub(crate) above_right: bool,
    pub(crate) below_left: bool,
}

/// How a square is predicted.
#[derive(Clone, Copy)]
pub(crate) struct Way {
    pub(crate) mode: u8,
    pub(crate) angle: i8,
    pub(crate) filter: Option<u8>,
    /// Edges are made smoother first, if they are, and whether what is around the block is smooth.
    pub(crate) edges: Option<bool>,
}

/// Samples along an edge; the first is the corner's, or the one before that when there are twice as many.
struct Edge {
    all: [i16; ALL],
}

/// The most there are: 64 at each side, and some room before and after them.
const ALL: usize = FIRST + 128 + 16;

/// Where the first after the corner is.
const FIRST: usize = 16;

impl Edge {
    fn get(&self, i: isize) -> i32 {
        at::<i16>(&self.all, FIRST.wrapping_add_signed(i)).into()
    }

    fn corner(&self) -> i32 {
        self.get(-1)
    }

    /// Takes a run of samples, and the last of it again up to a length.
    fn take(&mut self, count: usize, run: impl Iterator<Item = u16>) {
        let mut last = 0i16;
        let mut slots = self.all.iter_mut().skip(FIRST).take(count);
        for (v, slot) in run.zip(slots.by_ref()) {
            // (Samples have 12 bits at most.)
            last = v.cast_signed();
            *slot = last;
        }
        slots.for_each(|slot| *slot = last);
    }

    fn after(&self) -> &[i16] {
        self.all.get(FIRST..).unwrap_or_default()
    }

    /// §7.11.2.12: the first `count`, with the corner, made smoother.
    fn smooth(&mut self, count: usize, strength: usize) {
        let Some(kernel) = strength.checked_sub(1).and_then(|which| INTRA_EDGE_KERNEL.get(which))
        else {
            return;
        };
        let copy = self.all;
        let from = FIRST.wrapping_sub(1);
        for i in 1..count {
            let sum = kernel.iter().enumerate().fold(0i32, |sum, (j, &much)| {
                let k = i.wrapping_add(j).saturating_sub(2).min(count.wrapping_sub(1));
                let v = at::<i16>(&copy, from.wrapping_add(k));
                sum.wrapping_add(i32::from(much).wrapping_mul(v.into()))
            });
            if let Some(slot) = self.all.get_mut(from.wrapping_add(i)) {
                *slot = edge(sum.wrapping_add(8).wrapping_shr(4));
            }
        }
    }

    /// §7.11.2.11: twice as many.
    fn double(&mut self, count: usize, white: i32) {
        let copy = self.all;
        let from = FIRST.wrapping_sub(1);
        let last = count;
        let get = |i: isize| {
            let i = i.max(0).min(last.cast_signed()).cast_unsigned();
            i32::from(at::<i16>(&copy, from.wrapping_add(i)))
        };
        if let Some(slot) = self.all.get_mut(FIRST.wrapping_sub(2)) {
            *slot = edge(get(0));
        }
        for i in 0..count {
            let k = i.cast_signed();
            let near = get(k).wrapping_add(get(k.wrapping_add(1))).wrapping_mul(9);
            let far = get(k.wrapping_sub(1)).wrapping_add(get(k.wrapping_add(2)));
            let between = near.wrapping_sub(far).wrapping_add(8).wrapping_shr(4).max(0).min(white);
            let two = self.all.get_mut(FIRST.wrapping_add(i.wrapping_mul(2)).wrapping_sub(1)..);
            if let Some([a, b, ..]) = two {
                (*a, *b) = (edge(between), edge(get(k.wrapping_add(1))));
            }
        }
    }
}

/// §7.11.2.9.
fn strength(sides: usize, smooth: bool, far: i32) -> usize {
    let far = far.wrapping_abs();
    let over = |steps: &[(i32, usize)]| {
        steps.iter().rev().find(|step| far >= step.0).map_or(0, |step| step.1)
    };
    match (smooth, sides) {
        (false, ..=8) => over(&[(56, 1)]),
        (false, ..=16) => over(&[(40, 1)]),
        (false, ..=24) => over(&[(8, 1), (16, 2), (32, 3)]),
        (false, ..=32) => over(&[(0, 1), (4, 2), (32, 3)]),
        (true, ..=8) => over(&[(40, 1), (64, 2)]),
        (true, ..=16) => over(&[(20, 1), (48, 2)]),
        (true, ..=24) => over(&[(4, 3)]),
        _ => 3,
    }
}

/// §7.11.2.10.
fn doubled(sides: usize, smooth: bool, far: i32) -> bool {
    (1..40).contains(&far.wrapping_abs()) && sides <= if smooth { 8 } else { 16 }
}

fn weights(log2: u32) -> &'static [u8] {
    match log2 {
        2 => &SM_WEIGHTS_TX_4X4,
        3 => &SM_WEIGHTS_TX_8X8,
        4 => &SM_WEIGHTS_TX_16X16,
        5 => &SM_WEIGHTS_TX_32X32,
        _ => &SM_WEIGHTS_TX_64X64,
    }
}

/// A sample of an edge: it has 12 bits at most.
fn edge(v: i32) -> i16 {
    i16::try_from(v).unwrap_or(0)
}

fn sample(v: i32) -> u16 {
    u16::try_from(v).unwrap_or(0)
}

/// `predict_intra`: a square at `x` and `y`, its sides as powers of two.
#[inline(always)]
#[expect(
    clippy::inline_always,
    reason = "called for each transform: 1% of the instructions of a picture (2026-12-24); `inline` alone does nothing"
)]
pub(crate) fn intra(
    plane: &mut Plane,
    (x, y): (usize, usize),
    (wide_log2, high_log2): (u32, u32),
    around: Around,
    way: Way,
    depth: u8,
) {
    let (wide, high) = (1usize.wrapping_shl(wide_log2), 1usize.wrapping_shl(high_log2));
    let sides = wide.wrapping_add(high);
    let middle = 1i32.wrapping_shl(u32::from(depth).wrapping_sub(1));
    let white = middle.wrapping_mul(2).wrapping_sub(1);
    let (before_x, before_y) = (x.wrapping_sub(1), y.wrapping_sub(1));
    let mut above = Edge { all: [0; ALL] };
    let mut left = Edge { all: [0; ALL] };
    // Where there is nothing it is as the nearest there is, or the middle of all levels.
    let lone = match (around.above, around.left) {
        (true, _) => i32::from(plane.sample(x, before_y)),
        (_, true) => i32::from(plane.sample(before_x, y)),
        _ => middle,
    };
    let there = |more: bool, side: usize, from: usize, end: usize| {
        let far = if more { side.wrapping_mul(2) } else { side };
        end.min(from.wrapping_add(far)).wrapping_sub(from).wrapping_sub(1)
    };
    let last = there(around.above_right, wide, x, plane.wide);
    if around.above {
        let row = plane.samples.get(plane.place(x, before_y)..).unwrap_or_default();
        above.take(sides, row.iter().copied().take(last.wrapping_add(1)));
    } else {
        let v = if around.left { lone } else { middle.wrapping_sub(1) };
        above.take(sides, std::iter::once(sample(v)));
    }
    let last = there(around.below_left, high, y, plane.high);
    if around.left {
        let column = plane.samples.get(plane.place(before_x, y)..).unwrap_or_default();
        let column = column.iter().step_by(plane.stride.max(1));
        left.take(sides, column.copied().take(last.wrapping_add(1)));
    } else {
        let v = if around.above { lone } else { middle.wrapping_add(1) };
        left.take(sides, std::iter::once(sample(v)));
    }
    let corner =
        if around.above && around.left { plane.sample(before_x, before_y).into() } else { lone };
    let corner_edge = edge(corner);
    for edge in [&mut above, &mut left] {
        edge.all[FIRST - 1] = corner_edge;
    }
    if let Some(filter) = way.filter {
        return filtered(plane, (x, y), (wide, high), (&above, &left), (filter, white));
    }
    match way.mode {
        V_PRED..=D67_PRED => {
            let ends = (plane.wide.wrapping_sub(x).min(wide), plane.high.wrapping_sub(y).min(high));
            directed(
                plane,
                (x, y),
                (wide, high),
                (&mut above, &mut left),
                (around, way, white, ends),
            );
        }
        DC_PRED => {
            let sum = |edge: &Edge, count: usize| {
                edge.after().iter().take(count).fold(0i32, |sum, &v| sum.wrapping_add(v.into()))
            };
            let (sum, count) = match (around.above, around.left) {
                (true, true) => (sum(&above, wide).wrapping_add(sum(&left, high)), sides),
                (true, false) => (sum(&above, wide), wide),
                (false, true) => (sum(&left, high), high),
                (false, false) => (middle, 1),
            };
            let count = i32::try_from(count).unwrap_or(1).max(1);
            let v = sample(sum.wrapping_add(count / 2).checked_div(count).unwrap_or(0));
            plane.rows(x, y, wide).take(high).for_each(|row| row.fill(v));
        }
        9..=11 => smooth(plane, (x, y), (wide_log2, high_log2), (&above, &left), way.mode),
        _ => {
            // The nearest of three to what goes on from them evenly.
            let corner = corner_edge;
            for (row, &first) in plane.rows(x, y, wide).zip(left.after()).take(high) {
                let to_top = first.wrapping_sub(corner).wrapping_abs();
                for (slot, &top) in row.iter_mut().zip(above.after()) {
                    let to_first = top.wrapping_sub(corner).wrapping_abs();
                    let to_corner = top
                        .wrapping_sub(corner)
                        .wrapping_add(first)
                        .wrapping_sub(corner)
                        .wrapping_abs();
                    let other = if to_top <= to_corner { top } else { corner };
                    let is_first = to_first <= to_top && to_first <= to_corner;
                    *slot = if is_first { first } else { other }.cast_unsigned();
                }
            }
        }
    }
}

/// §7.11.2.3: four by two samples at a time, from seven around them.
fn filtered(
    plane: &mut Plane,
    (x, y): (usize, usize),
    (wide, high): (usize, usize),
    (above, left): (&Edge, &Edge),
    (filter, white): (u8, i32),
) {
    let taps = INTRA_FILTER_TAPS.get(usize::from(filter)).copied().unwrap_or_default();
    // The row above, from its corner on, and the two that are made.
    let mut before = [0i32; 33];
    for (slot, v) in before.iter_mut().zip(above.all.iter().skip(FIRST - 1)) {
        *slot = i32::from(*v);
    }
    let mut rows = plane.rows(x, y, wide);
    for down in (0..high.cast_signed()).step_by(2) {
        let mut made = [[0i32; 33]; 2];
        for (row, slots) in (0isize..2).zip(&mut made) {
            slots[0] = left.get(down.wrapping_add(row));
        }
        for across in (0..wide).step_by(4) {
            let mut near = [0i32; 7];
            let top = before.iter().skip(across).take(5);
            near.iter_mut().zip(top).for_each(|(slot, &v)| *slot = v);
            (near[5], near[6]) = (at(&made[0], across), at(&made[1], across));
            for (i, taps) in (0..8usize).zip(&taps) {
                let sum = taps.iter().zip(near).fold(0i32, |sum, (&much, v)| {
                    sum.wrapping_add(i32::from(much).wrapping_mul(v))
                });
                let size = sum.wrapping_abs().wrapping_add(8).wrapping_shr(4);
                let v = if sum < 0 { size.wrapping_neg() } else { size }.max(0).min(white);
                let row = made.get_mut(i / 4);
                let col = across.wrapping_add(i % 4).wrapping_add(1);
                if let Some(slot) = row.and_then(|own| own.get_mut(col)) {
                    *slot = v;
                }
            }
        }
        for (own, row) in made.iter().zip(rows.by_ref()) {
            row.iter_mut().zip(own.iter().skip(1)).for_each(|(slot, &v)| *slot = sample(v));
        }
        before = made[1];
    }
}

/// §7.11.2.6: from the edges to the last sample of each, both ways (9), down (10) or across.
fn smooth(
    plane: &mut Plane,
    (x, y): (usize, usize),
    (wide_log2, high_log2): (u32, u32),
    (above, left): (&Edge, &Edge),
    mode: u8,
) {
    let (wide, high) = (1usize.wrapping_shl(wide_log2), 1usize.wrapping_shl(high_log2));
    let (across, down) = (weights(wide_log2), weights(high_log2));
    let last = at::<i16>(above.after(), wide.wrapping_sub(1));
    let bottom = at::<i16>(left.after(), high.wrapping_sub(1));
    // (Weights are of 256.)
    let mix = |much: i16, near: i16, far: i16| {
        let far = i32::from(256i16.wrapping_sub(much)).wrapping_mul(far.into());
        i32::from(much).wrapping_mul(near.into()).wrapping_add(far)
    };
    for ((row, &much), &first) in plane.rows(x, y, wide).zip(down).zip(left.after()).take(high) {
        let much = i16::from(much);
        let slots = row.iter_mut().zip(above.after()).zip(across);
        match mode {
            9 => slots.for_each(|((slot, &top), &own)| {
                let both = mix(much, top, bottom).wrapping_add(mix(own.into(), first, last));
                *slot = sample(both.wrapping_add(256).wrapping_shr(9));
            }),
            10 => slots.for_each(|((slot, &top), _)| {
                *slot = sample(mix(much, top, bottom).wrapping_add(128).wrapping_shr(8));
            }),
            _ => slots.for_each(|((slot, _), &own)| {
                *slot = sample(mix(own.into(), first, last).wrapping_add(128).wrapping_shr(8));
            }),
        }
    }
}

/// §7.11.2.4: along a direction.
#[expect(clippy::too_many_lines, reason = "a way for each side, one after the other")]
fn directed(
    plane: &mut Plane,
    (x, y): (usize, usize),
    (wide, high): (usize, usize),
    (above, left): (&mut Edge, &mut Edge),
    (around, way, white, ends): (Around, Way, i32, (usize, usize)),
) {
    let angle = i32::from(at::<u8>(&MODE_TO_ANGLE, way.mode))
        .wrapping_add(i32::from(way.angle).wrapping_mul(3));
    let sides = wide.wrapping_add(high);
    let (mut above_twice, mut left_twice) = (0u32, 0u32);
    if let Some(smooth) = way.edges.filter(|_| angle != 90 && angle != 180) {
        let (from_top, from_left) = (angle.wrapping_sub(90), angle.wrapping_sub(180));
        if angle > 90 && angle < 180 && sides >= 24 {
            let near = left.get(0).wrapping_add(above.get(0)).wrapping_mul(5);
            let corner =
                near.wrapping_add(above.corner().wrapping_mul(6)).wrapping_add(8).wrapping_shr(4);
            let corner = edge(corner);
            for edge in [&mut *above, &mut *left] {
                edge.all[FIRST - 1] = corner;
            }
        }
        if around.above {
            let count = ends.0.wrapping_add(if angle < 90 { high } else { 0 }).wrapping_add(1);
            above.smooth(count, strength(sides, smooth, from_top));
        }
        if around.left {
            let count = ends.1.wrapping_add(if angle > 180 { wide } else { 0 }).wrapping_add(1);
            left.smooth(count, strength(sides, smooth, from_left));
        }
        if doubled(sides, smooth, from_top) {
            above_twice = 1;
            above.double(wide.wrapping_add(if angle < 90 { high } else { 0 }), white);
        }
        if doubled(sides, smooth, from_left) {
            left_twice = 1;
            left.double(high.wrapping_add(if angle > 180 { wide } else { 0 }), white);
        }
    }
    let step = |angle: i32| {
        i32::from(at::<u16>(&DR_INTRA_DERIVATIVE, usize::try_from(angle).unwrap_or(0)))
    };
    let place = |v: i32| isize::try_from(v).unwrap_or(0);
    // Between two samples of an edge, so many 32nds from the first.
    let mix = |a: i16, b: i16, part: i16| {
        let a = i32::from(a).wrapping_mul(32i16.wrapping_sub(part).into());
        let sum = a.wrapping_add(i32::from(b).wrapping_mul(part.into()));
        sample(sum.wrapping_add(16).wrapping_shr(5))
    };
    // So many 64ths from the beginning of an edge: which sample that is after, and how far.
    let split = |far: i32, twice: u32| {
        let part = far.wrapping_shl(twice).wrapping_shr(1) & 31;
        (far.wrapping_shr(6u32.wrapping_sub(twice)), i16::try_from(part).unwrap_or(0))
    };
    let between = |edge: &Edge, (base, part): (i32, i16)| {
        let which = FIRST.wrapping_add_signed(place(base));
        let two = edge.all.get(which..).and_then(<[i16]>::first_chunk::<2>);
        two.map_or(0, |&[a, b]| mix(a, b, part))
    };
    let rows = (0i32..64).zip(plane.rows(x, y, wide)).take(high);
    match angle {
        90 => rows.for_each(|(_, row)| {
            row.iter_mut().zip(above.after()).for_each(|(slot, &v)| *slot = v.cast_unsigned());
        }),
        180 => rows.zip(left.after()).for_each(|((_, row), &v)| row.fill(v.cast_unsigned())),
        ..90 => {
            let dx = step(angle);
            let most = sides.wrapping_sub(1).wrapping_shl(above_twice);
            let end = sample(above.get(most.cast_signed()));
            for (i, row) in rows {
                let (base, part) = split(i.wrapping_add(1).wrapping_mul(dx), above_twice);
                let base = usize::try_from(base).unwrap_or(0).min(most);
                // (After the last there is only that.)
                let count = most.wrapping_sub(base).div_ceil(1usize.wrapping_shl(above_twice));
                let own = above.after().get(base..).unwrap_or_default();
                let two = own.iter().zip(own.iter().skip(1));
                let count = count.min(row.len());
                let Some((made, rest)) = row.split_at_mut_checked(count) else { continue };
                if above_twice == 0 {
                    made.iter_mut().zip(two).for_each(|(slot, (&a, &b))| *slot = mix(a, b, part));
                } else {
                    let two = two.step_by(2);
                    made.iter_mut().zip(two).for_each(|(slot, (&a, &b))| *slot = mix(a, b, part));
                }
                rest.fill(end);
            }
        }
        91..180 => {
            let (dx, dy) = (step(180i32.wrapping_sub(angle)), step(angle.wrapping_sub(90)));
            let least = 1i32.wrapping_shl(above_twice).wrapping_neg();
            for (i, row) in rows {
                for (j, slot) in (0i32..64).zip(row) {
                    let far = j.wrapping_mul(64).wrapping_sub(i.wrapping_add(1).wrapping_mul(dx));
                    let own = split(far, above_twice);
                    *slot = if own.0 >= least {
                        between(above, own)
                    } else {
                        let far =
                            i.wrapping_mul(64).wrapping_sub(j.wrapping_add(1).wrapping_mul(dy));
                        between(left, split(far, left_twice))
                    };
                }
            }
        }
        _ => {
            let dy = step(270i32.wrapping_sub(angle));
            let mut places = [(0i32, 0i16); 64];
            for (j, slot) in (1i32..=64).zip(&mut places) {
                *slot = split(j.wrapping_mul(dy), left_twice);
            }
            for (i, row) in rows {
                let more = i.wrapping_shl(left_twice);
                for (slot, &(base, part)) in row.iter_mut().zip(&places) {
                    *slot = between(left, (base.wrapping_add(more), part));
                }
            }
        }
    }
}

/// How much room there is for the light that a transform of colours follows, which has 32 by 32 samples at most.
pub(crate) const LIGHT: usize = 32 * 32;

/// §7.11.5: colours changed by how far light is from its average here.
pub(crate) fn from_light(
    (light, plane): (&Plane, &mut Plane),
    (x, y): (usize, usize),
    (wide_log2, high_log2): (u32, u32),
    ((halved_x, halved_y), ends): ((u32, u32), (usize, usize)),
    (much, depth, room): (i8, u8, &mut [u16]),
) {
    let (wide, high) = (1usize.wrapping_shl(wide_log2), 1usize.wrapping_shl(high_log2));
    let white = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
    // (Of 12 bits, eight times: they have 15.)
    let Some(all) = room.get_mut(..wide.wrapping_mul(high)) else { return };
    let mut sum = 0i32;
    let shift = 3u32.wrapping_sub(halved_x).wrapping_sub(halved_y);
    let (step_x, step_y) = (1usize.wrapping_shl(halved_x), 1usize.wrapping_shl(halved_y));
    // After the last that is there each is as that one: of columns, and of rows.
    let last = (ends.0.wrapping_sub(step_x), ends.1.wrapping_sub(step_y));
    let from = x.wrapping_shl(halved_x).min(last.0);
    let there = last.0.wrapping_sub(from).wrapping_shr(halved_x).wrapping_add(1).min(wide);
    for (i, row) in (0..high).zip(all.chunks_exact_mut(wide.max(1))) {
        let own_y = y.wrapping_add(i).wrapping_shl(halved_y).min(last.1);
        let line = |down: usize| light.line((from, own_y.wrapping_add(down)));
        let (row, rest) = row.split_at_mut_checked(there).unwrap_or_default();
        let (top, below) = (line(0), line(1));
        match (halved_x, halved_y) {
            (0, _) => {
                row.iter_mut().zip(top).for_each(|(slot, v)| *slot = v.wrapping_shl(shift));
            }
            (_, 0) => {
                for (slot, [a, b]) in row.iter_mut().zip(top.as_chunks().0) {
                    *slot = a.wrapping_add(*b).wrapping_shl(shift);
                }
            }
            _ => {
                let pairs = top.as_chunks().0.iter().zip(below.as_chunks().0);
                for (slot, ([a, b], [c, d])) in row.iter_mut().zip(pairs) {
                    let v = a.wrapping_add(*b).wrapping_add(*c).wrapping_add(*d);
                    *slot = v.wrapping_shl(shift);
                }
            }
        }
        let last = row.last().copied().unwrap_or(0);
        rest.fill(last);
        let own = row.iter().chain(rest.iter());
        sum = own.fold(sum, |sum, v| sum.wrapping_add((*v).into()));
    }
    let bits = wide_log2.wrapping_add(high_log2);
    let average = sum.wrapping_add(1i32.wrapping_shl(bits) / 2).wrapping_shr(bits);
    for (row, own) in plane.rows(x, y, wide).zip(all.chunks_exact(wide.max(1))) {
        for (slot, &v) in row.iter_mut().zip(own) {
            let far = i32::from(v).wrapping_sub(average).wrapping_mul(much.into());
            let size = far.wrapping_abs().wrapping_add(32).wrapping_shr(6);
            let far = if far < 0 { size.wrapping_neg() } else { size };
            *slot = sample(i32::from(*slot).wrapping_add(far).max(0).min(white));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Around, Plane, Way, intra};

    /// The largest square, at 45 degrees: each sample is one of the row above, up to the last of 128 (§7.11.2.4).
    #[test]
    fn a_square_of_64_uses_an_edge_of_128() {
        const SIDE: u16 = 129;
        let row_above = 0..SIDE;
        let samples = row_above.chain((SIDE..SIDE * SIDE).map(|_| 0)).collect();
        let side = usize::from(SIDE);
        let mut plane = Plane { samples, stride: side, before: 0, wide: side, high: side };
        let around = Around { left: true, above: true, above_right: true, below_left: true };
        let way = Way { mode: 3, angle: 0, filter: None, edges: None };
        intra(&mut plane, (1, 1), (6, 6), around, way, 8);
        for (y, row) in (1u16..).zip(plane.rows(1, 1, 64).take(64)) {
            assert!(row.iter().copied().eq((1..65).map(|x| x + y)), "{y}: {row:?}");
        }
    }
}
