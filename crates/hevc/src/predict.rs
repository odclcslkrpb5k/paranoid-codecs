//! What a square is likely to be, by the samples round it (§8.4.4.2).

use crate::{Plane, at};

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
pub(crate) fn predict(
    plane: &mut Plane,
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
        PLANAR => planar(plane, (x, y), side, (&left, &above)),
        EVEN => even(plane, (x, y), side, (&left, &above), way.edges),
        _ => direction(plane, (x, y), side, (&left, &above, corner), way),
    }
}

/// §8.4.4.2.4.
fn planar(
    plane: &mut Plane,
    (x, y): (usize, usize),
    side: usize,
    (left, above): (&[u16; 64], &[u16; 64]),
) {
    let shift = side.trailing_zeros().wrapping_add(1);
    let count = u32::try_from(side).unwrap_or(0);
    let (right, below) = (u32::from(at(above, side)), u32::from(at(left, side)));
    for (row, i) in (0..side).zip(1..count.wrapping_add(1)) {
        let own = u32::from(at(left, row));
        let up = count.wrapping_sub(i);
        let base = below.wrapping_mul(i).wrapping_add(count);
        let slots = plane.row(x, y.wrapping_add(row), side).iter_mut();
        for ((slot, &above), j) in slots.zip(above).zip(1..count.wrapping_add(1)) {
            let sum = own
                .wrapping_mul(count.wrapping_sub(j))
                .wrapping_add(right.wrapping_mul(j))
                .wrapping_add(up.wrapping_mul(above.into()))
                .wrapping_add(base);
            *slot = u16::try_from(sum.wrapping_shr(shift)).unwrap_or(0);
        }
    }
}

/// §8.4.4.2.5.
fn even(
    plane: &mut Plane,
    (x, y): (usize, usize),
    side: usize,
    (left, above): (&[u16; 64], &[u16; 64]),
    edges: bool,
) {
    let count = u32::try_from(side).unwrap_or(0);
    let both = left.iter().take(side).chain(above.iter().take(side));
    let sum = both.fold(count, |sum, &v| sum.wrapping_add(v.into()));
    let mean = sum.wrapping_shr(side.trailing_zeros().wrapping_add(1));
    let level = u16::try_from(mean).unwrap_or(0);
    for row in 0..side {
        plane.row(x, y.wrapping_add(row), side).fill(level);
    }
    if !edges || side >= 32 {
        return;
    }
    let near = |v: u16| {
        let sum = u32::from(v).wrapping_add(mean.wrapping_mul(3)).wrapping_add(2);
        u16::try_from(sum.wrapping_shr(2)).unwrap_or(0)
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
        *slot = mean3(left[0], level, above[0]);
    }
}

/// §8.4.4.2.6.
fn direction(
    plane: &mut Plane,
    (x, y): (usize, usize),
    side: usize,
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
        for slot in line.iter_mut().take(32).rev().take(side) {
            far = far.wrapping_sub(back);
            let i = usize::try_from(far.wrapping_shr(8).wrapping_sub(1)).unwrap_or(0);
            *slot = at(other, i.min(63));
        }
    }
    let mut out = [0u16; 32];
    let mut far = 0i32;
    for i in 0..side {
        far = far.wrapping_add(aside);
        let part = u32::try_from(far & 31).unwrap_or(0);
        let from = usize::try_from(far.wrapping_shr(5).wrapping_add(33)).unwrap_or(0);
        let one = line.get(from..).unwrap_or_default();
        let two = line.get(from.wrapping_add(1)..).unwrap_or_default();
        let slots = if down { plane.row(x, y.wrapping_add(i), side) } else { &mut out[..] };
        if part == 0 {
            for (slot, &own) in slots.iter_mut().zip(one).take(side) {
                *slot = own;
            }
        } else {
            for ((slot, &one), &two) in slots.iter_mut().zip(one).zip(two).take(side) {
                let sum = u32::from(one)
                    .wrapping_mul(32u32.wrapping_sub(part))
                    .wrapping_add(u32::from(two).wrapping_mul(part));
                *slot = u16::try_from(sum.wrapping_add(16).wrapping_shr(5)).unwrap_or(0);
            }
        }
        if !down {
            for (row, &own) in (0..side).zip(&out) {
                plane.put(x.wrapping_add(i), y.wrapping_add(row), own);
            }
        }
    }
    if aside != 0 || !way.edges || side >= 32 {
        return;
    }
    let most = 1i32.wrapping_shl(way.depth.into()).wrapping_sub(1);
    let base = i32::from(main[0]);
    for (i, &own) in (0..side).zip(other) {
        let change = i32::from(own).wrapping_sub(corner.into()).wrapping_shr(1);
        let v = u16::try_from(base.wrapping_add(change).clamp(0, most)).unwrap_or(0);
        if down {
            plane.put(x, y.wrapping_add(i), v);
        } else {
            plane.put(x.wrapping_add(i), y, v);
        }
    }
}
