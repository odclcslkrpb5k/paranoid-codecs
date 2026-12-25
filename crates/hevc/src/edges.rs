//! The filter of edges between blocks (§8.7.2). All blocks here are predicted from the picture itself, so all edges are of the
//! strongest kind (`bS` 2).

use crate::grid::Map;
use crate::{Plane, at, size};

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
    /// Its first sample after it; how far it is to the next across it, and along it; how many there are along it.
    from: usize,
    step: usize,
    along: usize,
    count: usize,
    flat: i32,
    change: i32,
    /// The samples before it, and after it, stay as they are.
    kept: (bool, bool),
    most: i32,
}

fn get(samples: &[u16], i: usize) -> i32 {
    i32::from(at(samples, i))
}

/// §8.7.2.5.3, §8.7.2.5.7.
fn light(samples: &mut [u16], edge: &Edge) {
    let Edge { from, step, along, flat, change, most, .. } = *edge;
    let line = |i: usize| from.wrapping_add(along.wrapping_mul(i));
    let around = |samples: &[u16], line: usize| {
        let mut own = [0i32; 8];
        let mut i = line.wrapping_sub(step.wrapping_mul(4));
        for slot in &mut own {
            *slot = get(samples, i);
            i = i.wrapping_add(step);
        }
        own
    };
    let bent = |a: i32, b: i32, c: i32| a.wrapping_sub(b.wrapping_mul(2)).wrapping_add(c).abs();
    let ends = [around(samples, line(0)), around(samples, line(3))];
    let before = ends.map(|p| bent(p[1], p[2], p[3]));
    let after = ends.map(|p| bent(p[6], p[5], p[4]));
    let (before_all, after_all) =
        (before[0].wrapping_add(before[1]), after[0].wrapping_add(after[1]));
    if before_all.wrapping_add(after_all) >= flat {
        return;
    }
    let strong = ends.iter().zip(before.iter().zip(&after)).all(|(p, (before, after))| {
        let far = p[0].wrapping_sub(p[3]).abs().wrapping_add(p[4].wrapping_sub(p[7]).abs());
        before.wrapping_add(*after).wrapping_mul(2) < flat.wrapping_shr(2)
            && far < flat.wrapping_shr(3)
            && p[3].wrapping_sub(p[4]).abs()
                < change.wrapping_mul(5).wrapping_add(1).wrapping_shr(1)
    });
    let side = flat.wrapping_add(flat.wrapping_shr(1)).wrapping_shr(3);
    let more = (before_all < side, after_all < side);
    for i in 0..4 {
        let at = line(i);
        let p = around(samples, at);
        let new = if strong {
            strongly(p, change)
        } else if let Some(new) = weakly(p, change, more, most) {
            new
        } else {
            continue;
        };
        let mut put = |back: usize, v: i32| {
            let i = at.wrapping_add(step.wrapping_mul(back)).wrapping_sub(step.wrapping_mul(4));
            if let Some(slot) = samples.get_mut(i) {
                *slot = u16::try_from(v).unwrap_or(0);
            }
        };
        if !edge.kept.0 {
            (1..4).zip(new.iter().skip(1)).for_each(|(back, &v)| put(back, v));
        }
        if !edge.kept.1 {
            (4..7).zip(new.iter().skip(4)).for_each(|(back, &v)| put(back, v));
        }
    }
}

/// Three samples on each side; `p` are four before it and four after it.
fn strongly(p: [i32; 8], change: i32) -> [i32; 8] {
    let [p3, p2, p1, p0, q0, q1, q2, q3] = p;
    let sum = |parts: &[i32]| parts.iter().fold(0i32, |sum, v| sum.wrapping_add(*v));
    let most = change.wrapping_mul(2);
    let near = |v: i32, own: i32| v.max(own.wrapping_sub(most)).min(own.wrapping_add(most));
    let eighth = |v: i32| v.wrapping_add(4).wrapping_shr(3);
    let quarter = |v: i32| v.wrapping_add(2).wrapping_shr(2);
    [
        p3,
        near(eighth(sum(&[p3, p3, p2, p2, p2, p1, p0, q0])), p2),
        near(quarter(sum(&[p2, p1, p0, q0])), p1),
        near(eighth(sum(&[p2, p1, p1, p0, p0, q0, q0, q1])), p0),
        near(eighth(sum(&[p1, p0, p0, q0, q0, q1, q1, q2])), q0),
        near(quarter(sum(&[p0, q0, q1, q2])), q1),
        near(eighth(sum(&[p0, q0, q1, q2, q2, q2, q3, q3])), q2),
        q3,
    ]
}

/// One sample on each side, and the next where that side is flat (`more`).
fn weakly(p: [i32; 8], change: i32, more: (bool, bool), most: i32) -> Option<[i32; 8]> {
    let [_, p2, p1, p0, q0, q1, q2, _] = p;
    let within = |v: i32, most: i32| v.max(most.wrapping_neg()).min(most);
    let inner = q0.wrapping_sub(p0).wrapping_mul(9);
    let outer = q1.wrapping_sub(p1).wrapping_mul(3);
    let by = inner.wrapping_sub(outer).wrapping_add(8).wrapping_shr(4);
    if by.abs() >= change.wrapping_mul(10) {
        return None;
    }
    let by = within(by, change);
    let next = |far: i32, own: i32, near: i32, by: i32| {
        let mean = far.wrapping_add(near).wrapping_add(1).wrapping_shr(1);
        let by = mean.wrapping_sub(own).wrapping_add(by).wrapping_shr(1);
        own.wrapping_add(within(by, change.wrapping_shr(1))).clamp(0, most)
    };
    let mut new = p;
    new[3] = p0.wrapping_add(by).clamp(0, most);
    new[4] = q0.wrapping_sub(by).clamp(0, most);
    if more.0 {
        new[2] = next(p2, p1, p0, by);
    }
    if more.1 {
        new[5] = next(q2, q1, q0, by.wrapping_neg());
    }
    Some(new)
}

/// §8.7.2.5.8.
fn colour(samples: &mut [u16], edge: &Edge) {
    let Edge { from, step, along, count, change, most, .. } = *edge;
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
                *slot = u16::try_from(v.clamp(0, most)).unwrap_or(0);
            }
        }
    }
}

/// Filters all edges of a picture: up and down first, and then across. `steps`: how much coarser those of colours are for the
/// whole picture.
pub(crate) fn filter(
    map: &Map,
    planes: &mut [Plane; 3],
    depths: (u8, u8),
    halved: (bool, bool),
    steps: (i8, i8),
) {
    let each = (0..3usize).zip(planes.iter_mut().zip([0, steps.0, steps.1]));
    for (number, (plane, more)) in each.filter(|(_, (plane, _))| !plane.samples.is_empty()) {
        let (sub_x, sub_y) =
            if number > 0 { (u32::from(halved.0), u32::from(halved.1)) } else { (0, 0) };
        let depth = if number > 0 { depths.1 } else { depths.0 };
        let shift = u32::from(depth).wrapping_sub(8);
        let most = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
        for down in [false, true] {
            // Edges are eight samples of the plane apart, and looked at four samples of light at a time.
            let apart = |sub: u32, over: bool| if over { 8u32.wrapping_shl(sub) } else { 4 };
            let (apart_x, apart_y) = (apart(sub_x, !down), apart(sub_y, down));
            let begin = |over: bool, apart: u32| if over { apart } else { 0 };
            for y in (begin(down, apart_y)..map.high.wrapping_mul(4)).step_by(size(apart_y)) {
                for x in (begin(!down, apart_x)..map.wide.wrapping_mul(4)).step_by(size(apart_x)) {
                    let own = map.cell(x, y);
                    if !(if down { own.above } else { own.left }) {
                        continue;
                    }
                    let other = if down {
                        map.cell(x, y.wrapping_sub(1))
                    } else {
                        map.cell(x.wrapping_sub(1), y)
                    };
                    let Some(slice) = map.square(map.square_of(x, y)).slice else { continue };
                    let mean = i32::from(own.step)
                        .wrapping_add(other.step.into())
                        .wrapping_add(1)
                        .wrapping_shr(1);
                    let step = if number > 0 {
                        colour_step(mean.wrapping_add(more.into()), halved.0 && halved.1)
                    } else {
                        mean
                    };
                    let of = |table: &[u8], more: i32, most: i32| {
                        let i = usize::try_from(step.wrapping_add(more).clamp(0, most));
                        i32::from(at(table, i.unwrap_or(0))).wrapping_shl(shift)
                    };
                    let twice = |v: i8| i32::from(v).wrapping_mul(2);
                    let from = size(y.wrapping_shr(sub_y))
                        .wrapping_mul(plane.stride)
                        .wrapping_add(size(x.wrapping_shr(sub_x)));
                    let edge = Edge {
                        from,
                        step: if down { plane.stride } else { 1 },
                        along: if down { 1 } else { plane.stride },
                        count: size(4u32.wrapping_shr(if down { sub_x } else { sub_y })),
                        flat: of(&FLAT, twice(slice.strengths.flat), 51),
                        change: of(&CHANGE, twice(slice.strengths.change).wrapping_add(2), 53),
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
}
