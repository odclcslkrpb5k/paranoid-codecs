//! The filter of edges between blocks (§8.7.2).

use crate::frame::Sample;
use crate::make::{ABOVE, Plane, Whole};
use crate::sets::Strengths;
use crate::{at, size};

/// How flat both sides are at most (`β′`), and by how much a sample changes at most (`tC′`), by how coarse steps are (Table 8-12).
const FLAT: [u8; 52] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18,
    20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46, 48, 50, 52, 54, 56, 58, 60, 62, 64,
];
/// `tC′`.
const CHANGE: [u8; 54] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3,
    3, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 8, 9, 10, 11, 13, 14, 16, 18, 20, 22, 24,
];

/// Steps of colours with half the columns and rows, by those of light, from 30 to 43 (Table 8-10).
const COLOUR: [u8; 14] = [29, 30, 31, 32, 33, 33, 34, 34, 35, 35, 36, 36, 37, 37];

/// How coarse steps of a colour are, by what follows from those of light.
pub(crate) fn colour_step(step: i32, halved: bool) -> i32 {
    match step {
        _ if !halved => step.min(51),
        ..30 => step,
        30..44 => at(&COLOUR, usize::try_from(step.wrapping_sub(30)).unwrap_or(0)).into(),
        _ => step.wrapping_sub(6),
    }
}

/// One edge of four samples (light) or some (colours).
struct Edge {
    /// Its first sample after it.
    from: usize,
    /// It is between rows, and not between columns.
    is_down: bool,
    stride: usize,
    /// How many samples there are along it.
    count: usize,
    flat: i32,
    change: i32,
    /// The samples before it, and after it, stay as they are.
    kept: (bool, bool),
    most: i32,
}

/// How many samples along an edge are filtered at a time.
const LONG: usize = 4;
/// Four before an edge, and four after it, of each line across it.
type Around = [Lanes; 8];

fn get<T: Sample>(samples: &[T], i: usize) -> i32 {
    at(samples, i).into()
}

fn load<T: Sample>(samples: &[T], edge: &Edge) -> Option<Around> {
    let mut all = [[0; LONG]; 8];
    if edge.is_down {
        let mut from = edge.from.wrapping_sub(edge.stride.wrapping_mul(4));
        for row in &mut all {
            let own = samples.get(from..)?.first_chunk::<LONG>()?;
            *row = own.map(Into::into);
            from = from.wrapping_add(edge.stride);
        }
    } else {
        let mut rows = [[0i32; 8]; LONG];
        let mut from = edge.from.wrapping_sub(4);
        for row in &mut rows {
            *row = samples.get(from..)?.first_chunk::<8>()?.map(Into::into);
            from = from.wrapping_add(edge.stride);
        }
        let [a, b, c, d] = &rows;
        for (to, (((a, b), c), d)) in all.iter_mut().zip(a.iter().zip(b).zip(c).zip(d)) {
            *to = [*a, *b, *c, *d];
        }
    }
    Some(all)
}

fn store<T: Sample>(samples: &mut [T], edge: &Edge, all: &Around) {
    if edge.is_down {
        let mut from = edge.from.wrapping_sub(edge.stride.wrapping_mul(3));
        for row in all.iter().skip(1).take(6) {
            let own = samples.get_mut(from..).and_then(|own| own.first_chunk_mut::<LONG>());
            let Some(own) = own else { return };
            *own = row.map(|own| T::near(own, edge.most));
            from = from.wrapping_add(edge.stride);
        }
    } else {
        let mut from = edge.from.wrapping_sub(4);
        for line in 0..LONG {
            let own = samples.get_mut(from..).and_then(|own| own.first_chunk_mut::<8>());
            let Some(own) = own else { return };
            for (to, row) in own.iter_mut().zip(all) {
                *to = T::near(at(row, line), edge.most);
            }
            from = from.wrapping_add(edge.stride);
        }
    }
}

/// §8.7.2.5.3, §8.7.2.5.7.
fn light<T: Sample>(samples: &mut [T], edge: &Edge) {
    let Edge { flat, change, .. } = *edge;
    let Some(p) = load(samples, edge) else { return };
    let bent = |a: &Lanes, b: &Lanes, c: &Lanes| {
        let of = |a: i32, b: i32, c: i32| a.wrapping_sub(b.wrapping_mul(2)).wrapping_add(c).abs();
        [of(a[0], b[0], c[0]), of(a[3], b[3], c[3])]
    };
    // (Only the first and the last line are looked at.)
    let (before, after) = (bent(&p[1], &p[2], &p[3]), bent(&p[6], &p[5], &p[4]));
    let (before_all, after_all) =
        (before[0].wrapping_add(before[1]), after[0].wrapping_add(after[1]));
    if before_all.wrapping_add(after_all) >= flat {
        return;
    }
    let is_strong = |line: usize, both: i32| {
        let far =
            |a: usize, b: usize| at(&at(&p, a), line).wrapping_sub(at(&at(&p, b), line)).abs();
        both.wrapping_mul(2) < flat.wrapping_shr(2)
            && far(0, 3).wrapping_add(far(4, 7)) < flat.wrapping_shr(3)
            && far(3, 4) < change.wrapping_mul(5).wrapping_add(1).wrapping_shr(1)
    };
    let side = flat.wrapping_add(flat.wrapping_shr(1)).wrapping_shr(3);
    let mut new = if is_strong(0, before[0].wrapping_add(after[0]))
        && is_strong(3, before[1].wrapping_add(after[1]))
    {
        strongly(&p, change)
    } else {
        weakly(&p, change, (before_all < side, after_all < side), edge.most)
    };
    if edge.kept.0 {
        new[..4].copy_from_slice(&p[..4]);
    }
    if edge.kept.1 {
        new[4..].copy_from_slice(&p[4..]);
    }
    store(samples, edge, &new);
}

type Lanes = [i32; LONG];

#[inline]
fn add(a: &Lanes, b: &Lanes) -> Lanes {
    let mut to = *a;
    to.iter_mut().zip(b).for_each(|(to, own)| *to = to.wrapping_add(*own));
    to
}

/// Three samples on each side; `p` are four before it and four after it.
fn strongly(p: &Around, change: i32) -> Around {
    let most = change.wrapping_mul(2);
    // A sum with bits cut off, no further from what was there than is said.
    let near = |sum: Lanes, shift: u32, own: &Lanes| {
        let half = 1i32.wrapping_shl(shift).wrapping_shr(1);
        let mut to = sum;
        for (to, own) in to.iter_mut().zip(own) {
            let v = to.wrapping_add(half).wrapping_shr(shift);
            *to = v.max(own.wrapping_sub(most)).min(own.wrapping_add(most));
        }
        to
    };
    let twice = |own: &Lanes| add(own, own);
    let [p3, p2, p1, p0, q0, q1, q2, q3] = p;
    let middle = add(p0, q0);
    let (left, right) = (add(&middle, p1), add(&middle, q1));
    let (more_left, more_right) = (add(&left, p2), add(&right, q2));
    [
        *p3,
        near(add(&add(&twice(p3), &twice(p2)), &more_left), 3, p2),
        near(more_left, 2, p1),
        near(add(&add(p2, &twice(&left)), q1), 3, p0),
        near(add(&add(q2, &twice(&right)), p1), 3, q0),
        near(more_right, 2, q1),
        near(add(&add(&twice(q3), &twice(q2)), &more_right), 3, q2),
        *q3,
    ]
}

/// One sample on each side, and the next where that side is flat (`more`).
fn weakly(p: &Around, change: i32, more: (bool, bool), most: i32) -> Around {
    let within = |v: i32, most: i32| v.max(most.wrapping_neg()).min(most);
    let [_, p2, p1, p0, q0, q1, q2, _] = p;
    let mut by = [0i32; LONG];
    let mut is_some = [0i32; LONG];
    let far = change.wrapping_mul(10);
    for (i, (by, is_some)) in (0..LONG).zip(by.iter_mut().zip(&mut is_some)) {
        let inner = at(q0, i).wrapping_sub(at(p0, i));
        let outer = at(q1, i).wrapping_sub(at(p1, i));
        // (9 and 3 times.)
        let inner = inner.wrapping_shl(3).wrapping_add(inner);
        let outer = outer.wrapping_shl(1).wrapping_add(outer);
        let own = inner.wrapping_sub(outer).wrapping_add(8).wrapping_shr(4);
        // All bits of it, or none: a line that differs more is as it is meant to be.
        *is_some = if own.abs() < far { -1 } else { 0 };
        *by = within(own, change) & *is_some;
    }
    let half = change.wrapping_shr(1);
    let next = |far: &Lanes, own: &Lanes, near: &Lanes, sign: i32| {
        let mut to = *own;
        for (i, to) in (0..LONG).zip(&mut to) {
            let mean = at(far, i).wrapping_add(at(near, i)).wrapping_add(1).wrapping_shr(1);
            let by = (at(&by, i) ^ sign).wrapping_sub(sign);
            let by = mean.wrapping_sub(*to).wrapping_add(by).wrapping_shr(1);
            *to = to.wrapping_add(within(by, half) & at(&is_some, i)).max(0).min(most);
        }
        to
    };
    let mut new = *p;
    if more.0 {
        new[2] = next(p2, p1, p0, 0);
    }
    if more.1 {
        new[5] = next(q2, q1, q0, -1);
    }
    let [_, _, _, p0, q0, ..] = &mut new;
    for ((p0, q0), by) in p0.iter_mut().zip(q0).zip(by) {
        *p0 = p0.wrapping_add(by).max(0).min(most);
        *q0 = q0.wrapping_sub(by).max(0).min(most);
    }
    new
}

/// §8.7.2.5.8.
fn colour<T: Sample>(samples: &mut [T], edge: &Edge) {
    let Edge { from, is_down, stride, count, change, most, .. } = *edge;
    let (step, along) = if is_down { (stride, 1) } else { (1, stride) };
    for i in 0..count {
        let at = from.wrapping_add(along.wrapping_mul(i));
        let before = at.wrapping_sub(step);
        let (p1, p0) = (get(samples, before.wrapping_sub(step)), get(samples, before));
        let (q0, q1) = (get(samples, at), get(samples, at.wrapping_add(step)));
        let by = q0
            .wrapping_sub(p0)
            .wrapping_mul(4)
            .wrapping_add(p1)
            .wrapping_sub(q1)
            .wrapping_add(4)
            .wrapping_shr(3)
            .max(change.wrapping_neg())
            .min(change);
        for (kept, i, v) in
            [(edge.kept.0, before, p0.wrapping_add(by)), (edge.kept.1, at, q0.wrapping_sub(by))]
        {
            if let Some(slot) = samples.get_mut(i).filter(|_| !kept) {
                *slot = T::near(v, most);
            }
        }
    }
}

/// Filters the edges between columns of a row of the largest squares.
pub(crate) fn columns<T: Sample>(whole: &Whole<'_>, planes: &mut [Plane<T>; 3], row: u32) {
    filter(whole, planes, row, false);
}

/// Those between its rows, and that between it and the row above, once the edges between columns are filtered of both.
pub(crate) fn rows<T: Sample>(whole: &Whole<'_>, planes: &mut [Plane<T>; 3], row: u32) {
    filter(whole, planes, row, true);
}

fn filter<T: Sample>(whole: &Whole<'_>, planes: &mut [Plane<T>; 3], row: u32, is_down: bool) {
    let grid = &whole.map.grid;
    for col in 0..grid.across {
        let which = row.wrapping_mul(grid.across).wrapping_add(col);
        let Some(slice) = whole.map.slice(which) else { continue };
        if slice.strengths.off {
            continue;
        }
        let square = Square {
            whole,
            strengths: slice.strengths,
            left: col.wrapping_shl(grid.side),
            top: row.wrapping_shl(grid.side),
            is_down,
        };
        for (number, plane) in (0..whole.shape.count()).zip(planes.iter_mut()) {
            square.filter(number, plane);
        }
    }
}

/// One of the largest squares, and which of its edges are filtered.
struct Square<'a> {
    whole: &'a Whole<'a>,
    strengths: Strengths,
    left: u32,
    top: u32,
    is_down: bool,
}

impl Square<'_> {
    fn filter<T: Sample>(&self, number: usize, plane: &mut Plane<T>) {
        let Self { whole, left, top, is_down, .. } = *self;
        let map = whole.map;
        let format = whole.shape.format;
        let (sub_x, sub_y) = format.shifts(number);
        let depth = whole.shape.depth(number);
        let more = [0, whole.settings.colour_steps.0, whole.settings.colour_steps.1];
        let more = i32::from(at(&more, number));
        let is_halved = format.halved.0 && format.halved.1;
        let shift = u32::from(depth).wrapping_sub(8);
        let most = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
        // Edges are eight samples of the plane apart, and looked at four samples of light at a time.
        let apart = |sub: u32, over: bool| if over { 8u32.wrapping_shl(sub) } else { 4 };
        let (apart_x, apart_y) = (apart(sub_x, !is_down), apart(sub_y, is_down));
        let side = 1u32.wrapping_shl(map.grid.side);
        let bottom = top.wrapping_add(side).min(map.high.wrapping_mul(4));
        let count = size(side / 4);
        // (Of colours only the strongest are filtered: those of blocks that are predicted from the picture itself.)
        let least = if number > 0 { 2 } else { 1 };
        let twice = |v: i8| i32::from(v).wrapping_mul(2);
        let (more_flat, more_change) = (twice(self.strengths.flat), twice(self.strengths.change));
        for y in (top..bottom).step_by(size(apart_y).max(1)) {
            let line = size(y.wrapping_sub(top).wrapping_shr(sub_y)).wrapping_add(ABOVE);
            let first =
                line.wrapping_mul(plane.stride).wrapping_add(size(left.wrapping_shr(sub_x)));
            let strengths = map.edges(left, y, count, is_down);
            let mut next = 0u32;
            for own in strengths.chunks(size(apart_x / 4).max(1)) {
                let strength = own.first().copied().unwrap_or(0);
                let x = next;
                next = next.wrapping_add(apart_x);
                if strength < least {
                    continue;
                }
                let x_all = left.wrapping_add(x);
                let other = if is_down {
                    map.cell(x_all, y.wrapping_sub(1))
                } else {
                    map.cell(x_all.wrapping_sub(1), y)
                };
                let own = map.cell(x_all, y);
                let step = i32::from(own.step).wrapping_add(other.step.into());
                let mut step = step.wrapping_add(1).wrapping_shr(1);
                if number > 0 {
                    step = colour_step(step.wrapping_add(more), is_halved);
                }
                let of = |table: &[u8], more: i32, most: i32| {
                    let i = usize::try_from(step.wrapping_add(more).max(0).min(most));
                    i32::from(at(table, i.unwrap_or(0))).wrapping_shl(shift)
                };
                let change = more_change.wrapping_add(if strength > 1 { 2 } else { 0 });
                let edge = Edge {
                    from: first.wrapping_add(size(x.wrapping_shr(sub_x))),
                    is_down,
                    stride: plane.stride,
                    count: size(4u32.wrapping_shr(if is_down { sub_x } else { sub_y })),
                    flat: of(&FLAT, more_flat, 51),
                    change: of(&CHANGE, change, 53),
                    kept: (other.kept, own.kept),
                    most,
                };
                if number > 0 {
                    colour(&mut plane.samples, &edge);
                } else {
                    light(&mut plane.samples, &edge);
                }
            }
        }
    }
}
