//! What a square is likely to be, by the samples round it (§8.4.4.2).

use crate::at;
use crate::frame::{Sample, short};
use crate::make::Plane;

/// The most samples round a square: twice its side at its left and above it, and the corner.
pub(crate) const MOST_ROUND: usize = 129;
/// The samples round a square, from the lowest at the left, by the corner, to the last above.
pub(crate) type Round = [u16; MOST_ROUND];

/// The kinds that are no direction, and the two that are straight: from the left, and from above.
pub(crate) const PLANAR: u8 = 0;
/// All the same.
pub(crate) const EVEN: u8 = 1;
/// From the left.
pub(crate) const ACROSS: u8 = 10;
/// From above.
pub(crate) const DOWN: u8 = 26;

/// How far each direction goes aside in 32 samples, from 2 on (`intraPredAngle`, Table 8-5).
const ASIDE: [i8; 33] = [
    32, 26, 21, 17, 13, 9, 5, 2, 0, -2, -5, -9, -13, -17, -21, -26, -32, -26, -21, -17, -13, -9,
    -5, -2, 0, 2, 5, 9, 13, 17, 21, 26, 32,
];

/// For directions from 11 on that go back: 256 times 32, by how far they go aside (`invAngle`, Table 8-6).
const BACK: [i16; 15] =
    [-4096, -1638, -910, -630, -482, -390, -315, -256, -315, -390, -482, -630, -910, -1638, -4096];

/// What of a prediction depends on more than its kind.
#[derive(Clone, Copy)]
pub(crate) struct Way {
    pub(crate) mode: u8,
    /// Samples round it are smoothed first; and over 32 samples, where they are nearly on a line, made one.
    pub(crate) smooth: bool,
    pub(crate) line: bool,
    /// Its edges are made to go over into those next to it.
    pub(crate) edges: bool,
    pub(crate) depth: u8,
}

/// The lowest 16 bits: all there are of what is made of samples.
#[inline]
fn low(own: u32) -> u16 {
    let [a, b, ..] = own.to_le_bytes();
    u16::from_le_bytes([a, b])
}

fn mean3(a: u16, b: u16, c: u16) -> u16 {
    let sum = u32::from(a).wrapping_add(u32::from(b).wrapping_mul(2)).wrapping_add(c.into());
    u16::try_from(sum.wrapping_add(2).wrapping_shr(2)).unwrap_or(0)
}

/// §8.4.4.2.3.
fn smoothed(round: &mut Round, side: usize, way: Way) {
    let last = side.wrapping_mul(4);
    let get = |i: usize| i32::from(at(round, i));
    let bent = |from: usize, middle: usize, to: usize| {
        get(from).wrapping_add(get(to)).wrapping_sub(get(middle).wrapping_mul(2)).abs()
    };
    let half = side.wrapping_mul(2);
    let little = 1i32.wrapping_shl(u32::from(way.depth).wrapping_sub(5));
    if way.line
        && side == 32
        && bent(half, half.wrapping_add(side), last) < little
        && bent(half, side, 0) < little
    {
        let [low, corner, high] = [get(0), get(half), get(last)];
        for (slot, i) in round.iter_mut().zip(0i32..129) {
            let (from, to, part) =
                if i <= 64 { (low, corner, i) } else { (corner, high, i.wrapping_sub(64)) };
            let sum =
                from.wrapping_mul(64i32.wrapping_sub(part)).wrapping_add(to.wrapping_mul(part));
            *slot = u16::try_from(sum.wrapping_add(32).wrapping_shr(6)).unwrap_or(0);
        }
        return;
    }
    let mut before = round[0];
    let mut own = round[1];
    for i in 1..last {
        let after = at(round, i.wrapping_add(1));
        if let Some(slot) = round.get_mut(i) {
            *slot = mean3(before, own, after);
        }
        (before, own) = (own, after);
    }
}

/// Puts what is predicted where it belongs.
pub(crate) fn predict<T: Sample>(
    plane: &mut Plane<T>,
    (x, y): (usize, usize),
    side: usize,
    mut round: Round,
    way: Way,
) {
    let off = way.mode.abs_diff(DOWN).min(way.mode.abs_diff(ACROSS));
    let most = match side {
        8 => 7,
        16 => 1,
        32 => 0,
        _ => u8::MAX,
    };
    if way.smooth && way.mode != EVEN && off > most {
        smoothed(&mut round, side, way);
    }
    let half = side.wrapping_mul(2);
    let corner = round.get(half).copied().unwrap_or(0);
    // At the left from above to below, and above from the left.
    let mut left = [0u16; 64];
    let below = round.get(..half).unwrap_or_default();
    for (slot, &own) in left.iter_mut().zip(below.iter().rev()) {
        *slot = own;
    }
    let mut above = [0u16; 64];
    let after = round.get(half.wrapping_add(1)..).unwrap_or_default();
    for (slot, &own) in above.iter_mut().zip(after).take(half) {
        *slot = own;
    }
    match way.mode {
        PLANAR => {
            let round = (&left, &above);
            match side {
                4 => planar::<T, 4>(plane, (x, y), round),
                8 => planar::<T, 8>(plane, (x, y), round),
                16 => planar::<T, 16>(plane, (x, y), round),
                _ => planar::<T, 32>(plane, (x, y), round),
            }
        }
        EVEN => even(plane, (x, y), side, (&left, &above), way.edges),
        _ => {
            let round = (&left, &above, corner);
            match side {
                4 => direction::<T, 4>(plane, (x, y), round, way),
                8 => direction::<T, 8>(plane, (x, y), round, way),
                16 => direction::<T, 16>(plane, (x, y), round, way),
                _ => direction::<T, 32>(plane, (x, y), round, way),
            }
        }
    }
}

/// The first `N` of a list.
#[inline]
fn some<const N: usize>(own: &[u16]) -> [i16; N] {
    own.first_chunk::<N>().map_or([0; N], |own| own.map(u16::cast_signed))
}

/// §8.4.4.2.4, for a side of `N`.
fn planar<T: Sample, const N: usize>(
    plane: &mut Plane<T>,
    (x, y): (usize, usize),
    (left, above): (&[u16; 64], &[u16; 64]),
) {
    let shift = N.trailing_zeros().wrapping_add(1);
    let half = N.trailing_zeros();
    let right = at(above, N).cast_signed();
    let below = i32::from(at(left, N));
    // What is from above, times how near it is, and what is from below: each row has so much more of the one than of the other.
    let mut down = [0i32; N];
    let mut more = [0i32; N];
    for ((down, more), above) in down.iter_mut().zip(&mut more).zip(some::<N>(above)) {
        let above = i32::from(above);
        *more = below.wrapping_sub(above);
        *down = above.wrapping_shl(half).wrapping_add(1i32.wrapping_shl(half));
    }
    let mut steps = [0i16; N];
    steps.iter_mut().zip(1..=i16::MAX).for_each(|(slot, step)| *slot = step);
    for (row, own) in (0..N).zip(left) {
        let own = own.cast_signed();
        let far = i32::from(own).wrapping_shl(half);
        let by = right.wrapping_sub(own);
        let slots = plane.row(x, y.wrapping_add(row), N);
        let Some(slots) = slots.first_chunk_mut::<N>() else { return };
        for ((slot, step), (down, more)) in
            slots.iter_mut().zip(&steps).zip(down.iter_mut().zip(&more))
        {
            *down = down.wrapping_add(*more);
            let across = far.wrapping_add(i32::from(*step).wrapping_mul(by.into()));
            // (Between the least and the most of what is round it.)
            *slot = T::cut(across.wrapping_add(*down).wrapping_shr(shift));
        }
    }
}

/// §8.4.4.2.5.
fn even<T: Sample>(
    plane: &mut Plane<T>,
    (x, y): (usize, usize),
    side: usize,
    (left, above): (&[u16; 64], &[u16; 64]),
    edges: bool,
) {
    let count = u32::try_from(side).unwrap_or(0);
    let both = left.iter().take(side).chain(above.iter().take(side));
    let sum = both.fold(count, |sum, &v| sum.wrapping_add(v.into()));
    let mean = sum.wrapping_shr(side.trailing_zeros().wrapping_add(1));
    let level = low(mean);
    for row in 0..side {
        plane.row(x, y.wrapping_add(row), side).fill(T::narrow(level));
    }
    if !edges || side >= 32 {
        return;
    }
    let near = |v: u16| {
        let sum = u32::from(v).wrapping_add(mean.wrapping_mul(3)).wrapping_add(2);
        T::narrow(low(sum.wrapping_shr(2)))
    };
    for (slot, &own) in plane.row(x, y, side).iter_mut().zip(above) {
        *slot = near(own);
    }
    for (row, &own) in (0..side).zip(left) {
        if let Some(slot) = plane.row(x, y.wrapping_add(row), 1).first_mut() {
            *slot = near(own);
        }
    }
    if let Some(slot) = plane.row(x, y, 1).first_mut() {
        *slot = T::narrow(mean3(left[0], level, above[0]));
    }
}

/// `N` samples so many 32nds of a sample along a line, in which the corner is at 32.
#[inline]
fn slant<T: Sample, const N: usize>(line: &[u16; 97], far: i32) -> [T; N] {
    let part = far & 31;
    let from = usize::try_from(far.wrapping_shr(5).wrapping_add(33)).unwrap_or(0);
    let mut to = [T::default(); N];
    let one = some::<N>(line.get(from..).unwrap_or_default());
    if part == 0 {
        to.iter_mut().zip(one).for_each(|(to, own)| *to = T::cut(own.into()));
        return to;
    }
    let two = some::<N>(line.get(from.wrapping_add(1)..).unwrap_or_default());
    let part = short(part);
    let rest = 32i16.wrapping_sub(part);
    for (to, (one, two)) in to.iter_mut().zip(one.iter().zip(two)) {
        let sum = i32::from(*one).wrapping_mul(rest.into());
        let sum = sum.wrapping_add(i32::from(two).wrapping_mul(part.into()));
        *to = T::cut(sum.wrapping_add(16).wrapping_shr(5));
    }
    to
}

/// §8.4.4.2.6, for a side of `N`.
fn direction<T: Sample, const N: usize>(
    plane: &mut Plane<T>,
    (x, y): (usize, usize),
    (left, above, corner): (&[u16; 64], &[u16; 64], u16),
    way: Way,
) {
    let down = way.mode >= 18;
    let (main, other) = if down { (above, left) } else { (left, above) };
    let which = usize::from(way.mode);
    let aside = i32::from(at(&ASIDE, which.wrapping_sub(2)));
    // The corner is at 32; before it is what is seen of the other side.
    let mut line = [0u16; 97];
    line[32] = corner;
    for (slot, &own) in line.iter_mut().skip(33).zip(main) {
        *slot = own;
    }
    if aside < 0 {
        let back = i32::from(at(&BACK, which.wrapping_sub(11)));
        let mut far = 128i32;
        // (As far as the last row or column goes back.)
        for slot in line.iter_mut().take(32).rev().take(N) {
            far = far.wrapping_sub(back);
            let i = usize::try_from(far.wrapping_shr(8).wrapping_sub(1)).unwrap_or(0);
            *slot = at(other, i.min(63));
        }
    }
    let mut far = 0i32;
    if down {
        for i in 0..N {
            far = far.wrapping_add(aside);
            let row = plane.row(x, y.wrapping_add(i), N);
            if let Some(row) = row.first_chunk_mut::<N>() {
                *row = slant(&line, far);
            }
        }
    } else {
        let mut cols = [[T::default(); N]; N];
        for col in &mut cols {
            far = far.wrapping_add(aside);
            *col = slant(&line, far);
        }
        for i in 0..N {
            for (slot, col) in plane.row(x, y.wrapping_add(i), N).iter_mut().zip(&cols) {
                *slot = at(col, i);
            }
        }
    }
    if aside != 0 || !way.edges || N >= 32 {
        return;
    }
    let most = 1i32.wrapping_shl(way.depth.into()).wrapping_sub(1);
    let base = i32::from(main[0]);
    for (i, &own) in (0..N).zip(other) {
        let change = i32::from(own).wrapping_sub(corner.into()).wrapping_shr(1);
        let v = T::near(base.wrapping_add(change), most);
        if down {
            plane.put(x, y.wrapping_add(i), v);
        } else {
            plane.put(x.wrapping_add(i), y, v);
        }
    }
}
