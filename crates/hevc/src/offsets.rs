//! Offsets that are added to some samples of a square (§8.7.3).

use crate::frame::{LATE, Lines, Sample};
use crate::grid::{Map, Offsets};
use crate::make::{ABOVE, Plane, Whole};
use crate::{at, size};
use std::ops::Range;

/// What is next to a sample along each of four lines: across, down, and aslant (Table 8-13).
const LINES: [(i8, i8); 4] = [(1, 0), (0, 1), (1, 1), (-1, 1)];

/// For which way a sample differs from the two next to it each offset is: from less than both, by how many more of them it is
/// larger than smaller (8-411, 8-412).
const WHICH: [i16; 4] = [-2, -1, 1, 2];

/// Writes a row of the largest squares to a frame, with offsets: all but its last lines, and those of the row above that were left.
pub(crate) fn write<T: Sample>(
    whole: &Whole<'_>,
    planes: &[Plane<T>; 3],
    row: u32,
    lines: &mut Lines<T>,
) {
    let grid = &whole.map.grid;
    for (number, (band, plane)) in (0..whole.shape.count()).zip(lines.iter_mut().zip(planes)) {
        let (wide, high) = whole.shape.plane(number);
        let halved = whole.shape.format.shifts(number).1;
        let tall = size(1u32.wrapping_shl(grid.side).wrapping_shr(halved));
        let top = size(row).wrapping_mul(tall);
        let first = if row == 0 { 0 } else { top.saturating_sub(LATE) };
        // (Before the first line of the picture some mean nothing.)
        let nothing = if row == 0 { LATE.wrapping_mul(wide) } else { 0 };
        let band = band.get_mut(nothing..).unwrap_or_default();
        let count = band.len().checked_div(wide).unwrap_or(0);
        let own = plane.samples.chunks(plane.stride.max(1));
        let skip = ABOVE.wrapping_add(first).wrapping_sub(top);
        for (to, from) in band.chunks_mut(wide.max(1)).zip(own.skip(skip)) {
            if let Some(from) = from.get(..to.len()) {
                to.copy_from_slice(from);
            }
        }
        let end = first.wrapping_add(count);
        let all = Area { wide, high, top, first };
        for col in 0..grid.across {
            let below = row.wrapping_mul(grid.across).wrapping_add(col);
            if row > 0 {
                let above = below.wrapping_sub(grid.across);
                one(whole, (above, number), all, first..top.min(end), (band, plane));
            }
            one(whole, (below, number), all, top..end, (band, plane));
        }
    }
}

/// A plane, and what of it is at hand.
#[derive(Clone, Copy)]
struct Area {
    wide: usize,
    high: usize,
    /// The first line of the row that is made, and the first that is written.
    top: usize,
    first: usize,
}

/// Adds the offsets of a square to so many lines of it.
fn one<T: Sample>(
    whole: &Whole<'_>,
    (which, number): (u32, usize),
    all: Area,
    lines: Range<usize>,
    (band, plane): (&mut [T], &Plane<T>),
) {
    let map = whole.map;
    let grid = &map.grid;
    let offsets =
        map.squares.get(size(which)).map_or(Offsets::None, |own| at(&own.offsets, number));
    if matches!(offsets, Offsets::None) {
        return;
    }
    let depth = u32::from(whole.shape.depth(number));
    let (sub_x, sub_y) = whole.shape.format.shifts(number);
    let side = |sub: u32| size(1u32.wrapping_shl(grid.side).wrapping_shr(sub));
    let col = size(which.checked_rem(grid.across).unwrap_or(0));
    let row = size(which.checked_div(grid.across).unwrap_or(0));
    let left = col.wrapping_mul(side(sub_x));
    let right = left.wrapping_add(side(sub_x)).min(all.wide);
    let top = row.wrapping_mul(side(sub_y));
    let bottom = top.wrapping_add(side(sub_y)).min(all.high);
    let most = i16::MAX.wrapping_shr(15u32.wrapping_sub(depth));
    let count = right.wrapping_sub(left);
    let local = |y: usize| y.wrapping_add(ABOVE).wrapping_sub(all.top);
    let there = around(map, which);
    // Which samples of a line are looked at: of all between the first and the last line the same.
    let mut known: Option<[Range<usize>; 3]> = None;
    for y in lines {
        let from = y.wrapping_sub(all.first).wrapping_mul(all.wide);
        let to = band.get_mut(from..from.wrapping_add(all.wide)).unwrap_or_default();
        match offsets {
            Offsets::None => return,
            Offsets::Levels(first, list) => {
                let first = i16::from(first);
                let own = plane.line(left, local(y), count);
                let to = to.get_mut(left..right).unwrap_or_default();
                for (to, own) in to.iter_mut().zip(own) {
                    let v = own.wide();
                    // (Of 32 levels, after the last of which comes the first again.)
                    let level = v.wrapping_shr(depth.wrapping_sub(5)).wrapping_sub(first) & 31;
                    let by = picked(level, [0, 1, 2, 3], list);
                    *to = T::near_short(v.wrapping_add(by), most);
                }
            }
            Offsets::Lines(line, list) => {
                let (by_x, by_y) = at(&LINES, usize::from(line));
                // Before the first row or after the last of the square, or in it: for what is before a sample, and what is after it.
                let past = |v: usize, by: i8, from: usize, to: usize| {
                    let v = v.wrapping_add_signed(by.into());
                    // (Before the first is far after the last.)
                    if v == from.wrapping_sub(1) {
                        0
                    } else {
                        1usize.wrapping_add(usize::from(v >= to))
                    }
                };
                let inside = |v: usize, by: i8, all: usize| v.wrapping_add_signed(by.into()) < all;
                let open = |x: usize| {
                    [(by_x, by_y), (by_x.wrapping_neg(), by_y.wrapping_neg())].iter().all(
                        |&(by_x, by_y)| {
                            let which = past(y, by_y, top, bottom)
                                .wrapping_mul(3)
                                .wrapping_add(past(x, by_x, left, right));
                            inside(x, by_x, all.wide)
                                && inside(y, by_y, all.high)
                                && at(&there, which)
                        },
                    )
                };
                if y == top || y.wrapping_add(1) >= bottom || known.is_none() {
                    known = Some(spans((left, right), &open));
                }
                let parts = known.clone().unwrap_or_default();
                if y == top {
                    known = None;
                }
                for part in parts {
                    let own = |by_x: i8, by_y: i8| {
                        let x = part.start.wrapping_add_signed(by_x.into());
                        plane.line(x, local(y).wrapping_add_signed(by_y.into()), part.len())
                    };
                    let next = own(by_x, by_y);
                    let before = own(by_x.wrapping_neg(), by_y.wrapping_neg());
                    let now = own(0, 0);
                    let to = to.get_mut(part.clone()).unwrap_or_default();
                    along(to, now, (next, before), (list, most));
                }
            }
        }
        if map.some_kept {
            let own = plane.line(left, local(y), count);
            let to = to.get_mut(left..right).unwrap_or_default();
            for (x, (to, own)) in (left..right).zip(to.iter_mut().zip(own)) {
                let light = |v: usize, by: u32| u32::try_from(v.wrapping_shl(by)).unwrap_or(0);
                if map.cell(light(x, sub_x), light(y, sub_y)).kept {
                    *to = *own;
                }
            }
        }
    }
}

/// Which samples from the first to the last have both neighbours, as `open` says.
fn spans((left, right): (usize, usize), open: &impl Fn(usize) -> bool) -> [Range<usize>; 3] {
    // All between the first and the last are alike.
    let end = right.wrapping_sub(1);
    let middle = left.wrapping_add(1);
    let is_open = end <= middle || open(middle);
    let mut parts = [0..0, 0..0, 0..0];
    if open(left) {
        parts[0] = left..middle;
    }
    if is_open {
        parts[1] = middle..end;
    }
    if end > left && open(end) {
        parts[2] = end..right;
    }
    if is_open && !parts[0].is_empty() {
        (parts[1].start, parts[0]) = (left, 0..0);
    }
    if is_open && !parts[2].is_empty() {
        (parts[1].end, parts[2]) = (right, 0..0);
    }
    parts
}

/// Samples of a row that all have both neighbours along a line: each is offset by how it differs from the two.
fn along<T: Sample>(
    to: &mut [T],
    own: &[T],
    (after, before): (&[T], &[T]),
    (list, most): ([i16; 4], i16),
) {
    for ((slot, own), (after, before)) in to.iter_mut().zip(own).zip(after.iter().zip(before)) {
        // (Samples have 12 bits at most: they are compared, and added to, as numbers that may be less than 0.)
        let v = own.wide();
        let than = |other: i16| i16::from(v > other).wrapping_sub(i16::from(v < other));
        let which = than(after.wide()).wrapping_add(than(before.wide()));
        *slot = T::near_short(v.wrapping_add(picked(which, WHICH, list)), most);
    }
}

/// The offset whose name is `which`, if there is one: nothing is looked up, so that a compiler makes vectors of it.
#[inline]
fn picked(which: i16, names: [i16; 4], offsets: [i16; 4]) -> i16 {
    names.iter().zip(offsets).fold(0, |all, (&name, by)| if which == name { by } else { all })
}

/// For the nine squares round one and itself, whether samples of them are looked at.
fn around(map: &Map, which: u32) -> [bool; 9] {
    let mut out = [true; 9];
    let grid = &map.grid;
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
        let later = map.slice(if other_at < own_at { which } else { other });
        *slot = (own_tile == other_tile || map.across_tiles)
            && (map.is_same_slice(which, other) || later.is_none_or(|own| own.across));
    }
    out
}
