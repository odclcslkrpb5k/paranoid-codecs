//! The filter of edges between blocks (§8.8).

use crate::frame::Sample;
use crate::make::{ABOVE, Plane, SQUARE, Whole};
use crate::map::{Cell, Size, colour_square};
use crate::{at, size};

/// How many samples along an edge are filtered at a time.
const LONG: usize = 8;
type Lanes = [i16; LONG];
/// Eight before an edge, and eight after it, of each line across it.
type Around = [Lanes; 16];

/// How much samples next to an edge may differ for it to be filtered, for each level (§8.8.4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Strength {
    /// Of two that are next to each other, on one side.
    side: i16,
    /// Over the edge.
    over: i16,
    /// From here on it is an edge of the picture itself.
    sharp: i16,
}

pub(crate) struct Strengths {
    all: [Strength; 64],
    /// Samples that differ by no more than that are flat.
    flat: i16,
    most: i16,
}

impl Strengths {
    pub(crate) fn new(sharpness: u8, depth: u8) -> Self {
        let up = u32::from(depth).saturating_sub(8);
        let sharpness = i16::from(sharpness);
        let shift = match sharpness {
            0 => 0,
            1..=4 => 1,
            _ => 2,
        };
        let mut all = [Strength::default(); 64];
        for (own, level) in all.iter_mut().zip(0i16..) {
            let mut side = level.wrapping_shr(shift);
            if sharpness > 0 {
                side = side.min(9i16.wrapping_sub(sharpness));
            }
            let side = side.max(1);
            let over = level.wrapping_add(2).wrapping_mul(2).wrapping_add(side);
            *own = Strength {
                side: side.wrapping_shl(up),
                over: over.wrapping_shl(up),
                sharp: level.wrapping_shr(4).wrapping_shl(up),
            };
        }
        let most = 1i16.wrapping_shl(depth.into()).wrapping_sub(1);
        Self { all, flat: 1i16.wrapping_shl(up), most }
    }
}

/// One edge of eight samples, or four at the frame's end.
struct Edge {
    /// Its first sample after it.
    x: usize,
    y: usize,
    /// It is between rows, and not between columns.
    is_down: bool,
    count: usize,
    /// How far the filter may reach: 0 for up to two samples on each side, 1 for three, 2 for seven.
    reach: u8,
    strength: Strength,
}

/// Eight lines of eight samples.
type Square<T> = [[T; LONG]; LONG];

/// (Sample by sample in the place where they stay: as arrays that are handed on a compiler puts them together bit by bit.)
#[inline]
fn widen<T: Sample>(own: &[T], to: &mut Lanes) {
    if let Some(own) = own.first_chunk::<LONG>() {
        for (to, own) in to.iter_mut().zip(own) {
            *to = own.wide();
        }
    }
}

/// The other way.
#[inline]
fn cut<T: Sample>(own: &Lanes, to: &mut [T]) {
    if let Some(to) = to.first_chunk_mut::<LONG>() {
        for (to, own) in to.iter_mut().zip(own) {
            *to = T::cut(*own);
        }
    }
}

fn load<T: Sample>(plane: &Plane<T>, edge: &Edge, far: usize) -> Around {
    let mut all = [[0; LONG]; 16];
    let to = all.get_mut(8usize.wrapping_sub(far)..).unwrap_or_default();
    if edge.is_down {
        let from = edge.y.wrapping_sub(far).wrapping_mul(plane.stride).wrapping_add(edge.x);
        let own = plane.samples.get(from..).unwrap_or_default();
        for (own, to) in own.chunks(plane.stride.max(1)).zip(to).take(far.wrapping_mul(2)) {
            widen(own, to);
        }
        return all;
    }
    for (left, to) in (edge.x.wrapping_sub(far)..edge.x.wrapping_add(far))
        .step_by(LONG)
        .zip(to.as_chunks_mut::<LONG>().0)
    {
        let mut lines: Square<T> = [[T::default(); LONG]; LONG];
        let from = edge.y.wrapping_mul(plane.stride).wrapping_add(left);
        let own = plane.samples.get(from..).unwrap_or_default();
        for (own, to) in own.chunks(plane.stride.max(1)).zip(&mut lines) {
            if let Some(own) = own.first_chunk::<LONG>() {
                *to = *own;
            }
        }
        let mut cols: Square<T> = [[T::default(); LONG]; LONG];
        T::turned(&lines, &mut cols);
        for (own, to) in cols.iter().zip(to) {
            widen(own, to);
        }
    }
    all
}

/// Puts back so many on each side: 4, or 8; or 2 that are between rows.
fn store<T: Sample>(plane: &mut Plane<T>, edge: &Edge, all: &Around, far: usize) {
    let own = all.get(8usize.wrapping_sub(far)..).unwrap_or_default();
    let stride = plane.stride.max(1);
    if edge.is_down {
        let from = edge.y.wrapping_sub(far).wrapping_mul(stride).wrapping_add(edge.x);
        let to = plane.samples.get_mut(from..).unwrap_or_default();
        for (to, own) in to.chunks_mut(stride).zip(own).take(far.wrapping_mul(2)) {
            cut(own, to);
        }
        return;
    }
    for (left, own) in (edge.x.wrapping_sub(far)..edge.x.wrapping_add(far))
        .step_by(LONG)
        .zip(own.as_chunks::<LONG>().0)
    {
        let mut cols: Square<T> = [[T::default(); LONG]; LONG];
        for (own, to) in own.iter().zip(&mut cols) {
            cut(own, to);
        }
        let mut lines: Square<T> = [[T::default(); LONG]; LONG];
        T::turned(&cols, &mut lines);
        let from = edge.y.wrapping_mul(stride).wrapping_add(left);
        let to = plane.samples.get_mut(from..).unwrap_or_default();
        for (to, own) in to.chunks_mut(stride).zip(&lines).take(edge.count) {
            if let Some(to) = to.first_chunk_mut::<LONG>() {
                *to = *own;
            }
        }
    }
}

/// All bits set, or none.
#[inline]
fn mask(own: bool) -> i16 {
    i16::from(own).wrapping_neg()
}

/// How much two samples differ in a lane.
#[inline]
fn apart(a: &Lanes, b: &Lanes, lane: usize) -> i16 {
    at(a, lane).wrapping_sub(at(b, lane)).wrapping_abs()
}

fn is_any(own: &Lanes) -> bool {
    own.iter().fold(0, |all, own| all | own) != 0
}

/// (Never put in the place of its call: the search for edges needs the processor's registers for itself.)
#[inline(never)]
fn filter<T: Sample>(plane: &mut Plane<T>, edge: &Edge, strengths: &Strengths) {
    let far = if edge.reach == 2 { 8 } else { 4 };
    let mut all = load(plane, edge, far);
    let [.., p3, p2, p1, p0, q0, q1, q2, q3, _, _, _, _] = &all;
    let own = edge.strength;
    // (Lanes that are past the frame's end stay as they are. The largest difference is looked for, and compared once.)
    let mut on = [0; LONG];
    for (on, i) in on.iter_mut().zip(0..LONG) {
        let before = apart(p3, p2, i).max(apart(p2, p1, i)).max(apart(p1, p0, i));
        let after = apart(q1, q0, i).max(apart(q2, q1, i)).max(apart(q3, q2, i));
        let near = apart(p0, q0, i).wrapping_mul(2);
        let over = near.wrapping_add(apart(p1, q1, i).wrapping_shr(1));
        *on = mask(before.max(after) <= own.side) & mask(over <= own.over);
    }
    for on in on.iter_mut().skip(edge.count) {
        *on = 0;
    }
    if !is_any(&on) {
        return;
    }
    let most = strengths.flat;
    let mut flat = [0; LONG];
    if edge.reach > 0 {
        for ((flat, on), i) in flat.iter_mut().zip(&on).zip(0..LONG) {
            let before = apart(p1, p0, i).max(apart(p2, p0, i)).max(apart(p3, p0, i));
            let after = apart(q1, q0, i).max(apart(q2, q0, i)).max(apart(q3, q0, i));
            *flat = mask(before.max(after) <= most) & *on;
        }
    }
    let mut flatter = [0; LONG];
    if edge.reach > 1 && is_any(&flat) {
        let [p7, p6, p5, p4, .., q4, q5, q6, q7] = &all;
        for ((flatter, flat), i) in flatter.iter_mut().zip(&flat).zip(0..LONG) {
            let before = apart(p7, p0, i).max(apart(p6, p0, i));
            let before = before.max(apart(p5, p0, i)).max(apart(p4, p0, i));
            let after = apart(q4, q0, i).max(apart(q5, q0, i));
            let after = after.max(apart(q6, q0, i)).max(apart(q7, q0, i));
            *flatter = mask(before.max(after) <= most) & *flat;
        }
    }
    if !is_any(&flat) {
        narrow(&mut all, &on, own.sharp, strengths.most);
        store(plane, edge, &all, if edge.is_down { 2 } else { 4 });
        return;
    }
    let before = all;
    // (What a wider filter changes in all lanes a narrower one need not.)
    if flat != on {
        narrow(&mut all, &on, own.sharp, strengths.most);
    }
    if flatter != flat {
        wide::<3>(&before, &mut all, &flat);
    }
    if is_any(&flatter) {
        wide::<7>(&before, &mut all, &flatter);
        store(plane, edge, &all, 8);
    } else {
        store(plane, edge, &all, 4);
    }
}

/// §8.8.5.2.
fn narrow(all: &mut Around, on: &Lanes, sharp: i16, most: i16) {
    let half = most.wrapping_shr(1).wrapping_add(1);
    let clamp = |own: i16| own.max(half.wrapping_neg()).min(half.wrapping_sub(1));
    let [_, _, _, _, _, _, p1, p0, q0, q1, ..] = all;
    let lanes = p1.iter_mut().zip(p0).zip(q0.iter_mut().zip(q1)).zip(on);
    for (((p1, p0), (q0, q1)), on) in lanes {
        let (a, b) = (p1.wrapping_sub(half), p0.wrapping_sub(half));
        let (c, d) = (q0.wrapping_sub(half), q1.wrapping_sub(half));
        let is_sharp = mask(a.wrapping_sub(b).wrapping_abs() > sharp)
            | mask(d.wrapping_sub(c).wrapping_abs() > sharp);
        let own = clamp(a.wrapping_sub(d)) & is_sharp;
        let own = clamp(own.wrapping_add(c.wrapping_sub(b).wrapping_mul(3))) & *on;
        let after = clamp(own.wrapping_add(4)).wrapping_shr(3);
        let before = clamp(own.wrapping_add(3)).wrapping_shr(3);
        *q0 = clamp(c.wrapping_sub(after)).wrapping_add(half);
        *p0 = clamp(b.wrapping_add(before)).wrapping_add(half);
        let less = after.wrapping_add(1).wrapping_shr(1) & !is_sharp;
        *q1 = clamp(d.wrapping_sub(less)).wrapping_add(half);
        *p1 = clamp(a.wrapping_add(less)).wrapping_add(half);
    }
}

/// Lines with the outermost ones of the filter repeated: seven more on each side of the sixteen, and one so that both a sample's own and what comes after it are there.
const REPEATED: usize = 32;

/// §8.8.5.3: each of `N` samples on both sides is the mean of as many on both sides of it, itself counting twice.
fn wide<const N: usize>(from: &Around, all: &mut Around, on: &Lanes) {
    let first = 7usize.wrapping_sub(N);
    let shift = if N == 3 { 3u32 } else { 4 };
    // Beyond the outermost lines these count again, `N` times. (Written out first, so that nothing is chosen further down and the compiler unrolls it all.)
    let mut lines = [[0i16; LONG]; REPEATED];
    let inner = N.wrapping_mul(2).wrapping_add(2);
    let mut own = from.iter().skip(first).take(inner);
    for (to, own) in lines.iter_mut().skip(N).zip(own.clone()) {
        *to = *own;
    }
    if let (Some(first), Some(last)) = (own.next(), own.next_back()) {
        for to in lines.iter_mut().take(N) {
            *to = *first;
        }
        for to in lines.iter_mut().skip(N.wrapping_add(inner)).take(N) {
            *to = *last;
        }
    }
    // The sum of those round the first one that changes.
    let mut sum = [0i16; LONG];
    for own in lines.iter().skip(1).take(N.wrapping_mul(2).wrapping_add(1)) {
        for (sum, own) in sum.iter_mut().zip(own) {
            *sum = sum.wrapping_add(*own);
        }
    }
    let half = 1i16.wrapping_shl(shift).wrapping_shr(1);
    for (i, to) in (1..REPEATED).zip(all.iter_mut().skip(first).skip(1)).take(N.wrapping_mul(2)) {
        let own = lines.get(i.wrapping_add(N));
        let (gone, new) =
            (lines.get(i), lines.get(i.wrapping_add(N).wrapping_add(N).wrapping_add(1)));
        let (Some(own), Some(gone), Some(new)) = (own, gone, new) else { return };
        for (((to, own), sum), on) in to.iter_mut().zip(own).zip(&sum).zip(on) {
            // (Sixteen samples of 12 bits have room without a sign.)
            let mean = sum.wrapping_add(*own).wrapping_add(half).cast_unsigned();
            *to = (mean.wrapping_shr(shift).cast_signed() & *on) | (*to & !*on);
        }
        for (sum, (gone, new)) in sum.iter_mut().zip(gone.iter().zip(new)) {
            *sum = sum.wrapping_sub(*gone).wrapping_add(*new);
        }
    }
}

/// What is the same for all edges of a square in one plane, in one direction.
struct Way {
    is_down: bool,
    is_colour: bool,
    shifts: (u32, u32),
    /// How many eights of samples of light the frame has.
    eights: (u32, u32),
}

impl Way {
    /// How far the filter may reach at the two edges of a cell, that at its beginning and that in its middle, if they are filtered: `x` and `y` are where it is, in
    /// fours of samples of the plane.
    #[inline]
    fn reach(&self, cell: &Cell, x: u32, y: u32) -> [Option<u8>; 2] {
        let (across, halved, all) = if self.is_down {
            (y, self.shifts.1, self.eights.1)
        } else {
            (x, self.shifts.0, self.eights.0)
        };
        let square = if self.is_colour {
            colour_square(cell.size, cell.square, self.shifts).unwrap_or(0)
        } else {
            cell.square
        };
        let is_empty = cell.skip && cell.from[0] > 0;
        let is_last = |across: u32| halved > 0 && across == all.wrapping_sub(1);
        let within = across & 15;
        let mut first = within & 1u32.wrapping_shl(square.into()).wrapping_sub(1) == 0;
        if is_empty && first {
            // Only where a block ends.
            let size = if halved > 0 { cell.size.max(Size::SIXTEEN) } else { cell.size };
            let (wide, high) = size.eights();
            let long = if self.is_down { high } else { wide };
            first = across.wrapping_shr(1).wrapping_shl(halved) & long.wrapping_sub(1) == 0;
        }
        let far = if square == 0 && within.trailing_zeros() >= 3 { 1 } else { square.min(2) };
        let far = if is_last(across) { far.min(1) } else { far };
        // (Squares are never larger than their block: so where none ends no block does. Where the frame ends in the middle of eight samples of
        // colours, those edges are left out.)
        let is_cut = self.is_down
            && self.shifts.0 > 0
            && self.eights.0 & 1 == 1
            && x.wrapping_add(1) >= self.eights.0;
        let second = square == 0 && !is_empty && !is_cut;
        [first.then_some(far), second.then_some(0)]
    }
}

/// Filters all edges of a square of 64: those between columns first. The lines above it are to be there.
pub(crate) fn square<T: Sample>(
    whole: &Whole<'_>,
    strengths: &Strengths,
    planes: &mut [Plane<T>; 3],
    (col, row): (u32, u32),
) {
    let eights = whole.shape.eights();
    for (number, plane) in (0usize..).zip(planes) {
        let shifts = whole.shape.format.shifts(number);
        // In fours of samples: where the square is, how large it is, and how large the frame.
        let fours = |own: u32, by: u32| own.wrapping_shr(by);
        let left = fours(col.wrapping_mul(SQUARE / 4), shifts.0);
        let top = fours(row.wrapping_mul(SQUARE / 4), shifts.1);
        let all =
            (fours(eights.0.wrapping_mul(2), shifts.0), fours(eights.1.wrapping_mul(2), shifts.1));
        let right = left.wrapping_add(fours(SQUARE / 4, shifts.0)).min(all.0);
        let bottom = top.wrapping_add(fours(SQUARE / 4, shifts.1)).min(all.1);
        for is_down in [false, true] {
            let way = Way { is_down, is_colour: number > 0, shifts, eights };
            for y in (top..bottom).step_by(2) {
                // (A cell is of eight samples each way, in fours of samples of the plane two; of halved colours only each second is looked at.)
                let from = left.wrapping_shr(1).wrapping_shl(shifts.0);
                let line = y.wrapping_shr(1).wrapping_shl(shifts.1);
                let cells = whole.cells.row(from, line, SQUARE / 8);
                let cells = cells.iter().step_by(1usize.wrapping_shl(shifts.0));
                for (cell, x) in cells.zip((left..right).step_by(2)) {
                    if cell.level == 0 {
                        continue;
                    }
                    let strength = at(&strengths.all, cell.level.into());
                    for (reach, more) in way.reach(cell, x, y).into_iter().zip(0..2) {
                        let Some(reach) = reach else { continue };
                        let (x, y) = if is_down {
                            (x, y.wrapping_add(more))
                        } else {
                            (x.wrapping_add(more), y)
                        };
                        if (if is_down { y == 0 } else { x == 0 }) || x >= right || y >= bottom {
                            continue;
                        }
                        let rest =
                            if is_down { right.wrapping_sub(x) } else { bottom.wrapping_sub(y) };
                        let edge = Edge {
                            x: size(x.wrapping_mul(4)),
                            y: size(y.wrapping_sub(top).wrapping_mul(4)).wrapping_add(ABOVE),
                            is_down,
                            count: size(rest.wrapping_mul(4)).min(LONG),
                            reach,
                            strength,
                        };
                        filter(plane, &edge, strengths);
                    }
                }
            }
        }
    }
}
