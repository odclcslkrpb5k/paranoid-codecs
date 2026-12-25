//! Planes of samples, and what is done to them once all are there: filters, and making them larger (Annexes J and K).
#![expect(clippy::many_single_char_names, reason = "places in a small square, or X, Y and B")]

use crate::header::{Depth, Filter};
use crate::num::{at, long, parts, real, rem, set};
use crate::{Error, Work, many};

/// Work for a sample: to be moved; in the first filter; for each neighbour in the second, of three colours; and for one
/// that is made of 25 others.
const MOVE_WORK: u64 = 2;
const BREAD_WORK: u64 = 4;
const EDGE_WORK: u64 = 8;
const LARGER_WORK: u64 = 12;

#[derive(Clone, Debug, Default)]
pub(crate) struct Plane {
    pub(crate) w: usize,
    pub(crate) h: usize,
    pub(crate) data: Vec<f32>,
}

impl Plane {
    pub(crate) fn new(w: usize, h: usize) -> Result<Self, Error> {
        let count = w.checked_mul(h).ok_or(Error::OutOfMemory)?;
        Ok(Self { w, h, data: many(count, 0.0)? })
    }

    pub(crate) fn row(&self, y: usize) -> &[f32] {
        let from = self.data.get(y.saturating_mul(self.w)..).unwrap_or_default();
        from.get(..self.w).unwrap_or(from)
    }

    pub(crate) fn row_mut(&mut self, y: usize) -> &mut [f32] {
        let from = self.data.get_mut(y.saturating_mul(self.w)..).unwrap_or_default();
        let count = self.w.min(from.len());
        from.get_mut(..count).unwrap_or_default()
    }

    pub(crate) fn copy(&self) -> Result<Self, Error> {
        let mut own = Self::new(self.w, self.h)?;
        crate::num::copy(&self.data, &mut own.data);
        Ok(own)
    }

    /// Leaves the rows from `first` on, and none after so many.
    pub(crate) fn keep(&mut self, first: usize, count: usize) {
        let from = first.saturating_mul(self.w).min(self.data.len());
        self.data.copy_within(from.., 0);
        let left = self.data.len().saturating_sub(from);
        self.data.truncate(left.min(count.saturating_mul(self.w)));
        self.h = self.h.saturating_sub(first).min(count);
    }

    /// Leaves the top left part, if there is more.
    pub(crate) fn cut(&mut self, w: usize, h: usize) {
        let (w, h) = (w.min(self.w), h.min(self.h));
        if w < self.w {
            for y in 1..h {
                let from = y.wrapping_mul(self.w);
                let to = y.wrapping_mul(w);
                // (Each row goes before where it was, so the two are apart or it goes from left to right.)
                for x in 0..w {
                    let v = at(&self.data, from.wrapping_add(x));
                    crate::num::set(&mut self.data, to.wrapping_add(x), v);
                }
            }
        }
        self.data.truncate(w.wrapping_mul(h));
        (self.w, self.h) = (w, h);
    }
}

/// Where a place outside is when what is there is mirrored.
pub(crate) fn mirror(at: usize, before: usize, all: usize) -> usize {
    // (There and back again is twice as far; what is `before` the first counts from there.)
    let twice = all.wrapping_mul(2).max(1);
    // (So far before the first is as far after it, less one.)
    let own = at.checked_sub(before).unwrap_or(before.wrapping_sub(at).wrapping_sub(1));
    let own = rem(own, twice);
    if own < all { own } else { twice.wrapping_sub(1).wrapping_sub(own) }
}

/// Some rows of a plane as they were, with some samples more on each side, mirrored; the plane may change meanwhile.
struct Window {
    edge: usize,
    /// Twice `edge` and one, row `y` being at the place that is left of it when divided by how many there are.
    rows: Vec<Vec<f32>>,
}

impl Window {
    /// Those round the first row.
    fn new(plane: &Plane, edge: usize) -> Result<Self, Error> {
        let count = edge.wrapping_mul(2).wrapping_add(1);
        let mut rows = Vec::new();
        for i in 0..count {
            let mut row = many(plane.w.saturating_add(count), 0.0)?;
            load(plane.row(mirror(i, edge, plane.h)), edge, &mut row);
            crate::push(&mut rows, row)?;
        }
        Ok(Self { edge, rows })
    }

    /// Goes on to those round row `y`, the one after.
    fn advance(&mut self, plane: &Plane, y: usize) {
        // (The first goes to the end.)
        for i in 1..self.rows.len() {
            self.rows.swap(i.wrapping_sub(1), i);
        }
        let next = y.wrapping_add(self.edge);
        let from = mirror(next, 0, plane.h);
        let Some((last, others)) = self.rows.split_last_mut() else { return };
        if from == next {
            load(plane.row(next), self.edge, last);
        } else {
            // (That row may be another by now. The first here is `edge` before `y`.)
            let held = from.wrapping_add(self.edge).wrapping_sub(y);
            if let Some(own) = others.get(held) {
                crate::num::copy(own, last);
            }
        }
    }

    /// The row `down` after the first there is, from `across` after its first sample on.
    #[inline]
    fn from(&self, down: usize, across: usize) -> &[f32] {
        self.rows.get(down).and_then(|r| r.get(across..)).unwrap_or_default()
    }
}

fn load(row: &[f32], edge: usize, out: &mut [f32]) {
    for (i, slot) in (0..edge).zip(&mut *out) {
        *slot = at(row, mirror(i, edge, row.len()));
    }
    let rest = out.get_mut(edge..).unwrap_or_default();
    rest.iter_mut().zip(row).for_each(|(slot, v)| *slot = *v);
    let after = rest.get_mut(row.len()..).unwrap_or_default();
    for (i, slot) in (row.len()..).zip(after).take(edge) {
        *slot = at(row, mirror(i, 0, row.len()));
    }
}

/// How whole numbers of the file are samples: fractions of the largest, or numbers with an exponent.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Samples {
    depth: Depth,
    whole: f64,
}

impl Samples {
    pub(crate) fn new(depth: Depth) -> Self {
        let most = 1u32.checked_shl(depth.bits).unwrap_or(0).wrapping_sub(1);
        Self { depth, whole: 1.0 / f64::from(most.max(1)) }
    }

    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "`as` takes the nearest there is"
    )]
    #[inline]
    pub(crate) fn of(&self, v: i32) -> f32 {
        let Depth { bits, exponent } = self.depth;
        if exponent == 0 {
            return (f64::from(v) * self.whole) as f32;
        }
        if bits == 32 {
            return f32::from_bits(v.cast_unsigned());
        }
        // (Up to 8 bits of exponent, and 23 of fraction.)
        let fraction = bits.wrapping_sub(exponent).wrapping_sub(1);
        let mask = |bits: u32| 1i32.wrapping_shl(bits).wrapping_sub(1);
        let e = v.wrapping_shr(fraction) & mask(exponent);
        let part = real(v & mask(fraction)) / real(1i32.wrapping_shl(fraction));
        let bias = mask(exponent.wrapping_sub(1));
        let size = if e == 0 {
            part * 2f32.powi(1i32.wrapping_sub(bias))
        } else {
            (1.0 + part) * 2f32.powi(e.wrapping_sub(bias))
        };
        if v.wrapping_shr(bits.wrapping_sub(1)) & 1 == 1 { -size } else { size }
    }
}

/// A plane twice as wide, or as high: each sample is three parts of the nearest and one of the next.
pub(crate) fn double(plane: &Plane, across: bool, work: &mut Work) -> Result<Plane, Error> {
    let (w, h) = (plane.w, plane.h);
    work.spend(long(plane.data.len()).saturating_mul(4))?;
    let mix = |near: f32, next: f32| 0.75 * near + 0.25 * next;
    let twice = |v: usize| v.checked_mul(2).ok_or(Error::OutOfMemory);
    if across {
        let mut out = Plane::new(twice(w)?, h)?;
        for y in 0..h {
            let row = plane.row(y);
            let mut before = at(row, 0usize);
            let nexts = row.iter().skip(1).chain(row.last());
            let (pairs, _) = out.row_mut(y).as_chunks_mut::<2>();
            for ((pair, &own), &next) in pairs.iter_mut().zip(row).zip(nexts) {
                *pair = [mix(own, before), mix(own, next)];
                before = own;
            }
        }
        return Ok(out);
    }
    let mut out = Plane::new(w, twice(h)?)?;
    for y in 0..out.h {
        let own = y / 2;
        let next = if y % 2 == 0 { own.saturating_sub(1) } else { own.wrapping_add(1) };
        let both = plane.row(own).iter().zip(plane.row(next.min(h.saturating_sub(1))));
        out.row_mut(y).iter_mut().zip(both).for_each(|(slot, (a, b))| *slot = mix(*a, *b));
    }
    Ok(out)
}

/// The filter named for a Swiss bread: each sample with some of those next to it and across from it.
pub(crate) fn soften(
    planes: &mut [Plane; 3],
    weights: &[(f32, f32); 3],
    work: &mut Work,
) -> Result<(), Error> {
    for (plane, &(next, across)) in planes.iter_mut().zip(weights) {
        work.spend(long(plane.data.len()).saturating_mul(BREAD_WORK))?;
        let all = 1.0 / (1.0 + 4.0 * (next + across));
        let (next, across) = (next * all, across * all);
        let mut window = Window::new(plane, 1)?;
        for y in 0..plane.h {
            if y > 0 {
                window.advance(plane, y);
            }
            let of = |down: usize| {
                let own = window.from(down, 0).iter().zip(window.from(down, 1));
                own.zip(window.from(down, 2))
            };
            let near = of(0).zip(of(1)).zip(of(2));
            for (slot, ((above, own), below)) in plane.row_mut(y).iter_mut().zip(near) {
                let ((a, b), c) = above;
                let ((d, own), e) = own;
                let ((f, g), h) = below;
                *slot = own * all + (d + e + b + g) * next + (a + c + f + h) * across;
            }
        }
    }
    Ok(())
}

/// How strong the filter that keeps edges is.
#[derive(Debug)]
pub(crate) enum Strength<'a> {
    Same(f32),
    /// For each block, and how many a row has.
    Blocks(&'a [f32], usize),
}

/// What a block's strength is divided by; and from which strength on nothing is done.
pub(crate) const STRENGTH: f32 = -1.171_572_9;
const NOTHING: f32 = -3.905_243;

/// Neighbours: how far down and across, from two up and to the left.
const FAR: [(usize, usize); 12] = [
    (0, 2),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 0),
    (2, 1),
    (2, 3),
    (2, 4),
    (3, 1),
    (3, 2),
    (3, 3),
    (4, 2),
];
const NEAR: [(usize, usize); 4] = [(1, 2), (2, 1), (2, 3), (3, 2)];

/// The filter that evens out what is not an edge, in up to three passes.
pub(crate) fn smooth(
    planes: &mut [Plane; 3],
    filter: &Filter,
    strength: &Strength<'_>,
    work: &mut Work,
) -> Result<(), Error> {
    let mut pass = |scale: f32, near: &[(usize, usize)], plus: bool| {
        smooth_once(planes, filter, strength, scale, near, plus, work)
    };
    if filter.passes >= 3 {
        pass(filter.first, &FAR, true)?;
    }
    if filter.passes >= 1 {
        pass(1.0, &NEAR, true)?;
    }
    if filter.passes >= 2 {
        pass(filter.last, &NEAR, false)?;
    }
    Ok(())
}

/// One pass. `plus`: samples are compared with those next to them, not alone.
fn smooth_once(
    planes: &mut [Plane; 3],
    filter: &Filter,
    strength: &Strength<'_>,
    scale: f32,
    near: &[(usize, usize)],
    plus: bool,
    work: &mut Work,
) -> Result<(), Error> {
    /// What is compared reaches so far: two to a neighbour and one from there.
    const EDGE: usize = 3;
    let [first, second, third] = planes;
    let (w, h) = (first.w, first.h);
    let each = if plus { EDGE_WORK } else { EDGE_WORK / 2 };
    let count = long(w).saturating_mul(long(h)).saturating_mul(long(near.len()));
    work.spend(count.saturating_mul(each))?;
    let mut windows =
        [Window::new(first, EDGE)?, Window::new(second, EDGE)?, Window::new(third, EDGE)?];
    // For each sample of a row: how strong; how far off a neighbour is; and the sum of the weights, and of samples.
    let mut own = many(w, 0f32)?;
    let mut apart = many(w, 0f32)?;
    let mut gaps = many(w.saturating_add(2), 0f32)?;
    let mut total = many(w, 0f32)?;
    let mut sums = [many(w, 0f32)?, many(w, 0f32)?, many(w, 0f32)?];
    let whole = scale * 1.65;
    for y in 0..h {
        if y > 0 {
            for (window, plane) in windows.iter_mut().zip(&*planes) {
                window.advance(plane, y);
            }
        }
        if !strengths(&mut own, strength, y, whole, filter.border) {
            continue;
        }
        total.fill(1.0);
        for (sum, window) in sums.iter_mut().zip(&windows) {
            sum.iter_mut().zip(window.from(EDGE, EDGE)).for_each(|(slot, v)| *slot = *v);
        }
        for &(down, across) in near {
            apart.fill(0.0);
            for (window, scale) in windows.iter().zip(filter.scale) {
                compare(window, (down, across), plus, scale, &mut gaps, &mut apart);
            }
            for ((v, own), total) in apart.iter_mut().zip(&own).zip(&mut total) {
                *v = (1.0 + *v * own).max(0.0);
                *total += *v;
            }
            for (sum, window) in sums.iter_mut().zip(&windows) {
                let from = window.from(down.wrapping_add(1), across.wrapping_add(1));
                for ((slot, v), weight) in sum.iter_mut().zip(from).zip(&apart) {
                    *slot += v * weight;
                }
            }
        }
        for (plane, sum) in planes.iter_mut().zip(&sums) {
            let all = sum.iter().zip(&total).zip(&own);
            for (slot, ((sum, total), own)) in plane.row_mut(y).iter_mut().zip(all) {
                if *own <= 0.0 {
                    *slot = sum / total;
                }
            }
        }
    }
    Ok(())
}

/// How strong the filter is for each sample of a row (more than 0: not at all); and whether it is so for any.
fn strengths(own: &mut [f32], strength: &Strength<'_>, y: usize, whole: f32, border: f32) -> bool {
    let outer = matches!(y % 8, 0 | 7);
    let mut any = false;
    for (x, block) in crate::num::numbered(own.chunks_mut(8)) {
        let v = match strength {
            Strength::Same(v) => *v,
            Strength::Blocks(all, wide) => at(all, (y / 8).wrapping_mul(*wide).wrapping_add(x)),
        };
        if v < NOTHING || v.is_nan() {
            block.fill(1.0);
            continue;
        }
        any = true;
        let edge = v * whole * border;
        block.fill(if outer { edge } else { v * whole });
        set(block, 0, edge);
        set(block, 7, edge);
    }
    any
}

/// Adds how far what is round each sample of a row is from what is round a neighbour.
fn compare(
    window: &Window,
    (down, across): (usize, usize),
    plus: bool,
    scale: f32,
    gaps: &mut [f32],
    apart: &mut [f32],
) {
    gap(window, 0, (down, across), scale, gaps);

    if !plus {
        apart.iter_mut().zip(middle(gaps)).for_each(|(slot, v)| *slot += v);
        return;
    }
    // (Each with those left and right of it.)
    let after = gaps.get(2..).unwrap_or_default();
    for ((slot, (a, b)), c) in apart.iter_mut().zip(gaps.iter().zip(middle(gaps))).zip(after) {
        *slot += a + b + c;
    }
    for row in [1, usize::MAX] {
        gap(window, row, (down, across), scale, gaps);
        apart.iter_mut().zip(middle(gaps)).for_each(|(slot, v)| *slot += v);
    }
}

/// Gaps but the first, which is one to the left.
fn middle(gaps: &[f32]) -> &[f32] {
    gaps.get(1..).unwrap_or_default()
}

/// How far samples of the row `row` below this one are from those of a neighbour, from one to the left on.
fn gap(window: &Window, row: usize, (down, across): (usize, usize), scale: f32, gaps: &mut [f32]) {
    // Neighbours count from two up and to the left, and rows from three up.
    let own = window.from(row.wrapping_add(3), 2);
    let other = window.from(row.wrapping_add(down).wrapping_add(1), across);
    for ((slot, a), b) in gaps.iter_mut().zip(own).zip(other) {
        *slot = (a - b).abs() * scale;
    }
}

/// `by` (2, 4 or 8) times as wide and high: each sample is made of the 25 round it, and is never beyond them.
pub(crate) fn enlarge(
    plane: &Plane,
    by: usize,
    larger: &[Vec<f32>; 3],
    work: &mut Work,
) -> Result<Plane, Error> {
    let [two, four, eight] = larger;
    let weights = match by {
        2 => two,
        4 => four,
        8 => eight,
        _ => return plane.copy(),
    };
    let (w, h) = (plane.w, plane.h);
    let (wide, high) = (w.saturating_mul(by), h.saturating_mul(by));
    work.spend(long(wide).saturating_mul(long(high)).saturating_mul(LARGER_WORK))?;
    let half = by / 2;
    let kernel = |down: usize, across: usize| -> [f32; 25] {
        // (Of a square that is the same turned over, half is given, row by row; and it is mirrored for the other sides.)
        let turn = |own: usize, i: usize| {
            if own < half {
                own.wrapping_mul(5).wrapping_add(i)
            } else {
                by.wrapping_sub(1).wrapping_sub(own).wrapping_mul(5).wrapping_add(4).wrapping_sub(i)
            }
        };
        std::array::from_fn(|i| {
            let (a, b) = (turn(down, i / 5), turn(across, i % 5));
            let (low, high) = (a.min(b), a.max(b));
            let before = low.wrapping_mul(low.wrapping_sub(1)) / 2;
            let row = half.wrapping_mul(5).wrapping_mul(low).wrapping_sub(before);
            at(weights, row.wrapping_add(high).wrapping_sub(low))
        })
    };
    let mut out = Plane::new(wide, high)?;
    let mut window = Window::new(plane, 2)?;
    let (mut least, mut most) = (many(w, 0f32)?, many(w, 0f32)?);
    let mut sums = many(w, 0f32)?;
    for y in 0..h {
        if y > 0 {
            window.advance(plane, y);
        }
        least.fill(f32::MAX);
        most.fill(f32::MIN);
        for i in 0..25usize {
            let from = window.from(i / 5, i % 5);
            for ((least, most), v) in least.iter_mut().zip(&mut most).zip(from) {
                *least = least.min(*v);
                *most = most.max(*v);
            }
        }
        for down in 0..by {
            let row = out.row_mut(y.wrapping_mul(by).wrapping_add(down));
            for across in 0..by {
                sums.fill(0.0);
                for (i, much) in (0usize..usize::MAX).zip(kernel(down, across)) {
                    let from = window.from(i / 5, i % 5);
                    sums.iter_mut().zip(from).for_each(|(slot, v)| *slot += v * much);
                }
                let slots = row.iter_mut().skip(across).step_by(by);
                for (slot, ((sum, least), most)) in slots.zip(sums.iter().zip(&least).zip(&most)) {
                    *slot = sum.max(*least).min(*most);
                }
            }
        }
    }
    Ok(out)
}

/// What it is worth to go through so many samples once.
pub(crate) fn passing(samples: usize) -> u64 {
    long(samples).saturating_mul(MOVE_WORK)
}

/// How many samples smaller a side is that was halved so often.
pub(crate) fn part(side: usize, times: u32) -> usize {
    parts(side, 1usize.checked_shl(times).unwrap_or(usize::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrored_places() {
        let all = |size: usize| -> Vec<usize> { (0..9).map(|i| mirror(i, 3, size)).collect() };
        assert_eq!(all(3), [2, 1, 0, 0, 1, 2, 2, 1, 0]);
        assert_eq!(all(1), [0; 9]);
        assert_eq!(all(2), [1, 1, 0, 0, 1, 1, 0, 0, 1]);
    }

    /// A filter in place gives what it does out of place, however few rows there are.
    #[test]
    fn windows_keep_what_was() {
        for h in 1..9 {
            let mut plane = Plane::new(3, h).unwrap();
            plane.data.iter_mut().zip(1u8..).for_each(|(slot, v)| *slot = v.into());
            let old = plane.copy().unwrap();
            let mut window = Window::new(&plane, 3).unwrap();
            for y in 0..h {
                if y > 0 {
                    window.advance(&plane, y);
                }
                for down in 0..7 {
                    let from = old.row(mirror(y + down, 3, h));
                    assert_eq!(window.from(down, 3)[..3], *from, "{h} {y} {down}");
                }
                plane.row_mut(y).fill(0.0);
            }
        }
    }
}
