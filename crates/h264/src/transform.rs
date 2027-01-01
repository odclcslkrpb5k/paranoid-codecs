//! From coefficients to what is added to samples (§8.5).

use crate::Error;
use crate::frame::each;
use crate::sets::Parameters;
use crate::tables::{LARGE, SMALL};

/// What a weight is multiplied by, by the remainder of the quantizer by 6, for the three kinds of places in a square of 4 by 4: where
/// both waves are even, both odd, or neither (8-315).
const BY_SMALL: [[i32; 3]; 6] =
    [[10, 16, 13], [11, 18, 14], [13, 20, 16], [14, 23, 18], [16, 25, 20], [18, 29, 23]];
/// The same for the six kinds of places in one of 8 by 8 (8-318).
const BY_LARGE: [[i32; 6]; 6] = [
    [20, 18, 32, 19, 25, 24],
    [22, 19, 35, 21, 28, 26],
    [26, 23, 42, 24, 33, 31],
    [28, 25, 45, 26, 35, 33],
    [32, 28, 51, 30, 40, 38],
    [36, 32, 58, 34, 46, 43],
];

/// What coefficients are multiplied by: for each list of weights and remainder of the quantizer by 6, a row after the other.
#[derive(Debug)]
pub(crate) struct Scales {
    small: [[[i32; 16]; 6]; 6],
    /// None if there are no transforms of 8 by 8: these are most of it, and would be made for each picture.
    large: Vec<[[i32; 64]; 6]>,
}

impl Scales {
    pub(crate) fn new(parameters: &Parameters) -> Result<Self, Error> {
        let weights = &parameters.weights;
        let mut own = Self { small: [[[0; 16]; 6]; 6], large: Vec::new() };
        if parameters.has_large {
            let count = weights.large.len();
            own.large.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
            own.large.resize(count, [[0; 64]; 6]);
        }
        for (to, from) in own.small.iter_mut().zip(&weights.small) {
            for (to, by) in to.iter_mut().zip(BY_SMALL) {
                for (place, weight) in SMALL[0].iter().zip(from) {
                    let (x, y) = (place & 3, place.wrapping_shr(2));
                    let kind = match (x & 1, y & 1) {
                        (0, 0) => by[0],
                        (1, 1) => by[1],
                        _ => by[2],
                    };
                    if let Some(to) = to.get_mut(usize::from(*place)) {
                        *to = kind.wrapping_mul((*weight).into());
                    }
                }
            }
        }
        for (to, from) in own.large.iter_mut().zip(&weights.large) {
            for (to, by) in to.iter_mut().zip(BY_LARGE) {
                for (place, weight) in LARGE[0].iter().zip(from) {
                    let (x, y) = (place & 3, place.wrapping_shr(3) & 3);
                    let kind = match (x, y) {
                        (0, 0) => by[0],
                        (1 | 3, 1 | 3) => by[1],
                        (2, 2) => by[2],
                        (0, 1 | 3) | (1 | 3, 0) => by[3],
                        (0, 2) | (2, 0) => by[4],
                        _ => by[5],
                    };
                    if let Some(to) = to.get_mut(usize::from(*place)) {
                        *to = kind.wrapping_mul((*weight).into());
                    }
                }
            }
        }
        Ok(own)
    }

    pub(crate) fn small(&self, list: usize, quantizer: u32) -> &[i32; 16] {
        let six = usize::try_from(quantizer.wrapping_rem(6)).unwrap_or(0);
        self.small.get(list).and_then(|own| own.get(six)).unwrap_or(&[16; 16])
    }

    pub(crate) fn large(&self, list: usize, quantizer: u32) -> &[i32; 64] {
        let six = usize::try_from(quantizer.wrapping_rem(6)).unwrap_or(0);
        self.large.get(list).and_then(|own| own.get(six)).unwrap_or(&[16; 64])
    }
}

/// A product with the power of two that a quantizer stands for, less `bits` (§8.5.12.1, §8.5.13.1).
#[inline]
fn scaled(own: i32, by: i32, sixth: u32, bits: u32) -> i32 {
    let own = own.wrapping_mul(by);
    if let Some(up) = sixth.checked_sub(bits) {
        return own.wrapping_shl(up);
    }
    let down = bits.wrapping_sub(sixth);
    own.wrapping_add(1i32.wrapping_shl(down.wrapping_sub(1))).wrapping_shr(down)
}

/// Puts coefficients in their places: each is its level times 256, and its place.
#[inline]
pub(crate) fn place<const N: usize>(
    to: &mut [i32; N],
    from: &[i32],
    scales: &[i32; N],
    sixth: u32,
    bits: u32,
) {
    for own in from {
        let at = usize::try_from(own & 255).unwrap_or(0);
        if let (Some(to), Some(by)) = (to.get_mut(at), scales.get(at)) {
            *to = scaled(own.wrapping_shr(8), *by, sixth, bits);
        }
    }
}

/// The same without a scale.
#[inline]
pub(crate) fn place_plain<const N: usize>(to: &mut [i32; N], from: &[i32]) {
    for own in from {
        let at = usize::try_from(own & 255).unwrap_or(0);
        if let Some(to) = to.get_mut(at) {
            *to = own.wrapping_shr(8);
        }
    }
}

type Four = [i32; 4];
type Eight = [i32; 8];

/// Two lines of numbers, number by number.
#[inline]
fn both<const N: usize>(a: [i32; N], b: [i32; N], how: impl Fn(i32, i32) -> i32) -> [i32; N] {
    let mut own = a;
    for (own, b) in own.iter_mut().zip(b) {
        *own = how(*own, b);
    }
    own
}

#[inline]
fn sum<const N: usize>(a: [i32; N], b: [i32; N]) -> [i32; N] {
    both(a, b, i32::wrapping_add)
}

#[inline]
fn less<const N: usize>(a: [i32; N], b: [i32; N]) -> [i32; N] {
    both(a, b, i32::wrapping_sub)
}

/// Rows are columns.
#[inline]
fn turned<const N: usize>(own: &[[i32; N]; N]) -> [[i32; N]; N] {
    let mut to = [[0; N]; N];
    for (row, from) in own.iter().enumerate() {
        for (to, from) in to.iter_mut().zip(from) {
            if let Some(to) = to.get_mut(row) {
                *to = *from;
            }
        }
    }
    to
}

/// Four waves along a line, for four lines at once (§8.5.12.2).
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
#[expect(clippy::indexing_slicing, reason = "one loop over places that all rows have")]
#[expect(clippy::many_single_char_names, reason = "waves and their sums, as the standard has them")]
fn four(own: &mut [Four; 4]) {
    let [a, b, c, d] = *own;
    for i in 0..4 {
        let (e, f) = (a[i].wrapping_add(c[i]), a[i].wrapping_sub(c[i]));
        let g = b[i].wrapping_shr(1).wrapping_sub(d[i]);
        let h = b[i].wrapping_add(d[i].wrapping_shr(1));
        own[0][i] = e.wrapping_add(h);
        own[1][i] = f.wrapping_add(g);
        own[2][i] = f.wrapping_sub(g);
        own[3][i] = e.wrapping_sub(h);
    }
}

/// Rows as columns, by [`turned_eight`] or as it does.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
fn turned_four(own: [Four; 4]) -> [Four; 4] {
    let once = |[a, b, c, d]: [Four; 4]| {
        let [a0, a1, a2, a3] = a;
        let [b0, b1, b2, b3] = b;
        let [c0, c1, c2, c3] = c;
        let [d0, d1, d2, d3] = d;
        [[a0, c0, a1, c1], [a2, c2, a3, c3], [b0, d0, b1, d1], [b2, d2, b3, d3]]
    };
    once(once(own))
}

/// Eight rows of eight as columns. Rows that are four apart are laid together like teeth; after three times all are turned.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
#[expect(clippy::many_single_char_names, reason = "eight rows, one after the other")]
pub(crate) fn turned_eight<L: Copy>(own: [[L; 8]; 8]) -> [[L; 8]; 8] {
    let once = |[a, b, c, d, e, f, g, h]: [[L; 8]; 8]| {
        let teeth = |a: [L; 8], b: [L; 8]| {
            let [a0, a1, a2, a3, a4, a5, a6, a7] = a;
            let [b0, b1, b2, b3, b4, b5, b6, b7] = b;
            ([a0, b0, a1, b1, a2, b2, a3, b3], [a4, b4, a5, b5, a6, b6, a7, b7])
        };
        let ((a, b), (c, d), (e, f), (g, h)) = (teeth(a, e), teeth(b, f), teeth(c, g), teeth(d, h));
        [a, b, c, d, e, f, g, h]
    };
    once(once(once(own)))
}

/// Rows of a square.
#[inline]
fn rows<const N: usize, const ALL: usize>(own: &[i32; ALL]) -> [[i32; N]; N] {
    let mut to = [[0; N]; N];
    for (to, from) in to.iter_mut().zip(own.as_chunks::<N>().0) {
        *to = *from;
    }
    to
}

/// Sums of 64 times what a sample is changed by, as that.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
fn round<const N: usize>(own: &[[i32; N]; N]) -> [[i16; N]; N] {
    let mut to = [[0; N]; N];
    // (Sixteen at a time, as both squares have a multiple of that: for less there are no instructions. Of samples of 14 bits it has at most 15 and a sign, or one more than that
    // when it is rounded; what is made wrong has any value.)
    let all = to.as_flattened_mut().as_chunks_mut::<16>().0.iter_mut();
    for (to, from) in all.zip(own.as_flattened().as_chunks::<16>().0) {
        *to = each(from, |own| {
            let own = own.wrapping_add(32).wrapping_shr(6).clamp(-0x8000, 0x7FFF);
            let [low, high, ..] = own.to_le_bytes();
            i16::from_le_bytes([low, high])
        });
    }
    to
}

/// What a square of 4 by 4 adds.
pub(crate) fn small(own: &[i32; 16]) -> [[i16; 4]; 4] {
    // (Along the rows, and then along the columns.)
    let mut own = turned_four(rows(own));
    four(&mut own);
    own = turned_four(own);
    four(&mut own);
    round(&own)
}

/// Eight waves along a line, for eight lines at once (§8.5.13.2).
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
#[expect(clippy::indexing_slicing, reason = "one loop over places that all rows have")]
#[expect(clippy::many_single_char_names, reason = "waves and their sums, as the standard has them")]
fn eight(own: &mut [Eight; 8]) {
    let [a, b, c, d, e, f, g, h] = *own;
    let sum = i32::wrapping_add;
    let less = i32::wrapping_sub;
    let cut = i32::wrapping_shr;
    for i in 0..8 {
        let (a, b, c, d, e, f, g, h) = (a[i], b[i], c[i], d[i], e[i], f[i], g[i], h[i]);
        let (p0, p2) = (sum(a, e), less(a, e));
        let p4 = less(cut(c, 1), g);
        let p6 = sum(c, cut(g, 1));
        let p1 = less(less(less(f, d), h), cut(h, 1));
        let p3 = less(less(sum(b, h), d), cut(d, 1));
        let p5 = sum(sum(less(h, b), f), cut(f, 1));
        let p7 = sum(sum(sum(d, f), b), cut(b, 1));
        let (q0, q2, q4, q6) = (sum(p0, p6), sum(p2, p4), less(p2, p4), less(p0, p6));
        let (q1, q7) = (sum(p1, cut(p7, 2)), less(p7, cut(p1, 2)));
        let (q3, q5) = (sum(p3, cut(p5, 2)), less(cut(p3, 2), p5));
        own[0][i] = sum(q0, q7);
        own[1][i] = sum(q2, q5);
        own[2][i] = sum(q4, q3);
        own[3][i] = sum(q6, q1);
        own[4][i] = less(q6, q1);
        own[5][i] = less(q4, q3);
        own[6][i] = less(q2, q5);
        own[7][i] = less(q0, q7);
    }
}

/// What a square of 8 by 8 adds.
pub(crate) fn large(own: &[i32; 64]) -> [[i16; 8]; 8] {
    let mut own = turned_eight(rows(own));
    eight(&mut own);
    own = turned_eight(own);
    eight(&mut own);
    round(&own)
}

/// Makes a level of a wave of a sample, by the remainder of the quantizer by 6 and as [`BY_SMALL`] (8-419).
const TO_SMALL: [[i32; 3]; 6] = [
    [13107, 5243, 8066],
    [11916, 4660, 7490],
    [10082, 4194, 6554],
    [9362, 3647, 5825],
    [8192, 3355, 5243],
    [7282, 2893, 4559],
];

/// Of which of three kinds a place in a square of 4 by 4 is: see [`BY_SMALL`].
fn kind(at: usize) -> usize {
    match (at & 1, at.wrapping_shr(2) & 1) {
        (0, 0) => 0,
        (1, 1) => 1,
        _ => 2,
    }
}

/// The waves that samples have (8-415).
pub(crate) fn waves(own: &[Four; 4]) -> [i32; 16] {
    let lines = |[a, b, c, d]: [Four; 4]| {
        let (e, f, g, h) = (sum(a, d), sum(b, c), less(b, c), less(a, d));
        let twice = |own: Four| own.map(|own| own.wrapping_mul(2));
        [sum(e, f), sum(twice(h), g), less(e, f), less(h, twice(g))]
    };
    let own = turned(&lines(turned(&lines(*own))));
    let mut to = [0; 16];
    for (to, from) in to.iter_mut().zip(own.as_flattened()) {
        *to = *from;
    }
    to
}

/// How coefficients of a picture are made that is the same whatever others it is made of (§8.6): the quantizer of what is told, and that
/// which all is brought to; if all is made of another picture only for once, what is told is of the second.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Switch {
    pub(crate) quantizer: u32,
    pub(crate) switching: u32,
    pub(crate) is_once: bool,
}

impl Switch {
    /// The level of a wave, from that of what it is made of and the level that is told; `more` bits less for the slowest of colours, which
    /// are sums of four.
    pub(crate) fn level(self, at: usize, wave: i32, told: i32, more: u32) -> i32 {
        let kind = kind(at);
        let get = |table: &[[i32; 3]; 6], quantizer: u32| {
            let six = usize::try_from(quantizer.wrapping_rem(6)).unwrap_or(0);
            table.get(six).and_then(|own| own.get(kind)).copied().unwrap_or(0)
        };
        let round = |own: i32| {
            let six = self.switching.wrapping_div(6);
            let bits = six.wrapping_add(15).wrapping_add(more);
            let half = 1i64.wrapping_shl(bits.wrapping_sub(1));
            let size = i64::from(own.wrapping_abs());
            let size = size.wrapping_mul(get(&TO_SMALL, self.switching).into());
            let size = i32::try_from(size.wrapping_add(half).wrapping_shr(bits)).unwrap_or(0);
            if own < 0 { size.wrapping_neg() } else { size }
        };
        if self.is_once {
            return round(wave).wrapping_add(told);
        }
        // 16, 25 and 20: how much longer waves are there and back again (8-417).
        let long = [16, 25, 20].get(kind).copied().unwrap_or(16);
        let own = told.wrapping_mul(get(&BY_SMALL, self.quantizer)).wrapping_mul(long);
        let own = own.wrapping_shl(self.quantizer.wrapping_div(6));
        round(wave.wrapping_add(own.wrapping_shr(6u32.wrapping_sub(more))))
    }

    /// And from the level back to a wave, as §8.5.12.1 has it for weights that are all the same.
    pub(crate) fn wave(self, at: usize, level: i32) -> i32 {
        let six = usize::try_from(self.switching.wrapping_rem(6)).unwrap_or(0);
        let by = BY_SMALL.get(six).and_then(|own| own.get(kind(at))).copied().unwrap_or(0);
        level.wrapping_mul(by).wrapping_shl(self.switching.wrapping_div(6))
    }
}

/// Four numbers added up in four ways.
#[inline]
#[expect(clippy::many_single_char_names, reason = "waves and their sums, as the standard has them")]
fn ways([a, b, c, d]: [Four; 4]) -> [Four; 4] {
    let (e, f, g, h) = (sum(a, b), less(a, b), sum(c, d), less(c, d));
    [sum(e, g), less(e, g), less(f, h), sum(f, h)]
}

/// The slowest waves of the squares of a macroblock that is made as a whole (§8.5.10).
pub(crate) fn slowest(own: &[i32; 16], by: i32, sixth: u32) -> [i32; 16] {
    let own = ways(turned(&ways(turned(&rows(own)))));
    let mut to = [0; 16];
    for (to, from) in to.iter_mut().zip(own.as_flattened()) {
        *to = scaled(*from, by, sixth, 6);
    }
    to
}

/// The same of a colour with four squares (§8.5.11).
#[expect(clippy::many_single_char_names, reason = "waves and their sums, as the standard has them")]
pub(crate) fn slowest_of_four([a, b, c, d]: [i32; 4], by: i32, sixth: u32) -> [i32; 4] {
    let (e, f) = (a.wrapping_add(b), a.wrapping_sub(b));
    let (g, h) = (c.wrapping_add(d), c.wrapping_sub(d));
    [e.wrapping_add(g), f.wrapping_add(h), e.wrapping_sub(g), f.wrapping_sub(h)]
        .map(|own| own.wrapping_mul(by).wrapping_shl(sixth).wrapping_shr(5))
}

/// And with eight, two in a row; `by` and `sixth` are of a quantizer that is three more.
pub(crate) fn slowest_of_eight(own: &[i32; 8], by: i32, sixth: u32) -> [i32; 8] {
    let mut lines = [[0; 4]; 4];
    for (to, from) in lines.iter_mut().zip(own.as_chunks::<2>().0) {
        *to = [from[0].wrapping_add(from[1]), from[0].wrapping_sub(from[1]), 0, 0];
    }
    let mut to = [0; 8];
    for (to, from) in to.as_chunks_mut::<2>().0.iter_mut().zip(ways(lines)) {
        *to = [from[0], from[1]].map(|own| scaled(own, by, sixth, 6));
    }
    to
}
