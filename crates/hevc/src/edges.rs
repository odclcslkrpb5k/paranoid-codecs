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

/// So many samples along an edge are filtered at a time: those of [`CELLS`] cells.
const LONG: usize = 16;
/// Cells are four samples long, and each has its own strength.
const CELLS: usize = LONG / 4;

type Lanes = [i16; LONG];
/// Four samples before an edge, and four after it, of each line across it.
type Around = [Lanes; 8];

/// The place of an edge in a plane.
#[derive(Clone, Copy)]
struct Place {
    /// Its first sample after it.
    from: usize,
    /// It is between rows, and not between columns.
    is_down: bool,
    stride: usize,
}

/// How the edge of a cell is filtered.
#[derive(Clone, Copy, Default)]
struct How {
    /// 0 for one that is not.
    flat: i16,
    change: i16,
    /// The samples before it, and after it, stay as they are.
    kept: (bool, bool),
}

/// For each lane that of its cell.
fn spread(own: [i16; CELLS]) -> Lanes {
    let mut to = [0; LONG];
    for (to, own) in to.as_chunks_mut::<4>().0.iter_mut().zip(own) {
        *to = [own; 4];
    }
    to
}

/// Two lines put together, sample by sample: the first halves of both, and the second.
#[inline]
fn mixed<T: Copy + Default>(a: &[T; LONG], b: &[T; LONG]) -> [[T; LONG]; 2] {
    let mut to = [[T::default(); LONG]; 2];
    for (half, to) in [0, LONG / 2].into_iter().zip(&mut to) {
        for (i, to) in (half..LONG).zip(to.as_chunks_mut::<2>().0) {
            *to = [at(a, i), at(b, i)];
        }
    }
    to
}

/// Each line with the one that is four after it. (Of samples in lines, whose place among all is a number of seven bits, each goes to where that
/// number is turned by one bit: so four times this makes columns of 16 rows of eight, and three times more makes rows of them again.)
#[inline]
fn turn<T: Copy + Default>(own: &[[T; LONG]; 8]) -> [[T; LONG]; 8] {
    let mut to = [[T::default(); LONG]; 8];
    for (i, to) in (0..4usize).zip(to.as_chunks_mut::<2>().0) {
        *to = mixed(&at(own, i), &at(own, i.wrapping_add(4)));
    }
    to
}

fn wide<T: Sample>(own: &[[T; LONG]; 8]) -> Around {
    let mut to = [[0; LONG]; 8];
    for (to, own) in to.iter_mut().zip(own) {
        to.iter_mut().zip(own).for_each(|(to, own)| *to = own.wide());
    }
    to
}

fn load<T: Sample>(samples: &[T], place: Place) -> Option<Around> {
    let mut all = [[T::default(); LONG]; 8];
    if place.is_down {
        let mut from = place.from.wrapping_sub(place.stride.wrapping_mul(4));
        for row in &mut all {
            *row = *samples.get(from..)?.first_chunk::<LONG>()?;
            from = from.wrapping_add(place.stride);
        }
        return Some(wide(&all));
    }
    let mut from = place.from.wrapping_sub(4);
    for row in all.as_flattened_mut().as_chunks_mut::<8>().0 {
        *row = *samples.get(from..)?.first_chunk::<8>()?;
        from = from.wrapping_add(place.stride);
    }
    Some(wide(&turn(&turn(&turn(&turn(&all))))))
}

fn store<T: Sample>(samples: &mut [T], place: Place, all: &Around, most: i16) {
    let mut own = [[T::default(); LONG]; 8];
    for (to, own) in own.iter_mut().zip(all) {
        to.iter_mut().zip(own).for_each(|(to, own)| *to = T::near_short(*own, most));
    }
    if place.is_down {
        let mut from = place.from.wrapping_sub(place.stride.wrapping_mul(3));
        for row in own.iter().skip(1).take(6) {
            let to = samples.get_mut(from..).and_then(|own| own.first_chunk_mut::<LONG>());
            let Some(to) = to else { return };
            *to = *row;
            from = from.wrapping_add(place.stride);
        }
        return;
    }
    let own = turn(&turn(&turn(&own)));
    let mut from = place.from.wrapping_sub(4);
    for row in own.as_flattened().as_chunks::<8>().0 {
        let to = samples.get_mut(from..).and_then(|own| own.first_chunk_mut::<8>());
        let Some(to) = to else { return };
        *to = *row;
        from = from.wrapping_add(place.stride);
    }
}

/// The edges of light of some cells in a line (§8.7.2.5.3, §8.7.2.5.7).
fn light<T: Sample>(samples: &mut [T], place: Place, how: &[How; CELLS], most: i16) {
    let Some(p) = load(samples, place) else { return };
    let bent = |a: &Lanes, b: &Lanes, c: &Lanes| {
        let mut to = [0; LONG];
        for (i, to) in (0..LONG).zip(&mut to) {
            let twice = at(b, i).wrapping_mul(2);
            *to = at(a, i).wrapping_sub(twice).wrapping_add(at(c, i)).wrapping_abs();
        }
        to
    };
    let (before, after) = (bent(&p[1], &p[2], &p[3]), bent(&p[6], &p[5], &p[4]));
    // (All bits of a number, or none, for each lane.)
    let (mut strong, mut weak, mut more) = ([0; CELLS], [0; CELLS], [[0; CELLS]; 2]);
    for (cell, how) in (0..CELLS).zip(how) {
        let (flat, change) = (i32::from(how.flat), i32::from(how.change));
        // (Only the first and the last line of a cell are looked at.)
        let ends = [cell.wrapping_mul(4), cell.wrapping_mul(4).wrapping_add(3)];
        let of = |own: &Lanes| ends.map(|line| i32::from(at(own, line)));
        let (before, after) = (of(&before), of(&after));
        let (before_all, after_all) =
            (before[0].wrapping_add(before[1]), after[0].wrapping_add(after[1]));
        if before_all.wrapping_add(after_all) >= flat {
            continue;
        }
        let is_strong = |line: usize, both: i32| {
            let far = |a: usize, b: usize| {
                let of = |own: usize| i32::from(at(&at(&p, own), line));
                of(a).wrapping_sub(of(b)).abs()
            };
            both.wrapping_mul(2) < flat.wrapping_shr(2)
                && far(0, 3).wrapping_add(far(4, 7)) < flat.wrapping_shr(3)
                && far(3, 4) < change.wrapping_mul(5).wrapping_add(1).wrapping_shr(1)
        };
        let is_strong = is_strong(ends[0], before[0].wrapping_add(after[0]))
            && is_strong(ends[1], before[1].wrapping_add(after[1]));
        let side = flat.wrapping_add(flat.wrapping_shr(1)).wrapping_shr(3);
        let put = |to: &mut [i16; CELLS], is_on: bool| {
            if let Some(to) = to.get_mut(cell) {
                *to = if is_on { -1 } else { 0 };
            }
        };
        put(&mut strong, is_strong);
        put(&mut weak, !is_strong);
        let [left, right] = &mut more;
        put(left, before_all < side);
        put(right, after_all < side);
    }
    if strong == [0; CELLS] && weak == [0; CELLS] {
        return;
    }
    let change = spread(how.map(|own| own.change));
    let mut new = p;
    if weak != [0; CELLS] {
        new = pick(&weakly(&p, &change, more.map(spread), most), &new, &spread(weak));
    }
    if strong != [0; CELLS] {
        new = pick(&strongly(&p, &change), &new, &spread(strong));
    }
    if how.iter().any(|own| own.kept.0 || own.kept.1) {
        let kept = |is_after: bool| {
            spread(
                how.map(|own| if is_after { own.kept.1 } else { own.kept.0 })
                    .map(|own| if own { -1 } else { 0 }),
            )
        };
        let (first, last) = (pick(&p, &new, &kept(false)), pick(&p, &new, &kept(true)));
        new = [first[0], first[1], first[2], first[3], last[4], last[5], last[6], last[7]];
    }
    store(samples, place, &new, most);
}

/// Of each lane that of the first where all bits are set, and else that of the other.
#[inline]
fn pick(own: &Around, other: &Around, which: &Lanes) -> Around {
    let mut to = *other;
    for (to, own) in to.iter_mut().zip(own) {
        for ((to, own), which) in to.iter_mut().zip(own).zip(which) {
            *to = (own & which) | (*to & !which);
        }
    }
    to
}

#[inline]
fn add(a: &Lanes, b: &Lanes) -> Lanes {
    let mut to = *a;
    to.iter_mut().zip(b).for_each(|(to, own)| *to = to.wrapping_add(*own));
    to
}

/// Three samples on each side. (Of 12 bits the largest sum is 8 times 4095 and 4, which is just less than 32768.)
#[inline]
fn strongly(p: &Around, change: &Lanes) -> Around {
    // A sum with bits cut off, no further from what was there than is said.
    let near = |sum: Lanes, shift: u32, own: &Lanes| {
        let half = 1i16.wrapping_shl(shift).wrapping_shr(1);
        let mut to = sum;
        for (to, (own, change)) in to.iter_mut().zip(own.iter().zip(change)) {
            let v = to.wrapping_add(half).wrapping_shr(shift);
            let most = change.wrapping_mul(2);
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
#[inline]
fn weakly(p: &Around, change: &Lanes, more: [Lanes; 2], most: i16) -> Around {
    let within = |v: i16, most: i16| v.max(most.wrapping_neg()).min(most);
    let [_, p2, p1, p0, q0, q1, q2, _] = p;
    let mut by = [0i16; LONG];
    let mut is_some = [0i16; LONG];
    for (i, (by, is_some)) in (0..LONG).zip(by.iter_mut().zip(&mut is_some)) {
        let inner = at(q0, i).wrapping_sub(at(p0, i));
        let outer = at(q1, i).wrapping_sub(at(p1, i));
        // Nine times the one less three times the other. (Of 12 bits that may be more than there is room for: then it is the most there is, which
        // is so much more than a change may be that it is cut all the same, and more than ten times that where the whole number is.)
        let third = inner.wrapping_mul(3).wrapping_sub(outer);
        let own = third.wrapping_mul(2).saturating_add(third).saturating_add(8).wrapping_shr(4);
        // All bits of it, or none: a line that differs more is as it is meant to be.
        let far = at(change, i).wrapping_mul(10);
        *is_some = if own.wrapping_abs() < far { -1 } else { 0 };
        *by = within(own, at(change, i)) & *is_some;
    }
    let next = |far: &Lanes, own: &Lanes, near: &Lanes, sign: i16, more: &Lanes| {
        let mut to = *own;
        for (i, to) in (0..LONG).zip(&mut to) {
            let mean = at(far, i).wrapping_add(at(near, i)).wrapping_add(1).wrapping_shr(1);
            let by = (at(&by, i) ^ sign).wrapping_sub(sign);
            let by = mean.wrapping_sub(*to).wrapping_add(by).wrapping_shr(1);
            let by = within(by, at(change, i).wrapping_shr(1)) & at(&is_some, i) & at(more, i);
            *to = to.wrapping_add(by).max(0).min(most);
        }
        to
    };
    let mut new = *p;
    new[2] = next(p2, p1, p0, 0, &more[0]);
    new[5] = next(q2, q1, q0, -1, &more[1]);
    let [_, _, _, p0, q0, ..] = &mut new;
    for ((p0, q0), by) in p0.iter_mut().zip(q0).zip(by) {
        *p0 = p0.wrapping_add(by).max(0).min(most);
        *q0 = q0.wrapping_sub(by).max(0).min(most);
    }
    new
}

/// One edge of a colour.
struct Edge {
    place: Place,
    /// How many samples there are along it.
    count: usize,
    change: i32,
    kept: (bool, bool),
    most: i32,
}

fn get<T: Sample>(samples: &[T], i: usize) -> i32 {
    at(samples, i).into()
}

/// §8.7.2.5.8.
fn colour<T: Sample>(samples: &mut [T], edge: &Edge) {
    let Edge { place, count, change, most, .. } = *edge;
    let Place { from, is_down, stride } = place;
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
        let strongest = whole.map.squares.get(size(which)).map_or([0; 2], |own| own.strongest);
        // (Of colours only the strongest are filtered: those of blocks that are predicted from the picture itself.)
        let count = match at(&strongest, is_down.into()) {
            0 => 0,
            1 => 1,
            _ => whole.shape.count(),
        };
        for (number, plane) in (0..count).zip(planes.iter_mut()) {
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
        let map = self.whole.map;
        let format = self.whole.shape.format;
        let (sub_x, sub_y) = format.shifts(number);
        let depth = self.whole.shape.depth(number);
        let of = Level {
            number,
            shift: u32::from(depth).wrapping_sub(8),
            more: match number {
                0 => 0,
                1 => self.whole.settings.colour_steps.0.into(),
                _ => self.whole.settings.colour_steps.1.into(),
            },
            is_halved: format.halved.0 && format.halved.1,
        };
        let side = 1u32.wrapping_shl(map.grid.side);
        let bottom = self.top.wrapping_add(side).min(map.high.wrapping_mul(4));
        let from = |x: u32, y: u32| {
            let line = size(y.wrapping_sub(self.top).wrapping_shr(sub_y)).wrapping_add(ABOVE);
            line.wrapping_mul(plane.stride).wrapping_add(size(x.wrapping_shr(sub_x)))
        };
        let (is_down, stride) = (self.is_down, plane.stride);
        if number == 0 {
            let most = i16::MAX.wrapping_shr(15u32.wrapping_sub(depth.into()));
            // Edges are eight samples apart. Some cells along them are filtered at once, all of them in this square.
            let (apart_x, apart_y) = if is_down { (16, 8) } else { (8, 16) };
            for y in (self.top..bottom).step_by(apart_y) {
                for x in (self.left..self.left.wrapping_add(side)).step_by(apart_x) {
                    let strengths = map.strengths(x, y, is_down);
                    if strengths == [0; CELLS] {
                        continue;
                    }
                    let mut how = [How::default(); CELLS];
                    let mut cell = (x, y);
                    for (how, strength) in how.iter_mut().zip(strengths) {
                        if strength > 0 {
                            *how = self.how(of, cell, strength);
                        }
                        let along = if is_down { &mut cell.0 } else { &mut cell.1 };
                        *along = along.wrapping_add(4);
                    }
                    let own = Place { from: from(x, y), is_down, stride };
                    light(&mut plane.samples, own, &how, most);
                }
            }
            return;
        }
        // (Edges of colours are eight samples of the plane apart.)
        let apart = |sub: u32, over: bool| if over { 8u32.wrapping_shl(sub) } else { 4 };
        let (apart_x, apart_y) = (apart(sub_x, !is_down), apart(sub_y, is_down));
        for y in (self.top..bottom).step_by(size(apart_y).max(1)) {
            let strengths = map.edges(self.left, y, size(side / 4), is_down);
            let mut next = self.left;
            for own in strengths.chunks(size(apart_x / 4).max(1)) {
                let x = next;
                next = next.wrapping_add(apart_x);
                if own.first().is_none_or(|own| *own < 2) {
                    continue;
                }
                let how = self.how(of, (x, y), 2);
                let edge = Edge {
                    place: Place { from: from(x, y), is_down, stride },
                    count: size(4u32.wrapping_shr(if is_down { sub_x } else { sub_y })),
                    change: how.change.into(),
                    kept: how.kept,
                    most: 1i32.wrapping_shl(depth.into()).wrapping_sub(1),
                };
                colour(&mut plane.samples, &edge);
            }
        }
    }

    /// How the edge at the left of a cell or above it is filtered (§8.7.2.5.3).
    fn how(&self, of: Level, (x, y): (u32, u32), strength: u8) -> How {
        let map = self.whole.map;
        let other = if self.is_down {
            map.cell(x, y.wrapping_sub(1))
        } else {
            map.cell(x.wrapping_sub(1), y)
        };
        let own = map.cell(x, y);
        let step = i32::from(own.step).wrapping_add(other.step.into());
        let mut step = step.wrapping_add(1).wrapping_shr(1);
        if of.number > 0 {
            step = colour_step(step.wrapping_add(of.more), of.is_halved);
        }
        let look = |table: &[u8], more: i32, most: i32| {
            let i = usize::try_from(step.wrapping_add(more).max(0).min(most));
            i16::from(at(table, i.unwrap_or(0))).wrapping_shl(of.shift)
        };
        let twice = |v: i8| i32::from(v).wrapping_mul(2);
        let change = twice(self.strengths.change).wrapping_add(if strength > 1 { 2 } else { 0 });
        How {
            flat: look(&FLAT, twice(self.strengths.flat), 51),
            change: look(&CHANGE, change, 53),
            kept: (other.kept, own.kept),
        }
    }
}

/// What of a plane is the same for all its edges.
#[derive(Clone, Copy)]
struct Level {
    number: usize,
    /// How many bits its samples have over eight.
    shift: u32,
    /// Its steps are so much coarser than those of light.
    more: i32,
    is_halved: bool,
}
