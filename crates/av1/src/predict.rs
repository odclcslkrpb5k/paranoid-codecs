//! Squares made from what is above and before them (§7.11.2).
#![expect(clippy::similar_names, reason = "a place in a plane")]

use crate::tables::{
    DR_INTRA_DERIVATIVE, INTRA_EDGE_KERNEL, INTRA_FILTER_TAPS, MODE_TO_ANGLE, SM_WEIGHTS_TX_4X4,
    SM_WEIGHTS_TX_8X8, SM_WEIGHTS_TX_16X16, SM_WEIGHTS_TX_32X32, SM_WEIGHTS_TX_64X64,
};
use crate::tile::{D67_PRED, DC_PRED, V_PRED, at};

/// A plane's samples: rows of `stride`, as many as whole squares of 128 have, so that what goes past the frame's edge
/// has room.
pub(crate) struct Plane {
    pub(crate) samples: Vec<u16>,
    pub(crate) stride: usize,
    /// How many of its columns and rows are in blocks of the frame.
    pub(crate) wide: usize,
    pub(crate) high: usize,
}

impl Plane {
    pub(crate) fn sample(&self, x: usize, y: usize) -> u16 {
        at(&self.samples, y.wrapping_mul(self.stride).wrapping_add(x))
    }

    /// Its first so many columns and rows, without what is after them.
    pub(crate) fn cut(mut self, wide: usize, high: usize) -> Vec<u16> {
        if self.stride > wide {
            let mut col = 0usize;
            self.samples.retain(|_| {
                let kept = col < wide;
                col = if col.wrapping_add(1) < self.stride { col.wrapping_add(1) } else { 0 };
                kept
            });
        }
        self.samples.truncate(wide.saturating_mul(high));
        self.samples
    }

    /// From a sample on.
    pub(crate) fn from(&mut self, x: usize, y: usize) -> &mut [u16] {
        self.samples.get_mut(y.wrapping_mul(self.stride).wrapping_add(x)..).unwrap_or_default()
    }

    /// The rows of a square, `wide` long.
    pub(crate) fn rows(
        &mut self,
        x: usize,
        y: usize,
        wide: usize,
    ) -> impl Iterator<Item = &mut [u16]> {
        let stride = self.stride.max(1);
        self.from(0, y)
            .chunks_mut(stride)
            .map(move |row| row.get_mut(x..x.saturating_add(wide)).unwrap_or_default())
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
    all: [i32; 288],
}

/// Where the first after the corner is.
const FIRST: usize = 16;

impl Edge {
    fn get(&self, i: isize) -> i32 {
        at(&self.all, FIRST.wrapping_add_signed(i))
    }

    fn corner(&self) -> i32 {
        self.get(-1)
    }

    fn after(&self) -> &[i32] {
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
                sum.wrapping_add(i32::from(much).wrapping_mul(at(&copy, from.wrapping_add(k))))
            });
            if let Some(slot) = self.all.get_mut(from.wrapping_add(i)) {
                *slot = sum.wrapping_add(8).wrapping_shr(4);
            }
        }
    }

    /// §7.11.2.11: twice as many.
    fn double(&mut self, count: usize, white: i32) {
        let copy = self.all;
        let from = FIRST.wrapping_sub(1);
        let last = count;
        let get = |i: isize| {
            at::<i32>(&copy, from.wrapping_add(i.max(0).min(last.cast_signed()).cast_unsigned()))
        };
        if let Some(slot) = self.all.get_mut(FIRST.wrapping_sub(2)) {
            *slot = get(0);
        }
        for i in 0..count {
            let k = i.cast_signed();
            let near = get(k).wrapping_add(get(k.wrapping_add(1))).wrapping_mul(9);
            let far = get(k.wrapping_sub(1)).wrapping_add(get(k.wrapping_add(2)));
            let between = near.wrapping_sub(far).wrapping_add(8).wrapping_shr(4).max(0).min(white);
            let two = self.all.get_mut(FIRST.wrapping_add(i.wrapping_mul(2)).wrapping_sub(1)..);
            if let Some([a, b, ..]) = two {
                (*a, *b) = (between, get(k.wrapping_add(1)));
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

fn sample(v: i32) -> u16 {
    u16::try_from(v).unwrap_or(0)
}

/// `predict_intra`: a square at `x` and `y`, its sides as powers of two.
#[expect(clippy::too_many_lines, reason = "a way for each mode, one after the other")]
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
    let mut above = Edge { all: [0; 288] };
    let mut left = Edge { all: [0; 288] };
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
    for (i, slot) in above.all.iter_mut().skip(FIRST).take(sides).enumerate() {
        *slot = match (around.above, around.left) {
            (true, _) => plane.sample(x.wrapping_add(i.min(last)), before_y).into(),
            (_, true) => lone,
            _ => middle.wrapping_sub(1),
        };
    }
    let last = there(around.below_left, high, y, plane.high);
    for (i, slot) in left.all.iter_mut().skip(FIRST).take(sides).enumerate() {
        *slot = match (around.left, around.above) {
            (true, _) => plane.sample(before_x, y.wrapping_add(i.min(last))).into(),
            (_, true) => lone,
            _ => middle.wrapping_add(1),
        };
    }
    let corner =
        if around.above && around.left { plane.sample(before_x, before_y).into() } else { lone };
    for edge in [&mut above, &mut left] {
        edge.all[FIRST - 1] = corner;
    }
    if let Some(filter) = way.filter {
        return filtered(plane, (x, y), (wide, high), (&above, &left), (filter, white));
    }
    match way.mode {
        V_PRED..=D67_PRED => {
            let ends = (plane.wide.wrapping_sub(x).min(wide), plane.high.wrapping_sub(y).min(high));
            directed(plane, (x, y), (wide, high), (above, left), (around, way, white, ends));
        }
        DC_PRED => {
            let sum = |edge: &Edge, count: usize| {
                edge.after().iter().take(count).fold(0i32, |sum, v| sum.wrapping_add(*v))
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
        9..=11 => {
            let (across, down) = (weights(wide_log2), weights(high_log2));
            let (last, bottom) = (
                at::<i32>(above.after(), wide.wrapping_sub(1)),
                at::<i32>(left.after(), high.wrapping_sub(1)),
            );
            let mix = |much: u8, near: i32, far: i32| {
                let much = i32::from(much);
                much.wrapping_mul(near).wrapping_add(256i32.wrapping_sub(much).wrapping_mul(far))
            };
            for ((row, &much), &first) in
                plane.rows(x, y, wide).zip(down).zip(left.after()).take(high)
            {
                for ((slot, &top), &own) in row.iter_mut().zip(above.after()).zip(across) {
                    *slot = sample(match way.mode {
                        9 => mix(much, top, bottom)
                            .wrapping_add(mix(own, first, last))
                            .wrapping_add(256)
                            .wrapping_shr(9),
                        10 => mix(much, top, bottom).wrapping_add(128).wrapping_shr(8),
                        _ => mix(own, first, last).wrapping_add(128).wrapping_shr(8),
                    });
                }
            }
        }
        _ => {
            // The nearest of three to what goes on from them evenly.
            for (row, &first) in plane.rows(x, y, wide).zip(left.after()).take(high) {
                for (slot, &top) in row.iter_mut().zip(above.after()) {
                    let base = top.wrapping_add(first).wrapping_sub(corner);
                    let far = |v: i32| base.wrapping_sub(v).wrapping_abs();
                    let (to_first, to_top, to_corner) = (far(first), far(top), far(corner));
                    *slot = sample(if to_first <= to_top && to_first <= to_corner {
                        first
                    } else if to_top <= to_corner {
                        top
                    } else {
                        corner
                    });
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
    let mut made = [[0i32; 32]; 32];
    for down in (0..high).step_by(2) {
        for across in (0..wide).step_by(4) {
            let mut near = [0i32; 7];
            for (i, slot) in near.iter_mut().enumerate() {
                *slot = if i < 5 {
                    let col = across.wrapping_add(i);
                    match (down, col) {
                        (0, col) => above.get(col.cast_signed().wrapping_sub(1)),
                        (row, 0) => left.get(row.cast_signed().wrapping_sub(1)),
                        (row, col) => made
                            .get(row.wrapping_sub(1))
                            .map_or(0, |own| at(own, col.wrapping_sub(1))),
                    }
                } else {
                    let row = down.wrapping_add(i).wrapping_sub(5);
                    match across {
                        0 => left.get(row.cast_signed()),
                        col => made.get(row).map_or(0, |own| at(own, col.wrapping_sub(1))),
                    }
                };
            }
            for (i, taps) in taps.iter().enumerate() {
                let sum = taps.iter().zip(near).fold(0i32, |sum, (&much, v)| {
                    sum.wrapping_add(i32::from(much).wrapping_mul(v))
                });
                let size = sum.wrapping_abs().wrapping_add(8).wrapping_shr(4);
                let v = if sum < 0 { size.wrapping_neg() } else { size }.max(0).min(white);
                let row = made.get_mut(down.wrapping_add(i / 4));
                if let Some(slot) = row.and_then(|own| own.get_mut(across.wrapping_add(i % 4))) {
                    *slot = v;
                }
            }
        }
    }
    for (row, own) in plane.rows(x, y, wide).zip(&made).take(high) {
        row.iter_mut().zip(own).for_each(|(slot, &v)| *slot = sample(v));
    }
}

/// §7.11.2.4: along a direction.
fn directed(
    plane: &mut Plane,
    (x, y): (usize, usize),
    (wide, high): (usize, usize),
    (mut above, mut left): (Edge, Edge),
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
            for edge in [&mut above, &mut left] {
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
    let number = |v: usize| i32::try_from(v).unwrap_or(0);
    let place = |v: i32| isize::try_from(v).unwrap_or(0);
    // Between two samples of an edge, so many 64ths from its beginning.
    let between = |edge: &Edge, far: i32, twice: u32, more: i32| {
        let base = far.wrapping_shr(6u32.wrapping_sub(twice)).wrapping_add(more);
        let part = far.wrapping_shl(twice).wrapping_shr(1) & 31;
        let (a, b) = (edge.get(place(base)), edge.get(place(base.wrapping_add(1))));
        let sum = a.wrapping_mul(32i32.wrapping_sub(part)).wrapping_add(b.wrapping_mul(part));
        sample(sum.wrapping_add(16).wrapping_shr(5))
    };
    let (dx, dy) = match angle {
        ..=90 => (step(angle), 0),
        91..180 => (step(180i32.wrapping_sub(angle)), step(angle.wrapping_sub(90))),
        _ => (0, step(270i32.wrapping_sub(angle))),
    };
    let most = number(sides.wrapping_sub(1)).wrapping_shl(above_twice);
    for (i, row) in plane.rows(x, y, wide).enumerate().take(high) {
        let i = number(i);
        for (j, slot) in row.iter_mut().enumerate() {
            let j = number(j);
            *slot = match angle {
                ..90 => {
                    let far = i.wrapping_add(1).wrapping_mul(dx);
                    let more = j.wrapping_shl(above_twice);
                    let base = far.wrapping_shr(6u32.wrapping_sub(above_twice)).wrapping_add(more);
                    if base < most {
                        between(&above, far, above_twice, more)
                    } else {
                        sample(above.get(place(most)))
                    }
                }
                90 => sample(above.get(place(j))),
                91..180 => {
                    let far = j.wrapping_mul(64).wrapping_sub(i.wrapping_add(1).wrapping_mul(dx));
                    let base = far.wrapping_shr(6u32.wrapping_sub(above_twice));
                    if base >= 1i32.wrapping_shl(above_twice).wrapping_neg() {
                        between(&above, far, above_twice, 0)
                    } else {
                        let far =
                            i.wrapping_mul(64).wrapping_sub(j.wrapping_add(1).wrapping_mul(dy));
                        between(&left, far, left_twice, 0)
                    }
                }
                180 => sample(left.get(place(i))),
                _ => between(
                    &left,
                    j.wrapping_add(1).wrapping_mul(dy),
                    left_twice,
                    i.wrapping_shl(left_twice),
                ),
            };
        }
    }
}

/// §7.11.5: colours changed by how far light is from its average here.
pub(crate) fn from_light(
    (light, plane): (&Plane, &mut Plane),
    (x, y): (usize, usize),
    (wide_log2, high_log2): (u32, u32),
    ((halved_x, halved_y), ends): ((u32, u32), (usize, usize)),
    (much, depth): (i8, u8),
) {
    let (wide, high) = (1usize.wrapping_shl(wide_log2), 1usize.wrapping_shl(high_log2));
    let white = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
    let mut all = [[0i32; 32]; 32];
    let mut sum = 0i32;
    let shift = 3u32.wrapping_sub(halved_x).wrapping_sub(halved_y);
    let (step_x, step_y) = (1usize.wrapping_shl(halved_x), 1usize.wrapping_shl(halved_y));
    for (i, row) in all.iter_mut().enumerate().take(high) {
        let own_y = y.wrapping_add(i).wrapping_shl(halved_y).min(ends.1.wrapping_sub(step_y));
        for (j, slot) in row.iter_mut().enumerate().take(wide) {
            let own_x = x.wrapping_add(j).wrapping_shl(halved_x).min(ends.0.wrapping_sub(step_x));
            let mut v = 0i32;
            for down in 0..step_y {
                for across in 0..step_x {
                    v = v.wrapping_add(
                        light.sample(own_x.wrapping_add(across), own_y.wrapping_add(down)).into(),
                    );
                }
            }
            *slot = v.wrapping_shl(shift);
            sum = sum.wrapping_add(*slot);
        }
    }
    let bits = wide_log2.wrapping_add(high_log2);
    let average = sum.wrapping_add(1i32.wrapping_shl(bits) / 2).wrapping_shr(bits);
    for (row, own) in plane.rows(x, y, wide).zip(&all).take(high) {
        for (slot, &v) in row.iter_mut().zip(own) {
            let far = v.wrapping_sub(average).wrapping_mul(much.into());
            let size = far.wrapping_abs().wrapping_add(32).wrapping_shr(6);
            let far = if far < 0 { size.wrapping_neg() } else { size };
            *slot = sample(i32::from(*slot).wrapping_add(far).max(0).min(white));
        }
    }
}
