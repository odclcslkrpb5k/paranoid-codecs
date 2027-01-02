//! The slant transform: a value at each place is so much of a slanted line, or of one that goes up and down.

use std::num::Wrapping;

/// The samples of a block, 8 to a row; those of 4 by 4 are in the first rows and columns.
pub(crate) type Block = [[i32; 8]; 8];
/// A row or a column. (Values are kept so small that none goes over; if one did, it would only be wrong.)
pub(crate) type Line = [Wrapping<i32>; 8];

/// Two that are turned a little: so much of one goes to the other.
fn turned(own: Wrapping<i32>, other: Wrapping<i32>) -> [Wrapping<i32>; 2] {
    let two = Wrapping(2);
    [own + ((own + other * two + two) >> 2), ((own * two - other + two) >> 2) - other]
}

fn line([a0, a1, a2, a3, a4, a5, a6, a7]: Line) -> Line {
    let four = Wrapping(4);
    let first = a1 + ((four - a1 - a3 * four) >> 3);
    let second = a3 + ((a1 * four - a3 + four) >> 3);
    let half = |even: Wrapping<i32>, odd: Wrapping<i32>, [s, t]: [Wrapping<i32>; 2]| {
        [even + odd + s, even - odd + t, even - odd - t, even + odd - s]
    };
    let [b0, b1, b2, b3] = half(a0 + first, a4 + a5, turned(second + a2, a7 - a6));
    let [b4, b5, b6, b7] = half(a0 - first, a4 - a5, turned(second - a2, a7 + a6));
    [b0, b1, b2, b3, b4, b5, b6, b7]
}

fn short([a0, a1, a2, a3, ..]: Line) -> Line {
    let [s, t] = turned(a1, a3);
    let none = Wrapping(0);
    [a0 + a2 + s, a0 - a2 + t, a0 - a2 - t, a0 + a2 - s, none, none, none, none]
}

fn halved(own: Line) -> [i32; 8] {
    own.map(|own| ((own + Wrapping(1)) >> 1).0)
}

/// A block on its side.
pub(crate) fn turn(own: &Block) -> Block {
    let mut all = [[0; 8]; 8];
    for (to, at) in all.iter_mut().zip(0..own.len()) {
        for (to, from) in to.iter_mut().zip(own) {
            *to = from.get(at).copied().unwrap_or(0);
        }
    }
    all
}

/// Each row; the last of the two ways it is done also halves.
pub(crate) fn rows(own: &mut Block, is_small: bool) {
    let way = if is_small { short } else { line };
    for own in own {
        if *own != [0; 8] {
            *own = halved(way(own.map(Wrapping)));
        }
    }
}

/// Each column, if that is all there is.
pub(crate) fn columns(own: &mut Block, is_small: bool) {
    let mut turned = turn(own);
    rows(&mut turned, is_small);
    *own = turn(&turned);
}

/// Columns, and then rows.
pub(crate) fn both(own: &mut Block, is_small: bool) {
    let way = if is_small { short } else { line };
    let mut turned = turn(own);
    for own in &mut turned {
        if *own != [0; 8] {
            *own = way(own.map(Wrapping)).map(|own| own.0);
        }
    }
    *own = turn(&turned);
    rows(own, is_small);
}

/// The same where only the first place has a value.
pub(crate) fn flat(own: &mut Block) {
    let [[first, ..], ..] = *own;
    *own = [halved([Wrapping(first); 8]); 8];
}
