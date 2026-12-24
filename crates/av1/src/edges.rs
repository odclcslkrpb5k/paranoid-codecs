//! The filter along the edges of transforms (§7.14).
#![expect(clippy::similar_names, reason = "a place in a plane")]

use crate::frame::Frame;
use crate::predict::Plane;
use crate::tile::{Cell, Map, at, size, tx_log2};

/// How far samples may be from each other to be filtered.
#[derive(Clone, Copy)]
struct Limits {
    inner: i32,
    across: i32,
    /// More than this is a line of the picture's own.
    line: i32,
    /// As good as the same.
    flat: i32,
    white: i32,
}

/// §7.14.5: how strong the filter is at a cell; `which` is of the four levels.
fn level(frame: &Frame, cell: Cell, which: usize) -> i32 {
    let each = frame.level_changes.is_some_and(|(_, each)| each);
    let change: i8 = at(&cell.levels, if each { which } else { 0 });
    let base = i32::from(at(&frame.edges.levels, which)).wrapping_add(change.into()).clamp(0, 63);
    let own = frame.segments.as_ref().and_then(|all| all.get(usize::from(cell.segment)));
    let own = own.and_then(|own| own.get(which.wrapping_add(1)).copied().flatten());
    let level = base.wrapping_add(own.unwrap_or(0)).clamp(0, 63);
    let more = frame.edges.more.wrapping_shl(level.wrapping_shr(5).cast_unsigned());
    level.wrapping_add(more).clamp(0, 63)
}

pub(crate) fn filter(
    frame: &Frame,
    map: &Map,
    planes: &mut [Plane; 3],
    halved: (bool, bool),
    depth: u8,
) {
    if frame.edges.levels[0] == 0 && frame.edges.levels[1] == 0 {
        return;
    }
    for (number, plane) in planes.iter_mut().enumerate() {
        if plane.samples.is_empty()
            || number > 0 && at(&frame.edges.levels, number.wrapping_add(1)) == 0
        {
            continue;
        }
        for down in [false, true] {
            one(frame, map, (plane, number), (halved, down), depth);
        }
    }
}

/// All edges of a plane: up and down, or (`down`) from side to side.
fn one(
    frame: &Frame,
    map: &Map,
    (plane, number): (&mut Plane, usize),
    ((halved_x, halved_y), down): ((bool, bool), bool),
    depth: u8,
) {
    let (x, y) = if number > 0 { (u32::from(halved_x), u32::from(halved_y)) } else { (0, 0) };
    let which = if number == 0 { usize::from(down) } else { number.wrapping_add(1) };
    let shift = u32::from(depth).wrapping_sub(8);
    let sharp = i32::from(frame.edges.sharpness);
    let (step, along) = if down { (plane.stride, 1) } else { (1, plane.stride) };
    let widest = if number == 0 { 16usize } else { 8 };
    let side = |cell: Cell| {
        let (wide, high) = tx_log2(if number == 0 { cell.tx } else { cell.tx_colour });
        if down { high } else { wide }
    };
    for row in (0..frame.size.1.div_ceil(4)).step_by(size(1u32.wrapping_shl(y))) {
        for col in (0..frame.size.0.div_ceil(4)).step_by(size(1u32.wrapping_shl(x))) {
            let place = if down { row.wrapping_shr(y) } else { col.wrapping_shr(x) };
            if place == 0 {
                continue;
            }
            let (own_row, own_col) = (row | y, col | x);
            let cell = map.cell(own_row, own_col);
            let own = side(cell);
            if place & 1u32.wrapping_shl(own).wrapping_sub(1) != 0 {
                continue;
            }
            let before = if down {
                map.cell(own_row.wrapping_sub(1u32.wrapping_shl(y)), own_col)
            } else {
                map.cell(own_row, own_col.wrapping_sub(1u32.wrapping_shl(x)))
            };
            let level = match level(frame, cell, which) {
                0 => level(frame, before, which),
                level => level,
            };
            if level == 0 {
                continue;
            }
            let less = match sharp {
                0 => 0u32,
                1..=4 => 1,
                _ => 2,
            };
            let most = if sharp > 0 { 9i32.wrapping_sub(sharp) } else { 63 };
            let inner = level.wrapping_shr(less).min(most).max(1);
            let limits = Limits {
                inner: inner.wrapping_shl(shift),
                across: level
                    .wrapping_add(2)
                    .wrapping_mul(2)
                    .wrapping_add(inner)
                    .wrapping_shl(shift),
                line: level.wrapping_shr(4).wrapping_shl(shift),
                flat: 1i32.wrapping_shl(shift),
                white: 256i32.wrapping_shl(shift).wrapping_sub(1),
            };
            let taps = 4usize.wrapping_shl(own.min(side(before))).min(widest);
            let from = size(row.wrapping_shr(y)).wrapping_mul(4).wrapping_mul(plane.stride);
            let from = from.wrapping_add(size(col.wrapping_shr(x)).wrapping_mul(4));
            for i in 0..4usize {
                let place = from.wrapping_add(i.wrapping_mul(along));
                sample(&mut plane.samples, (place, step), (taps, number > 0), limits);
            }
        }
    }
}

/// §7.14.6: the samples across an edge at one place.
fn sample(
    all: &mut [u16],
    (place, step): (usize, usize),
    (taps, colour): (usize, bool),
    limits: Limits,
) {
    // Seven before the edge, the nearest at 6, and seven after it, from 7 on.
    let mut line = [0i32; 14];
    let reach = match taps {
        4 => 2usize,
        8 => {
            if colour {
                3
            } else {
                4
            }
        }
        _ => 7,
    };
    let start = place.wrapping_sub(step.wrapping_mul(reach));
    let used = 7usize.wrapping_sub(reach)..7usize.wrapping_add(reach);
    let from = all.get(start..).unwrap_or_default().iter().step_by(step.max(1));
    for (slot, &v) in line.get_mut(used.clone()).unwrap_or_default().iter_mut().zip(from) {
        *slot = v.into();
    }
    let [p6, p5, p4, p3, p2, p1, p0, q0, q1, q2, q3, q4, q5, q6] = line;
    let far = |a: i32, b: i32| a.wrapping_sub(b).wrapping_abs();
    let inner = |a: i32, b: i32| far(a, b) > limits.inner;
    if inner(p1, p0)
        || inner(q1, q0)
        || far(p0, q0).wrapping_mul(2).wrapping_add(far(p1, q1) / 2) > limits.across
        || taps >= 8 && (inner(p2, p1) || inner(q2, q1))
        || taps >= 8 && !colour && (inner(p3, p2) || inner(q3, q2))
    {
        return;
    }
    let flat = |a: i32, b: i32| far(a, b) <= limits.flat;
    let near = taps >= 8
        && flat(p1, p0)
        && flat(q1, q0)
        && flat(p2, p0)
        && flat(q2, q0)
        && (colour || flat(p3, p0) && flat(q3, q0));
    let wide = taps >= 16
        && flat(p6, p0)
        && flat(q6, q0)
        && flat(p5, p0)
        && flat(q5, q0)
        && flat(p4, p0)
        && flat(q4, q0);
    let mut made = line;
    if near {
        // Each is the average of those around it, up to the last on each side.
        let (n, twice, bits) = match (wide, colour) {
            (true, _) => (6usize, 1usize, 4u32),
            (_, false) => (3, 0, 3),
            _ => (2, 1, 3),
        };
        let (first, last) = (6usize.wrapping_sub(n), 7usize.wrapping_add(n));
        for i in 7usize.wrapping_sub(n)..7usize.wrapping_add(n) {
            let mut sum = 0i32;
            for j in 0..=n.wrapping_mul(2) {
                let k = i.wrapping_add(j).saturating_sub(n).max(first).min(last);
                let much = 1i32.wrapping_shl(u32::from(j.abs_diff(n) <= twice));
                sum = sum.wrapping_add(at::<i32>(&line, k).wrapping_mul(much));
            }
            if let Some(slot) = made.get_mut(i) {
                *slot = sum.wrapping_add(1i32.wrapping_shl(bits) / 2).wrapping_shr(bits);
            }
        }
    } else {
        let line = far(p1, p0) > limits.line || far(q1, q0) > limits.line;
        let half = limits.white.wrapping_add(1) / 2;
        let within = |v: i32| v.max(half.wrapping_neg()).min(half.wrapping_sub(1));
        let base = if line { within(p1.wrapping_sub(q1)) } else { 0 };
        let much = within(base.wrapping_add(q0.wrapping_sub(p0).wrapping_mul(3)));
        let first = within(much.wrapping_add(4)).wrapping_shr(3);
        let second = within(much.wrapping_add(3)).wrapping_shr(3);
        let white = |v: i32| v.max(0).min(limits.white);
        (made[7], made[6]) = (white(q0.wrapping_sub(first)), white(p0.wrapping_add(second)));
        if !line {
            let much = first.wrapping_add(1).wrapping_shr(1);
            (made[8], made[5]) = (white(q1.wrapping_sub(much)), white(p1.wrapping_add(much)));
        }
    }
    let to = all.get_mut(start..).unwrap_or_default().iter_mut().step_by(step.max(1));
    for (slot, &v) in to.zip(made.get(used).unwrap_or_default()) {
        *slot = u16::try_from(v).unwrap_or(0);
    }
}
