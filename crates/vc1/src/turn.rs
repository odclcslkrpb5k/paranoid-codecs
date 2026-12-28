//! From the numbers of a block to its samples (annex A), and what makes its edges smooth (§8.5, §8.6).

#![expect(
    clippy::many_single_char_names,
    reason = "eight samples in a row, as the standard's figures have them"
)]

use crate::motion::{low, within};

/// The numbers of a block, a column after the other; and then what they are worth, a row after the other.
pub(crate) type Block = [[i16; 8]; 8];

type Lanes<const N: usize> = [i32; N];

#[inline]
fn sum<const N: usize, const M: usize>(of: [(&[i16; N], i32); M], first: i32) -> Lanes<N> {
    let mut own = [first; N];
    for (row, by) in of {
        for (to, v) in own.iter_mut().zip(row) {
            *to = to.wrapping_add(i32::from(*v).wrapping_mul(by));
        }
    }
    own
}

/// The sum of both and what one is more than the other, each made less by a power of 2; and to the second one is added first in the last pass.
#[inline]
fn both<const N: usize>(a: &Lanes<N>, b: &Lanes<N>, more: i32, by: u32) -> [[i16; N]; 2] {
    let mut own = [[0; N]; 2];
    let [first, second] = &mut own;
    for (((x, y), a), b) in first.iter_mut().zip(second).zip(a).zip(b) {
        *x = low(a.wrapping_add(*b).wrapping_shr(by));
        *y = low(a.wrapping_sub(*b).wrapping_add(more).wrapping_shr(by));
    }
    own
}

/// How each pass rounds: what is added, to the last four of eight as well, and by which power of 2 it is made less.
#[derive(Clone, Copy)]
struct Pass {
    half: i32,
    more: i32,
    by: u32,
}

/// Along the lines: by 8 less (annex A).
const FIRST: Pass = Pass { half: 4, more: 0, by: 3 };
/// Down the columns: by 128, and 1 more in the last four, as the standard rounds them.
const LAST: Pass = Pass { half: 64, more: 1, by: 7 };

/// Eight numbers of each of `N` lines (figure 157).
#[inline]
fn eight<const N: usize>(of: &[[i16; N]; 8], pass: Pass) -> [[i16; N]; 8] {
    let [a, b, c, d, e, f, g, h] = of;
    let half = pass.half;
    let even = [
        sum([(a, 12), (e, 12), (c, 16), (g, 6)], half),
        sum([(a, 12), (e, -12), (c, 6), (g, -16)], half),
        sum([(a, 12), (e, -12), (c, -6), (g, 16)], half),
        sum([(a, 12), (e, 12), (c, -16), (g, -6)], half),
    ];
    let odd = [
        sum([(b, 16), (d, 15), (f, 9), (h, 4)], 0),
        sum([(b, 15), (d, -4), (f, -16), (h, -9)], 0),
        sum([(b, 9), (d, -16), (f, 4), (h, 15)], 0),
        sum([(b, 4), (d, -9), (f, 15), (h, -16)], 0),
    ];
    let [e0, e1, e2, e3] = &even;
    let [o0, o1, o2, o3] = &odd;
    let [s0, s7] = both(e0, o0, pass.more, pass.by);
    let [s1, s6] = both(e1, o1, pass.more, pass.by);
    let [s2, s5] = both(e2, o2, pass.more, pass.by);
    let [s3, s4] = both(e3, o3, pass.more, pass.by);
    [s0, s1, s2, s3, s4, s5, s6, s7]
}

/// Four numbers of each (figure 158).
#[inline]
fn four<const N: usize>(of: &[[i16; N]; 4], pass: Pass) -> [[i16; N]; 4] {
    let [a, b, c, d] = of;
    let even = [sum([(a, 17), (c, 17)], pass.half), sum([(a, 17), (c, -17)], pass.half)];
    let odd = [sum([(b, 22), (d, 10)], 0), sum([(b, 10), (d, -22)], 0)];
    let ([e0, e1], [o0, o1]) = (&even, &odd);
    let [s0, s3] = both(e0, o0, 0, pass.by);
    let [s1, s2] = both(e1, o1, 0, pass.by);
    [s0, s1, s2, s3]
}

/// Rows for columns.
#[inline]
fn turned<const N: usize, const M: usize>(of: &[[i16; N]; M]) -> [[i16; M]; N] {
    let mut own = [[0; M]; N];
    for (from, column) in of.iter().zip(0..usize::MAX) {
        for (to, v) in own.iter_mut().zip(from) {
            if let Some(to) = to.get_mut(column) {
                *to = *v;
            }
        }
    }
    own
}

/// How a block is cut into parts that have numbers of their own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Cut {
    #[default]
    Whole,
    /// Two, the second below.
    Halves,
    /// Two, beside each other.
    Columns,
    Quarters,
}

impl Cut {
    pub(crate) fn of(own: u8) -> Self {
        match own & 3 {
            0 => Self::Whole,
            1 => Self::Halves,
            2 => Self::Columns,
            _ => Self::Quarters,
        }
    }

    /// How wide and high its parts are.
    pub(crate) fn size(self) -> (usize, usize) {
        match self {
            Self::Whole => (8, 8),
            Self::Halves => (8, 4),
            Self::Columns => (4, 8),
            Self::Quarters => (4, 4),
        }
    }
}

/// What the numbers of a block are worth, which are where their place in it and in the part they are of says: in columns.
pub(crate) fn worth(of: &Block, cut: Cut) -> Block {
    let first = |of: &[[i16; 8]; 8]| {
        if matches!(cut, Cut::Whole | Cut::Halves) {
            return eight(of, FIRST);
        }
        let [a, b, c, d, e, f, g, h] = *of;
        let ([a, b, c, d], [e, f, g, h]) = (four(&[a, b, c, d], FIRST), four(&[e, f, g, h], FIRST));
        [a, b, c, d, e, f, g, h]
    };
    let rows = turned(&first(of));
    if matches!(cut, Cut::Whole | Cut::Columns) {
        return eight(&rows, LAST);
    }
    let [a, b, c, d, e, f, g, h] = rows;
    let ([a, b, c, d], [e, f, g, h]) = (four(&[a, b, c, d], LAST), four(&[e, f, g, h], LAST));
    [a, b, c, d, e, f, g, h]
}

/// The same where a block that is not cut has only its first number.
pub(crate) fn flat(first: i16) -> Block {
    let own = i32::from(first).wrapping_mul(12).wrapping_add(FIRST.half).wrapping_shr(FIRST.by);
    [[low(own.wrapping_mul(12).wrapping_add(LAST.half).wrapping_shr(LAST.by)); 8]; 8]
}

/// Makes four samples smooth that lie across an edge, two on each side (§8.5): the first lines of an edge round one way, and the next the
/// other.
#[inline]
pub(crate) fn smooth([a, b, c, d]: [i16; 4], is_odd: bool) -> [i16; 4] {
    let (r, s) = if is_odd { (3, 4) } else { (4, 3) };
    let [a, b, c, d] = [a, b, c, d].map(i32::from);
    let far = a.wrapping_sub(d);
    let near = far.wrapping_add(b).wrapping_sub(c);
    let own = |v: i32, less: i32| low(v.wrapping_mul(8).wrapping_sub(less).wrapping_shr(3));
    [
        own(a, far.wrapping_sub(r)),
        own(b, near.wrapping_sub(s)),
        own(c, near.wrapping_neg().wrapping_sub(r)),
        own(d, far.wrapping_neg().wrapping_sub(s)),
    ]
}

/// What a pair of samples at an edge is changed by, of the eight across it (§8.6.4): nothing if the edge is one of the picture itself. And
/// whether the pairs beside it are to be looked at as well.
#[inline]
fn change(of: [i32; 8], scale: i32) -> (i32, bool) {
    let [a, b, c, d, e, f, g, h] = of;
    let bend = |a: i32, b: i32, c: i32, d: i32| {
        let far = a.wrapping_sub(d).wrapping_mul(2);
        far.wrapping_sub(b.wrapping_sub(c).wrapping_mul(5)).wrapping_add(4).wrapping_shr(3)
    };
    let own = bend(c, d, e, f);
    let size = own.wrapping_abs();
    if size >= scale {
        return (0, false);
    }
    let least = bend(a, b, c, d).wrapping_abs().min(bend(e, f, g, h).wrapping_abs());
    let half = d.wrapping_sub(e).checked_div(2).unwrap_or(0);
    if least >= size || half == 0 {
        return (0, false);
    }
    // (Of the other sign than the bend: so it is nothing, if the step is not of that sign too.)
    let by = size.wrapping_sub(least).wrapping_mul(5).wrapping_shr(3);
    let by = if own < 0 { by } else { by.wrapping_neg() };
    let by = if half > 0 { by.max(0).min(half) } else { by.min(0).max(half) };
    (by, true)
}

/// Makes the step smaller between a line and the one before, or a column and the one before: for four samples each, from a first on.
#[inline]
pub(crate) fn filter(data: &mut [u8], first: usize, (along, across): (usize, usize), scale: i32) {
    let Some(start) = first.checked_sub(across.wrapping_mul(4)) else { return };
    let end = across.wrapping_mul(7).wrapping_add(along.wrapping_mul(3));
    let Some(data) = data.get_mut(start..=start.wrapping_add(end)) else { return };
    let mut pair = |at: usize| {
        let at = at.wrapping_mul(along);
        let mut all = [0; 8];
        for (to, i) in all.iter_mut().zip(0..usize::MAX) {
            let own = data.get(at.wrapping_add(i.wrapping_mul(across)));
            *to = own.copied().unwrap_or(0).into();
        }
        let (by, goes_on) = change(all, scale);
        if by != 0 {
            let [_, _, _, d, e, ..] = all;
            for (i, own) in [(3usize, d.wrapping_sub(by)), (4, e.wrapping_add(by))] {
                if let Some(to) = data.get_mut(at.wrapping_add(i.wrapping_mul(across))) {
                    *to = within(own);
                }
            }
        }
        goes_on
    };
    if pair(2) {
        pair(0);
        pair(1);
        pair(3);
    }
}
