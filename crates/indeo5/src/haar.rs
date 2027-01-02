//! The Haar transform of Indeo 4: a value at each place is so much of what is as high up to its middle as it is low from there on.

use crate::slant::{Block, Line, turn};
use std::num::Wrapping;

/// Half the sum, and half the difference.
fn two(own: Wrapping<i32>, other: Wrapping<i32>) -> [Wrapping<i32>; 2] {
    [(own + other) >> 1, (own - other) >> 1]
}

fn four([a0, a1, a2, a3]: [Wrapping<i32>; 4]) -> [Wrapping<i32>; 4] {
    let [s, t] = two(a0, a1);
    let [b0, b1] = two(s, a2);
    let [b2, b3] = two(t, a3);
    [b0, b1, b2, b3]
}

/// Of 8, the first two count twice.
fn line([a0, a1, a2, a3, a4, a5, a6, a7]: Line) -> Line {
    let double = Wrapping(2);
    let [s, t, u, v] = four([a0 * double, a1 * double, a2, a3]);
    let ([b0, b1], [b2, b3]) = (two(s, a4), two(t, a5));
    let ([b4, b5], [b6, b7]) = (two(u, a6), two(v, a7));
    [b0, b1, b2, b3, b4, b5, b6, b7]
}

fn short([a0, a1, a2, a3, a4, a5, a6, a7]: Line) -> Line {
    let [b0, b1, b2, b3] = four([a0, a1, a2, a3]);
    [b0, b1, b2, b3, a4, a5, a6, a7]
}

/// Each row.
pub(crate) fn rows(own: &mut Block, is_small: bool) {
    let way = if is_small { short } else { line };
    for own in own {
        if *own != [0; 8] {
            *own = way(own.map(Wrapping)).map(|own| own.0);
        }
    }
}

/// Each column.
pub(crate) fn columns(own: &mut Block, is_small: bool) {
    let mut turned = turn(own);
    rows(&mut turned, is_small);
    *own = turn(&turned);
}

/// Columns, and then rows, where the values of the upper left quarter count twice.
pub(crate) fn both(own: &mut Block, is_small: bool) {
    let half = if is_small { 2 } else { 4 };
    for own in own.iter_mut().take(half) {
        for own in own.iter_mut().take(half) {
            *own = own.wrapping_mul(2);
        }
    }
    columns(own, is_small);
    rows(own, is_small);
}
