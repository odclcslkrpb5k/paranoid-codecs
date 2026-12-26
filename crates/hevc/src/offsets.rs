//! Offsets that are added to some samples of a square (§8.7.3).

use crate::grid::{Map, Offsets};
use crate::{Error, Plane, at, many, size};

/// What is next to a sample along each of four lines: across, down, and aslant (Table 8-13).
const LINES: [(i8, i8); 4] = [(1, 0), (0, 1), (1, 1), (-1, 1)];

/// For which way a sample differs from the two next to it each offset is: from less than both, by how many more of them it is
/// larger than smaller (8-411, 8-412).
const WHICH: [i16; 4] = [-2, -1, 1, 2];

/// Adds offsets to all of a picture.
pub(crate) fn add(
    map: &Map,
    planes: &mut [Plane; 3],
    depths: (u8, u8),
    halved: (bool, bool),
) -> Result<(), Error> {
    for (number, plane) in
        (0..3usize).zip(planes.iter_mut()).filter(|(_, own)| !own.samples.is_empty())
    {
        let some = |own: &crate::grid::Square| !matches!(at(&own.offsets, number), Offsets::None);
        if !map.squares.iter().any(some) {
            continue;
        }
        let mut old = many(0, 0u16)?;
        old.try_reserve_exact(plane.samples.len()).map_err(|_e| Error::OutOfMemory)?;
        old.extend_from_slice(&plane.samples);
        let halved = if number > 0 { halved } else { (false, false) };
        let depth = if number > 0 { depths.1 } else { depths.0 };
        for (square, which) in map.squares.iter().zip(0..map.grid.count()) {
            one(map, which, at(&square.offsets, number), (plane, &old), halved, depth);
        }
    }
    Ok(())
}

fn one(
    map: &Map,
    which: u32,
    offsets: Offsets,
    (plane, old): (&mut Plane, &[u16]),
    halved: (bool, bool),
    depth: u8,
) {
    let across = map.grid.across.max(1);
    let (col, row) =
        (which.checked_rem(across).unwrap_or(0), which.checked_div(across).unwrap_or(0));
    let (sub_x, sub_y) = (u32::from(halved.0), u32::from(halved.1));
    let ends = |v: u32, sub: u32, all: u32| {
        let side = map.grid.side.wrapping_sub(sub);
        let all = all.wrapping_mul(4).wrapping_shr(sub);
        let from = v.wrapping_shl(side);
        (from, from.wrapping_add(1u32.wrapping_shl(side)).min(all), all)
    };
    let (left, right, wide) = ends(col, sub_x, map.wide);
    let (top, bottom, high) = ends(row, sub_y, map.high);
    let most = i16::MAX.wrapping_shr(15u32.wrapping_sub(depth.into()));
    let count = size(right.wrapping_sub(left));
    match offsets {
        Offsets::None => return,
        Offsets::Levels(first, list) => {
            let shift = u32::from(depth).wrapping_sub(5);
            let first = i16::from(first);
            for y in top..bottom {
                for slot in plane.row(size(left), size(y), count) {
                    let v = slot.cast_signed();
                    // (Of 32 levels, after the last of which comes the first again.)
                    let level = v.wrapping_shr(shift).wrapping_sub(first) & 31;
                    *slot = plus(v, picked(level, [0, 1, 2, 3], list), most);
                }
            }
        }
        Offsets::Lines(line, list) => {
            let there = around(map, which);
            let (by_x, by_y) = at(&LINES, usize::from(line));
            for y in top..bottom {
                let edge_y = side((top, bottom), y, by_y);
                // Whether samples there are looked at; and there are any.
                let open = |x: u32| {
                    let edge_x = side((left, right), x, by_x);
                    let is_open = |x: u32, by: (i8, i8), edge: (i32, i32)| {
                        let i = edge.1.wrapping_mul(3).wrapping_add(edge.0).wrapping_add(4);
                        // (Before the first is far after the last.)
                        x.wrapping_add_signed(by.0.into()) < wide
                            && y.wrapping_add_signed(by.1.into()) < high
                            && at(&there, usize::try_from(i).unwrap_or(4))
                    };
                    is_open(x, (by_x, by_y), (edge_x.1, edge_y.1))
                        && is_open(
                            x,
                            (by_x.wrapping_neg(), by_y.wrapping_neg()),
                            (edge_x.0, edge_y.0),
                        )
                };
                // All between the first and the last are alike.
                let end = right.wrapping_sub(1);
                let mut from = left;
                let mut to = right;
                if !open(left) {
                    from = left.wrapping_add(1);
                }
                if end > left && !open(end) {
                    to = end;
                }
                if end > left.wrapping_add(1) && !open(left.wrapping_add(1)) {
                    // (Only the ends, if they are.)
                    for x in [left, end] {
                        if (from..to).contains(&x) {
                            along(plane, old, (x, y, 1), (by_x, by_y), (list, most));
                        }
                    }
                    continue;
                }
                let count = size(to.saturating_sub(from));
                along(plane, old, (from, y, count), (by_x, by_y), (list, most));
            }
        }
    }
    if map.some_kept {
        keep(map, (left..right, top..bottom), (plane, old), (sub_x, sub_y));
    }
}

/// Samples of a row that all have both neighbours along a line, as far as `by`: each is offset by how it differs from the two.
fn along(
    plane: &mut Plane,
    old: &[u16],
    (x, y, count): (u32, u32, usize),
    (by_x, by_y): (i8, i8),
    (list, most): ([i16; 4], i16),
) {
    let stride = plane.stride;
    let row = |x: u32, y: u32| {
        let from = size(y).wrapping_mul(stride).wrapping_add(size(x));
        old.get(from..from.saturating_add(count)).unwrap_or_default()
    };
    let next = |by_x: i8, by_y: i8| {
        row(x.wrapping_add_signed(by_x.into()), y.wrapping_add_signed(by_y.into()))
    };
    let (after, before) = (next(by_x, by_y), next(by_x.wrapping_neg(), by_y.wrapping_neg()));
    // (Samples have 12 bits at most: they are compared, and added to, as numbers that may be less than 0.)
    for (slot, (&after, &before)) in
        plane.row(size(x), size(y), count).iter_mut().zip(after.iter().zip(before))
    {
        let v = slot.cast_signed();
        let than = |other: u16| {
            let other = other.cast_signed();
            i16::from(v > other).wrapping_sub(i16::from(v < other))
        };
        let which = than(after).wrapping_add(than(before));
        *slot = plus(v, picked(which, WHICH, list), most);
    }
}

/// The offset whose name is `which`, if there is one: nothing is looked up, so that a compiler makes vectors of it.
#[inline]
fn picked(which: i16, names: [i16; 4], offsets: [i16; 4]) -> i16 {
    names.iter().zip(offsets).fold(0, |all, (&name, by)| if which == name { by } else { all })
}

#[inline]
fn plus(v: i16, by: i16, most: i16) -> u16 {
    v.wrapping_add(by).clamp(0, most).cast_unsigned()
}

/// Whether what is before a sample, and what is after it, is in the square before this one (-1), or after it (1).
fn side((from, to): (u32, u32), v: u32, by: i8) -> (i32, i32) {
    let of = |by: i8| {
        let v = v.wrapping_add_signed(by.into());
        // (Before the first is far after the last.)
        if v >= to.wrapping_add(1) || v < from { -1 } else { i32::from(v >= to) }
    };
    (of(by.wrapping_neg()), of(by))
}

/// For the nine squares round one and itself, whether samples of them are looked at.
fn around(map: &Map, which: u32) -> [bool; 9] {
    let mut out = [true; 9];
    let grid = &map.grid;
    let own = map.square(which);
    let (own_at, own_tile, _) = grid.place(which);
    let (col, row) =
        (which.checked_rem(grid.across).unwrap_or(0), which.checked_div(grid.across).unwrap_or(0));
    let each = (-1..=1i32).flat_map(|y| (-1..=1i32).map(move |x| (x, y)));
    for (slot, (x, y)) in out.iter_mut().zip(each) {
        let (col, row) = (col.wrapping_add_signed(x), row.wrapping_add_signed(y));
        if col >= grid.across || row >= grid.down {
            continue;
        }
        let other = row.wrapping_mul(grid.across).wrapping_add(col);
        let (other_at, other_tile, _) = grid.place(other);
        // Of two slices the later one says whether filters go on over the edge between them.
        let later = if other_at < own_at { own.slice } else { map.square(other).slice };
        let from = |which: u32| map.square(which).slice.map(|own| own.from);
        *slot = (own_tile == other_tile || map.across_tiles)
            && (from(which) == from(other) || later.is_none_or(|own| own.across));
    }
    out
}

/// Puts samples back that are to stay as they were stored.
fn keep(
    map: &Map,
    (cols, rows): (std::ops::Range<u32>, std::ops::Range<u32>),
    (plane, old): (&mut Plane, &[u16]),
    (sub_x, sub_y): (u32, u32),
) {
    let stride = plane.stride;
    for y in rows {
        for x in cols.clone() {
            if map.cell(x.wrapping_shl(sub_x), y.wrapping_shl(sub_y)).kept {
                let i = size(y).wrapping_mul(stride).wrapping_add(size(x));
                plane.put(size(x), size(y), at(old, i));
            }
        }
    }
}
