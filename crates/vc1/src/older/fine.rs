//! Motions of WMV2 that go by quarters of a sample across.

use crate::motion::{View, within};

/// A block, and one sample before and two after in each direction.
const MOST: usize = 11;
type Square = [[u8; MOST]; MOST];

/// A sample between the middle two of four in a row.
#[inline]
fn half(a: u8, b: u8, c: u8, d: u8) -> u8 {
    let [a, b, c, d] = [a, b, c, d].map(i32::from);
    let sum = b.wrapping_add(c).wrapping_mul(9).wrapping_sub(a).wrapping_sub(d);
    within(sum.wrapping_add(8).wrapping_shr(4))
}

#[inline]
fn mean(a: u8, b: u8) -> u8 {
    let sum = u16::from(a).wrapping_add(b.into()).wrapping_add(1);
    u8::try_from(sum.wrapping_shr(1)).unwrap_or(0)
}

/// Each line between its samples.
fn across(from: &Square) -> [[u8; 8]; MOST] {
    let mut all = [[0; 8]; MOST];
    for (to, line) in all.iter_mut().zip(from) {
        for (to, own) in to.iter_mut().zip(line.array_windows::<4>()) {
            let [a, b, c, d] = *own;
            *to = half(a, b, c, d);
        }
    }
    all
}

/// Each column between its samples.
fn down(from: &[[u8; 8]; MOST]) -> [[u8; 8]; 8] {
    let mut all = [[0; 8]; 8];
    for (to, rows) in all.iter_mut().zip(from.array_windows::<4>()) {
        let [a, b, c, d] = rows;
        for ((((to, a), b), c), d) in to.iter_mut().zip(a).zip(b).zip(c).zip(d) {
            *to = half(*a, *b, *c, *d);
        }
    }
    all
}

/// The samples of a square from one place of a line on.
fn whole(from: &Square, first: usize) -> [[u8; 8]; MOST] {
    let mut all = [[0; 8]; MOST];
    for (to, line) in all.iter_mut().zip(from) {
        for (to, own) in to.iter_mut().zip(line.iter().skip(first)) {
            *to = *own;
        }
    }
    all
}

/// The lines of a block without those before and after it.
fn inner(from: &[[u8; 8]; MOST]) -> [[u8; 8]; 8] {
    let mut all = [[0; 8]; 8];
    for (to, own) in all.iter_mut().zip(from.iter().skip(1)) {
        *to = *own;
    }
    all
}

/// A block of 8 by 8 samples from a place in quarters of a sample across, and in halves down.
pub(super) fn block(from: View<'_>, (x, y): (i32, i32), to: &mut [u8], step: usize) {
    let mut own = [[0; MOST]; MOST];
    let (left, top) = (x.wrapping_shr(2).wrapping_sub(1), y.wrapping_shr(1).wrapping_sub(1));
    let inside = |at: i32, all: usize| usize::try_from(at).unwrap_or(0).min(all.saturating_sub(1));
    for (line, y) in own.iter_mut().zip(top..i32::MAX) {
        let at = inside(y, from.height).saturating_mul(from.step);
        let data = from.data.get(at..).unwrap_or_default();
        for (to, x) in line.iter_mut().zip(left..i32::MAX) {
            *to = data.get(inside(x, from.width)).copied().unwrap_or(0);
        }
    }
    let made = |all: &[[u8; 8]; MOST]| if y & 1 == 1 { down(all) } else { inner(all) };
    let mut all = match x & 3 {
        0 | 1 => made(&whole(&own, 1)),
        2 => made(&across(&own)),
        _ => made(&whole(&own, 2)),
    };
    if x & 1 == 1 {
        // (The mean of it and of what lies in the middle.)
        let other = made(&across(&own));
        for (to, own) in all.as_flattened_mut().iter_mut().zip(other.as_flattened()) {
            *to = mean(*to, *own);
        }
    }
    for (to, own) in to.chunks_mut(step.max(1)).zip(all) {
        if let Some(to) = to.first_chunk_mut::<8>() {
            *to = own;
        }
    }
}
