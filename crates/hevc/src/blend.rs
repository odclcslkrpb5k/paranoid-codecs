//! Samples of blocks that are made of other pictures (§8.5.3.3).

use crate::frame::{ACROSS, Bands, Sample, Taps, sum_long};
use crate::make::Plane;
use crate::vectors::Vector;
use crate::weights::Weight;
use crate::{Error, at, many, size};

/// The largest part there is.
const SIDE: usize = 64;
/// Samples that are needed besides: three before it and four after.
const MORE: usize = 7;
/// Lines of the largest part with these.
const LINES: usize = SIDE + MORE;

/// By what samples in a line are multiplied, to have what is so many quarters of a sample past the fourth (8-224 to 8-229), of 64ths.
static LIGHT: [Taps<8>; 4] = wide([
    [0, 0, 0, 64, 0, 0, 0, 0],
    [-1, 4, -10, 58, 17, -5, 1, 0],
    [-1, 4, -11, 40, 40, -11, 4, -1],
    [0, 1, -5, 17, 58, -10, 4, -1],
]);
/// The same for colours, so many eighths past the second (8-241 to 8-247).
static COLOUR: [Taps<4>; 8] = wide([
    [0, 64, 0, 0],
    [-2, 58, 10, -2],
    [-4, 54, 16, -2],
    [-6, 46, 28, -4],
    [-4, 36, 36, -4],
    [-4, 28, 46, -6],
    [-2, 16, 54, -4],
    [-2, 10, 58, -2],
]);

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn wide<const N: usize, const M: usize>(own: [[i16; N]; M]) -> [Taps<N>; M] {
    let mut out = [[[0; ACROSS]; N]; M];
    let mut i = 0;
    while i < M * N {
        out[i / N][i % N] = [own[i / N][i % N]; ACROSS];
        i += 1;
    }
    out
}

/// Samples have so many bits while they are put together.
const FINE: u32 = 14;

/// Room for the largest part from two pictures.
pub(crate) struct Room<T> {
    parts: [Vec<i16>; 2],
    /// Lines of a part that is filtered across, to be filtered down.
    lines: Vec<i16>,
    /// Samples round a part that is over an edge.
    window: Vec<T>,
}

/// Where a part is in a plane, and how large it is.
#[derive(Clone, Copy)]
pub(crate) struct Spot {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) wide: usize,
    pub(crate) high: usize,
}

/// A plane of another picture.
#[derive(Clone, Copy)]
pub(crate) struct View<'a, T> {
    pub(crate) bands: &'a Bands<T>,
    pub(crate) plane: usize,
    pub(crate) wide: usize,
    pub(crate) high: usize,
    /// How often its columns and rows are halved.
    pub(crate) shifts: (u32, u32),
}

/// Rows of samples, some in one place and the others in another, with how far it is from a row to the next.
#[derive(Clone, Copy)]
struct Rows<'a, T> {
    parts: [&'a [T]; 2],
    step: usize,
}

impl<'a, T> Rows<'a, T> {
    /// Each from a column on.
    #[inline]
    fn each(self, col: usize) -> impl Iterator<Item = &'a [T]> {
        let [first, second] =
            self.parts.map(|own| own.get(col..).unwrap_or_default().chunks(self.step.max(1)));
        first.chain(second)
    }
}

/// Where a vector leads: to which whole sample, and how far past it.
struct Way {
    from: (i32, i32),
    part: (usize, usize),
}

impl<T: Sample> View<'_, T> {
    fn is_light(&self) -> bool {
        self.plane == 0
    }

    fn way(&self, spot: Spot, by: Vector) -> Way {
        // (In eighths of a sample of colours, and quarters of light.)
        let split = |own: i16, halved: u32| {
            let bits = if self.is_light() { 2 } else { 2u32.wrapping_add(halved) };
            let own = i32::from(own);
            let rest = own & 1i32.wrapping_shl(bits).wrapping_sub(1);
            let rest = if self.is_light() || halved > 0 { rest } else { rest.wrapping_mul(2) };
            (own.wrapping_shr(bits), usize::try_from(rest).unwrap_or(0))
        };
        let ((x, part_x), (y, part_y)) = (split(by.x, self.shifts.0), split(by.y, self.shifts.1));
        let from = (x.wrapping_add_unsigned(spot.x), y.wrapping_add_unsigned(spot.y));
        Way { from, part: (part_x, part_y) }
    }

    /// So many samples across and down from a place on. What is past an edge is as the last before it (8-222, 8-239).
    fn window<'b>(
        &'b self,
        (x, y): (i32, i32),
        (wide, high): (usize, usize),
        window: &'b mut [T],
    ) -> Rows<'b, T> {
        let inside = |from: i32, count: usize, all: usize| {
            let from = usize::try_from(from).ok()?;
            (from.checked_add(count)? <= all).then_some(from)
        };
        let across = inside(x, wide, self.wide);
        if let (Some(x), Some(y)) = (across, inside(y, high, self.high)) {
            let step = self.wide;
            let first = self.bands.lines(self.plane, y);
            let first = Rows { parts: [first.get(x..).unwrap_or_default(), &[]], step };
            // (Most are in one band, and nearly all in two.)
            let count = self.bands.count(self.plane, y);
            if count >= high {
                return first;
            }
            let next = y.wrapping_add(count);
            if count.saturating_add(self.bands.count(self.plane, next)) >= high {
                let second = self.bands.lines(self.plane, next).get(x..).unwrap_or_default();
                return Rows { parts: [first.parts[0], second], ..first };
            }
        }
        let near = |from: i32, by: i32, all: usize| {
            let own = usize::try_from(from.wrapping_add(by)).unwrap_or(0);
            own.min(all.saturating_sub(1))
        };
        for (by, slots) in
            (0..i32::MAX).zip(window.as_chunks_mut::<LINES>().0.iter_mut().take(high))
        {
            let row = self.bands.line(self.plane, near(y, by, self.high));
            if let Some(x) = across {
                let own = row.get(x..x.wrapping_add(wide)).unwrap_or_default();
                slots.iter_mut().zip(own).for_each(|(slot, own)| *slot = *own);
                continue;
            }
            for (by, slot) in (0..i32::MAX).zip(slots.iter_mut().take(wide)) {
                *slot = at(row, near(x, by, self.wide));
            }
        }
        Rows { parts: [window, &[]], step: LINES }
    }
}

impl<T: Sample> Room<T> {
    pub(crate) fn new() -> Result<Self, Error> {
        let part = SIDE.saturating_mul(SIDE);
        Ok(Self {
            parts: [many(part, 0)?, many(part, 0)?],
            lines: many(LINES.saturating_mul(ACROSS), 0)?,
            window: many(LINES.saturating_mul(LINES), T::default())?,
        })
    }

    /// Copies a part that is made of whole samples of one picture to its place, and says whether it is so.
    pub(crate) fn copy(
        &mut self,
        view: &View<'_, T>,
        plane: &mut Plane<T>,
        (spot, to): (Spot, Spot),
        by: Vector,
    ) -> bool {
        let way = view.way(spot, by);
        if way.part != (0, 0) {
            return false;
        }
        let own = view.window(way.from, (spot.wide, spot.high), &mut self.window);
        for (row, from) in (0..spot.high).zip(own.each(0)) {
            let own = plane.row(size(to.x), size(to.y).wrapping_add(row), spot.wide);
            if let Some(from) = from.get(..own.len()) {
                own.copy_from_slice(from);
            }
        }
        true
    }

    /// Takes a part from another picture; or, where there is none, the middle of all levels.
    pub(crate) fn take(
        &mut self,
        number: usize,
        view: Option<&View<'_, T>>,
        spot: Spot,
        by: Vector,
        depth: u8,
    ) {
        let Self { parts, lines, window } = self;
        let Some(to) = parts.get_mut(number) else { return };
        let Some(view) = view else {
            to.fill(1i16.wrapping_shl(FINE.wrapping_sub(1)));
            return;
        };
        let way = view.way(spot, by);
        let (x, y) = way.part;
        if view.is_light() {
            let (Some(x), Some(y)) = (LIGHT.get(x), LIGHT.get(y)) else { return };
            part(view, &way, spot, (x, y), (window, lines), to, depth.into());
        } else {
            let (Some(x), Some(y)) = (COLOUR.get(x), COLOUR.get(y)) else { return };
            part(view, &way, spot, (x, y), (window, lines), to, depth.into());
        }
    }

    /// Puts what was taken from one picture into a plane, or the mean of two (§8.5.3.3.4.2).
    pub(crate) fn put(&self, plane: &mut Plane<T>, spot: Spot, lists: [bool; 2], depth: u8) {
        let depth = u32::from(depth);
        let most = i16::MAX.wrapping_shr(15u32.wrapping_sub(depth));
        let [first, second] = &self.parts;
        let shift = FINE.wrapping_sub(depth);
        if lists[0] && lists[1] {
            let half = 1i16.wrapping_shl(shift);
            let shift = shift.wrapping_add(1);
            in_pieces(plane, spot, (first, second), |a, b| {
                // (What does not fit in 16 bits is over the largest sample all the same, or under the least.)
                let sum = a.saturating_add(b).saturating_add(half);
                T::near_short(sum.wrapping_shr(shift), most)
            });
            return;
        }
        let from = if lists[0] { first } else { second };
        let half = 1i16.wrapping_shl(shift).wrapping_shr(1);
        in_pieces(plane, spot, (from, from), |own, _| {
            T::near_short(own.saturating_add(half).wrapping_shr(shift), most)
        });
    }

    /// The same, each picture counting as much as is said (§8.5.3.3.4.3): `bits` are those of the weights, and what is added is of a
    /// sample's own depth.
    pub(crate) fn put_weighted(
        &self,
        plane: &mut Plane<T>,
        spot: Spot,
        weights: [Option<Weight>; 2],
        (bits, depth): (u32, u8),
    ) {
        let depth = u32::from(depth);
        let most = 1i32.wrapping_shl(depth).wrapping_sub(1);
        let [first, second] = &self.parts;
        let shift = FINE.wrapping_sub(depth).wrapping_add(bits);
        let times = |own: i16, by: Weight| i32::from(own).wrapping_mul(by.by.into());
        let rows = first.as_chunks::<SIDE>().0.iter().zip(second.as_chunks::<SIDE>().0);
        for (row, (first, second)) in (0..spot.high).zip(rows) {
            let to = plane.row(size(spot.x), size(spot.y).wrapping_add(row), spot.wide);
            match weights {
                [Some(a), Some(b)] => {
                    let more = i32::from(a.more).wrapping_add(b.more.into()).wrapping_add(1);
                    let more = more.wrapping_shl(shift);
                    for (to, (&one, &two)) in to.iter_mut().zip(first.iter().zip(second)) {
                        let sum = times(one, a).wrapping_add(times(two, b)).wrapping_add(more);
                        *to = T::near(sum.wrapping_shr(shift.wrapping_add(1)), most);
                    }
                }
                [Some(by), None] | [None, Some(by)] => {
                    let from = if weights[0].is_some() { first } else { second };
                    let half = 1i32.wrapping_shl(shift).wrapping_shr(1);
                    for (to, &own) in to.iter_mut().zip(from) {
                        let sum = times(own, by).wrapping_add(half).wrapping_shr(shift);
                        *to = T::near(sum.wrapping_add(by.more.into()), most);
                    }
                }
                [None, None] => {}
            }
        }
    }
}

/// Makes each sample of a part from those of two others, in pieces as wide as is known when it is built.
#[inline]
fn in_pieces<T: Sample>(
    plane: &mut Plane<T>,
    spot: Spot,
    (first, second): (&[i16], &[i16]),
    one: impl Fn(i16, i16) -> T,
) {
    let from = size(spot.y).wrapping_mul(plane.stride).wrapping_add(size(spot.x));
    let to = plane.samples.get_mut(from..).unwrap_or_default();
    let step = plane.stride;
    let mut col = 0usize;
    while col < spot.wide {
        let own = (first.get(col..).unwrap_or_default(), second.get(col..).unwrap_or_default());
        let to = to.get_mut(col..).unwrap_or_default();
        let wide = match spot.wide.wrapping_sub(col) {
            16.. => columns::<T, 16>((to, step), spot.high, own, &one),
            8.. => columns::<T, 8>((to, step), spot.high, own, &one),
            4.. => columns::<T, 4>((to, step), spot.high, own, &one),
            _ => columns::<T, 2>((to, step), spot.high, own, &one),
        };
        col = col.wrapping_add(wide);
    }
}

/// So many columns of a part; how many these are.
#[inline]
fn columns<T: Sample, const W: usize>(
    (to, step): (&mut [T], usize),
    high: usize,
    (first, second): (&[i16], &[i16]),
    one: &impl Fn(i16, i16) -> T,
) -> usize {
    let rows = first.chunks(SIDE).zip(second.chunks(SIDE));
    for (to, (first, second)) in to.chunks_mut(step.max(1)).take(high).zip(rows) {
        let (Some(to), Some(first), Some(second)) =
            (to.first_chunk_mut::<W>(), first.first_chunk::<W>(), second.first_chunk::<W>())
        else {
            break;
        };
        let mut row = [T::default(); W];
        for (to, (first, second)) in row.iter_mut().zip(first.iter().zip(second)) {
            *to = one(*first, *second);
        }
        *to = row;
    }
    W
}

/// A part, filtered across and then down where it is between samples (§8.5.3.3.3.2, §8.5.3.3.3.3).
fn part<T: Sample, const N: usize>(
    view: &View<'_, T>,
    way: &Way,
    spot: Spot,
    by: (&Taps<N>, &Taps<N>),
    (window, lines): (&mut [T], &mut [i16]),
    to: &mut [i16],
    depth: u32,
) {
    let before = |part: usize| if part == 0 { 0 } else { (N / 2).wrapping_sub(1) };
    let after = |part: usize| if part == 0 { 0 } else { N.wrapping_sub(1) };
    let (part_x, part_y) = way.part;
    let back = |from: i32, part: usize| from.wrapping_sub(i32::try_from(before(part)).unwrap_or(0));
    let from = (back(way.from.0, part_x), back(way.from.1, part_y));
    let around = (spot.wide.wrapping_add(after(part_x)), spot.high.wrapping_add(after(part_y)));
    let own = view.window(from, around, window);
    // (In pieces as wide as is known when it is built, so that each is done some samples at a time.)
    let mut col = 0usize;
    while col < spot.wide {
        let rest = spot.wide.wrapping_sub(col);
        let own = own.each(col);
        let to = to.get_mut(col..).unwrap_or_default();
        let wide = match rest {
            16.. => piece::<T, 16, N>(own, spot.high, (way.part, depth), by, (to, lines)),
            8.. => piece::<T, 8, N>(own, spot.high, (way.part, depth), by, (to, lines)),
            4.. => piece::<T, 4, N>(own, spot.high, (way.part, depth), by, (to, lines)),
            _ => piece::<T, 2, N>(own, spot.high, (way.part, depth), by, (to, lines)),
        };
        col = col.wrapping_add(wide);
    }
}

/// So many columns of a part; how many these are.
fn piece<'a, T: Sample, const W: usize, const N: usize>(
    rows: impl Iterator<Item = &'a [T]>,
    high: usize,
    ((part_x, part_y), depth): ((usize, usize), u32),
    (across, down): (&Taps<N>, &Taps<N>),
    (to, lines): (&mut [i16], &mut [i16]),
) -> usize {
    let shift = depth.wrapping_sub(8);
    let plain = |row: &[T], up: u32, to: &mut [i16; W]| {
        let row = row.first_chunk::<W>();
        for (to, own) in to.iter_mut().zip(row.into_iter().flatten()) {
            *to = own.wide().wrapping_shl(up);
        }
    };
    let mut slots = to.chunks_mut(SIDE).filter_map(|own| own.first_chunk_mut::<W>()).take(high);
    if part_y == 0 {
        let up = FINE.wrapping_sub(depth);
        for (to, row) in slots.zip(rows) {
            if part_x == 0 {
                plain(row, up, to);
            } else {
                T::across(row, across, shift, to);
            }
        }
        return W;
    }
    let lines = lines.as_chunks_mut::<W>().0;
    for (line, row) in lines.iter_mut().zip(rows).take(high.wrapping_add(N).wrapping_sub(1)) {
        if part_x == 0 {
            plain(row, 0, line);
        } else {
            T::across(row, across, shift, line);
        }
    }
    let mut from = &*lines;
    while let (Some(own), Some(to)) = (from.first_chunk::<N>(), slots.next()) {
        if part_x == 0 {
            T::down(own, down, shift, to);
        } else {
            sum_long(own, down, 6, to);
        }
        from = from.get(1..).unwrap_or_default();
    }
    W
}
