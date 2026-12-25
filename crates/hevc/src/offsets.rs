//! Offsets that are added to some samples of a square (§8.7.3).

use crate::grid::{Map, Offsets};
use crate::{Error, Plane, at, many, size};

/// What is next to a sample along each of four lines: across, down, and aslant (Table 8-13).
const LINES: [(i8, i8); 4] = [(1, 0), (0, 1), (1, 1), (-1, 1)];

/// For each way samples differ from the two next to them, which offset is added, if any; from both being larger to both being
/// less (8-411, 8-412).
const WHICH: [Option<usize>; 5] = [Some(0), Some(1), None, Some(2), Some(3)];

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
    let most = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
    let count = size(right.wrapping_sub(left));
    let plus = |v: u16, by: i16| {
        u16::try_from(i32::from(v).wrapping_add(by.into()).clamp(0, most)).unwrap_or(0)
    };
    match offsets {
        Offsets::None => return,
        Offsets::Levels(first, list) => {
            let mut table = [0i16; 32];
            for (&by, i) in list.iter().zip(usize::from(first)..64) {
                if let Some(slot) = table.get_mut(i & 31) {
                    *slot = by;
                }
            }
            let shift = u32::from(depth).wrapping_sub(5);
            for y in top..bottom {
                for slot in plane.row(size(left), size(y), count) {
                    *slot = plus(*slot, at(&table, usize::from(slot.wrapping_shr(shift))));
                }
            }
        }
        Offsets::Lines(line, list) => {
            let there = around(map, which);
            let (by_x, by_y) = at(&LINES, usize::from(line));
            let table = WHICH.map(|which| which.map_or(0, |which| at(&list, which)));
            let stride = plane.stride;
            for y in top..bottom {
                let edge_y = side((top, bottom), y, by_y);
                for (slot, x) in plane.row(size(left), size(y), count).iter_mut().zip(left..right) {
                    let edge_x = side((left, right), x, by_x);
                    let open = |x: i32, y: i32| {
                        let i = y.wrapping_mul(3).wrapping_add(x).wrapping_add(4);
                        at(&there, usize::try_from(i).unwrap_or(4))
                    };
                    let next = |x: u32, by: i8| x.wrapping_add_signed(by.into());
                    let (after, before) = (
                        (next(x, by_x), next(y, by_y)),
                        (next(x, by_x.wrapping_neg()), next(y, by_y.wrapping_neg())),
                    );
                    // (Before the first is far after the last.)
                    let inside = |(x, y): (u32, u32)| x < wide && y < high;
                    if !inside(after)
                        || !inside(before)
                        || !open(edge_x.1, edge_y.1)
                        || !open(edge_x.0, edge_y.0)
                    {
                        continue;
                    }
                    let get = |(x, y): (u32, u32)| {
                        at(old, size(y).wrapping_mul(stride).wrapping_add(size(x)))
                    };
                    let than = |other: u16| match (*slot).cmp(&other) {
                        std::cmp::Ordering::Less => 0usize,
                        std::cmp::Ordering::Equal => 1,
                        std::cmp::Ordering::Greater => 2,
                    };
                    let which = than(get(after)).wrapping_add(than(get(before)));
                    *slot = plus(*slot, at(&table, which));
                }
            }
        }
    }
    if map.some_kept {
        keep(map, (left..right, top..bottom), (plane, old), (sub_x, sub_y));
    }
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
