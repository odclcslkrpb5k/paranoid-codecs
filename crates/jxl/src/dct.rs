//! From frequencies to samples (Annex I): squares and oblongs of 8 to 256 samples a side, eight columns at a time, and
//! blocks of eight by eight that are not one transform.
#![expect(clippy::many_single_char_names, reason = "places in a small square, or X, Y and B")]

use crate::num::{at, real_size};
use crate::tables::CORNER;
use crate::{Error, many};
use std::f32::consts::{PI, SQRT_2};

/// Columns worked on at once.
const LANES: usize = 8;
/// The longest side.
const LONGEST: usize = 256;
/// The most means of eight by eight a block has.
const MEANS: usize = 1024;

type Lanes = [f32; LANES];

#[inline]
fn each(a: Lanes, b: Lanes, of: impl Fn(f32, f32) -> f32) -> Lanes {
    let mut out = [0.0; LANES];
    for (slot, (a, b)) in out.iter_mut().zip(a.into_iter().zip(b)) {
        *slot = of(a, b);
    }
    out
}

#[inline]
fn both(a: Lanes, b: Lanes) -> (Lanes, Lanes) {
    (each(a, b, |a, b| a + b), each(a, b, |a, b| a - b))
}

#[inline]
fn times(a: Lanes, by: f32) -> Lanes {
    a.map(|v| v * by)
}

/// `1 / (2 cos((i + 0.5) pi / 4))`, and of 8.
const HALF_4: [f32; 2] = [0.541_196_1, 1.306_563];
const HALF_8: [f32; 4] = [0.509_795_6, 0.601_344_9, 0.899_976_2, 2.562_915_4];

#[inline]
fn four([a, b, c, d]: [Lanes; 4]) -> [Lanes; 4] {
    let [first, second] = HALF_4;
    let (even, odd) = (both(a, c), both(times(b, SQRT_2), each(b, d, |b, d| b + d)));
    let (p, s) = both(even.0, times(odd.0, first));
    let (q, r) = both(even.1, times(odd.1, second));
    [p, q, r, s]
}

#[inline]
fn eight([a, b, c, d, e, f, g, h]: [Lanes; 8]) -> [Lanes; 8] {
    let sum = |a, b| each(a, b, |a, b| a + b);
    let [p, q, r, s] = four([a, c, e, g]);
    let [t, u, v, w] = four([times(b, SQRT_2), sum(b, d), sum(d, f), sum(f, h)]);
    let [i, j, k, l] = HALF_8;
    let (a, h) = both(p, times(t, i));
    let (b, g) = both(q, times(u, j));
    let (c, f) = both(r, times(v, k));
    let (d, e) = both(s, times(w, l));
    [a, b, c, d, e, f, g, h]
}

/// What the transforms are made with, and room to work in.
#[derive(Debug)]
pub(crate) struct Waves {
    /// `1 / (2 cos((i + 0.5) pi / n))` for n of 16, 32... one after the other: those of n begin at n / 2 - 8.
    halves: Vec<f32>,
    /// From n means to the n lowest frequencies of all, for n of 1, 2, 4... 32, one after the other: n rows of n.
    lowest: Vec<f32>,
    lines: Vec<Lanes>,
    spare: Vec<Lanes>,
    turned: Vec<f32>,
    means: Vec<f32>,
}

/// So many rows and columns, of a transform or a block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sides {
    pub(crate) rows: usize,
    pub(crate) cols: usize,
}

impl Waves {
    /// For blocks of `most` samples at most.
    pub(crate) fn new(most: usize) -> Result<Self, Error> {
        let mut halves = many(LONGEST.wrapping_sub(8), 0.0)?;
        let mut slots = halves.iter_mut();
        for n in [16usize, 32, 64, 128, 256] {
            for (i, slot) in (0..n / 2).zip(&mut slots) {
                *slot = 0.5 / ((real_size(i) + 0.5) * PI / real_size(n)).cos();
            }
        }
        // (1 + 4 + 16... + 1024 of them.)
        let mut lowest = many(1365, 0.0)?;
        let mut slots = lowest.iter_mut();
        for n in [1usize, 2, 4, 8, 16, 32] {
            let all = real_size(n);
            for k in 0..n {
                let own = real_size(k);
                let part = |by: f32| (own * PI / (2.0 * all * by)).cos();
                // A mean of eight is less of a wave the shorter it is.
                let less = part(2.0) * part(4.0) * part(8.0) * all;
                let much = if k == 0 { 1.0 } else { SQRT_2 } / less;
                for (i, slot) in (0..n).zip(&mut slots) {
                    *slot = much * (own * (real_size(i) + 0.5) * PI / all).cos();
                }
            }
        }
        Ok(Self {
            halves,
            lowest,
            lines: many(LONGEST, [0.0; LANES])?,
            spare: many(LONGEST, [0.0; LANES])?,
            turned: many(most, 0.0)?,
            means: many(MEANS, 0.0)?,
        })
    }

    /// Samples of a block of frequencies, which are kept with the longer side across. They come in its place.
    pub(crate) fn block(&mut self, v: &mut [f32], sides: Sides) {
        let Sides { rows, cols } = sides;
        let all = rows.saturating_mul(cols);
        let turned = self.turned.get_mut(..all).unwrap_or_default();
        let v = v.get_mut(..all).unwrap_or_default();
        let mut run = Run { halves: &self.halves, lines: &mut self.lines, spare: &mut self.spare };
        if rows < cols {
            run.columns(v, Sides { rows, cols }, turned, true);
            run.columns(turned, Sides { rows: cols, cols: rows }, v, true);
        } else {
            run.columns(v, Sides { rows: cols, cols: rows }, turned, true);
            run.columns(turned, sides, v, false);
        }
    }

    /// The lowest frequencies of a transform, from means of eight by eight: the longer side across, `v` being as wide as
    /// the transform's longer side.
    pub(crate) fn lowest(&mut self, means: &[f32], sides: Sides, v: &mut [f32]) {
        let Sides { rows, cols } = sides;
        let table = |n: usize| {
            // (All before it add up to a third of its own.)
            let from = n.saturating_mul(n).wrapping_sub(1) / 3;
            self.lowest.get(from..).unwrap_or_default().chunks_exact(n.max(1))
        };
        // Rows first: each new one is a row of means with waves across.
        for (own, out) in
            means.chunks_exact(cols.max(1)).zip(self.means.chunks_exact_mut(cols.max(1))).take(rows)
        {
            for (slot, wave) in out.iter_mut().zip(table(cols)) {
                *slot = own.iter().zip(wave).map(|(a, b)| a * b).sum();
            }
        }
        let wide = rows.max(cols).saturating_mul(8);
        for (down, wave) in (0..rows).zip(table(rows)) {
            for across in 0..cols {
                let own = self.means.iter().skip(across).step_by(cols.max(1));
                let sum = own.zip(wave).map(|(a, b)| a * b).sum();
                let (row, col) = if rows < cols { (down, across) } else { (across, down) };
                if let Some(slot) = v.get_mut(row.saturating_mul(wide).saturating_add(col)) {
                    *slot = sum;
                }
            }
        }
    }
}

struct Run<'w> {
    halves: &'w [f32],
    lines: &'w mut [Lanes],
    spare: &'w mut [Lanes],
}

impl Run<'_> {
    /// Makes samples of each column of frequencies; `turn`: and rows of what were columns.
    fn columns(&mut self, from: &[f32], sides: Sides, to: &mut [f32], turn: bool) {
        let Sides { rows, cols } = sides;
        for first in (0..cols).step_by(LANES) {
            let lines = self.lines.get_mut(..rows).unwrap_or_default();
            for (line, row) in lines.iter_mut().zip(from.chunks_exact(cols.max(1))) {
                *line = match row.get(first..).and_then(<[f32]>::first_chunk) {
                    Some(whole) => *whole,
                    None => std::array::from_fn(|i| at(row, first.wrapping_add(i))),
                };
            }
            inverse(self.halves, lines, self.spare);
            if turn {
                let start = first.saturating_mul(rows);
                let out = to.get_mut(start..).unwrap_or_default();
                turn_lines(lines, out, rows);
            } else {
                for (line, row) in lines.iter().zip(to.chunks_exact_mut(cols.max(1))) {
                    let out = row.get_mut(first..).unwrap_or_default();
                    out.iter_mut().zip(line).for_each(|(slot, v)| *slot = *v);
                }
            }
        }
    }
}

/// Eight columns to eight rows (or fewer, if there is no room).
fn turn_lines(lines: &[Lanes], out: &mut [f32], rows: usize) {
    let mut each = out.chunks_exact_mut(rows.max(1));
    for lane in 0..LANES {
        let Some(row) = each.next() else { break };
        for (slot, line) in row.iter_mut().zip(lines) {
            *slot = at(line, lane);
        }
    }
}

/// Columns of frequencies to samples; `spare` is as long.
fn inverse(halves: &[f32], v: &mut [Lanes], spare: &mut [Lanes]) {
    if let Ok(own) = <&mut [Lanes; 8]>::try_from(&mut *v) {
        *own = eight(*own);
        return;
    }
    if let Ok(own) = <&mut [Lanes; 4]>::try_from(&mut *v) {
        *own = four(*own);
        return;
    }
    let half = v.len() / 2;
    let Some((even, rest)) = spare.split_at_mut_checked(half) else { return };
    let Some(odd) = rest.get_mut(..half) else { return };
    let mut before = [0.0; LANES];
    let (pairs, _) = v.as_chunks::<2>();
    for (([a, b], even), odd) in pairs.iter().zip(&mut *even).zip(&mut *odd) {
        *even = *a;
        *odd = each(*b, before, |a, b| a + b);
        before = *b;
    }
    if let Some(first) = odd.first_mut() {
        *first = times(*first, SQRT_2);
    }
    let (one, two) = v.split_at_mut(half);
    inverse(halves, even, one);
    inverse(halves, odd, two);
    let own = halves.get(half.wrapping_sub(8)..).unwrap_or_default();
    let ends = one.iter_mut().zip(two.iter_mut().rev());
    for ((top, bottom), ((even, odd), by)) in ends.zip(even.iter().zip(&*odd).zip(own)) {
        (*top, *bottom) = both(*even, times(*odd, *by));
    }
}

/// How an eight by eight block is made that is not one transform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Small {
    /// Samples themselves, less one of each quarter.
    Plain,
    /// Sums and differences of two.
    Twos,
    /// Four of four by four.
    Fours,
    /// Two of four rows by eight.
    Flat,
    /// Two of eight rows by four.
    Tall,
    /// A corner cut off, the rest of its half, and the other half: whether it is right, and below.
    Corner(bool, bool),
}

/// Eight rows of eight.
type Square = [f32; 64];

fn get(v: &Square, x: usize, y: usize) -> f32 {
    at(v, y.wrapping_mul(8).wrapping_add(x))
}

fn part<const N: usize>(
    from: &Square,
    cols: usize,
    of: impl Fn(usize, usize) -> (usize, usize),
) -> [f32; N] {
    std::array::from_fn(|i| {
        let (x, y) = of(i.checked_rem(cols).unwrap_or(0), i.checked_div(cols).unwrap_or(0));
        get(from, x, y)
    })
}

fn put(v: &mut Square, own: &[f32], cols: usize, (x, y): (usize, usize)) {
    for (row, line) in
        own.chunks_exact(cols.max(1)).zip(v.as_chunks_mut::<8>().0.iter_mut().skip(y))
    {
        line.iter_mut().skip(x).zip(row).for_each(|(slot, v)| *slot = *v);
    }
}

/// Four means mixed, taken apart, each with where its quarter is.
fn quarters(v: &Square) -> [(usize, usize, f32); 4] {
    let (a, b, c, d) = (get(v, 0, 0), get(v, 1, 0), get(v, 0, 1), get(v, 1, 1));
    [(0, 0, a + b + c + d), (1, 0, a + b - c - d), (0, 1, a - b + c - d), (1, 1, a - b - c + d)]
}

fn set_first(v: &mut [f32], mean: f32) {
    v.iter_mut().take(1).for_each(|slot| *slot = mean);
}

impl Waves {
    pub(crate) fn small(&mut self, v: &mut Square, how: Small) {
        let from = *v;
        let twice = |a: usize, b: usize| a.wrapping_mul(2).wrapping_add(b);
        let four = |v: usize| v.wrapping_mul(4);
        let (square, flat) = (Sides { rows: 4, cols: 4 }, Sides { rows: 4, cols: 8 });
        match how {
            Small::Plain => {
                for (x, y, mean) in quarters(&from) {
                    let mut own: [f32; 16] = part(&from, 4, |i, j| (twice(i, x), twice(j, y)));
                    let sum: f32 = own.iter().skip(1).sum();
                    let centre = mean - sum / 16.0;
                    // (The one whose place the mean has is where the centre is.)
                    let [first, _, _, _, _, sixth, ..] = &mut own;
                    (*first, *sixth) = (*sixth, 0.0);
                    let own = own.map(|v| v + centre);
                    put(v, &own, 4, (four(x), four(y)));
                }
            }
            Small::Twos => {
                for half in [1usize, 2, 4] {
                    let old = *v;
                    for y in 0..half {
                        for x in 0..half {
                            let (far_x, far_y) = (x.wrapping_add(half), y.wrapping_add(half));
                            let (p, q) = (get(&old, x, y), get(&old, far_x, y));
                            let (r, s) = (get(&old, x, far_y), get(&old, far_x, far_y));
                            let own = [p + q + r + s, p + q - r - s, p - q + r - s, p - q - r + s];
                            put(v, &own, 2, (twice(x, 0), twice(y, 0)));
                        }
                    }
                }
            }
            Small::Fours => {
                for (x, y, mean) in quarters(&from) {
                    let mut own: [f32; 16] = part(&from, 4, |i, j| (twice(i, x), twice(j, y)));
                    set_first(&mut own, mean);
                    self.block(&mut own, square);
                    put(v, &own, 4, (four(x), four(y)));
                }
            }
            Small::Flat | Small::Tall => {
                let (a, b) = (get(&from, 0, 0), get(&from, 0, 1));
                for (k, mean) in [(0, a + b), (1, a - b)] {
                    let mut own: [f32; 32] = part(&from, 8, |i, j| (i, twice(j, k)));
                    set_first(&mut own, mean);
                    if how == Small::Flat {
                        self.block(&mut own, flat);
                        put(v, &own, 8, (0, four(k)));
                    } else {
                        self.block(&mut own, Sides { rows: 8, cols: 4 });
                        put(v, &own, 4, (four(k), 0));
                    }
                }
            }
            Small::Corner(right, below) => {
                let (p, q, r) = (get(&from, 0, 0), get(&from, 1, 0), get(&from, 0, 1));
                let (x, y) = (usize::from(right), usize::from(below));
                let mut cut: [f32; 16] = part(&from, 4, |i, j| (twice(i, 0), twice(j, 0)));
                set_first(&mut cut, (p + q + r) * 4.0);
                let mut own = [0f32; 16];
                for (much, wave) in cut.iter().zip(&CORNER) {
                    own.iter_mut().zip(wave).for_each(|(slot, w)| *slot += much * w);
                }
                if right {
                    own.as_chunks_mut::<4>().0.iter_mut().for_each(|row| row.reverse());
                }
                if below {
                    own.reverse();
                    own.as_chunks_mut::<4>().0.iter_mut().for_each(|row| row.reverse());
                }
                put(v, &own, 4, (four(x), four(y)));
                let mut own: [f32; 16] = part(&from, 4, |i, j| (twice(i, 1), twice(j, 0)));
                set_first(&mut own, p + r - q);
                self.block(&mut own, square);
                put(v, &own, 4, (four(x ^ 1), four(y)));
                let mut own: [f32; 32] = part(&from, 8, |i, j| (i, twice(j, 1)));
                set_first(&mut own, p - r);
                self.block(&mut own, flat);
                put(v, &own, 8, (0, four(y ^ 1)));
            }
        }
    }
}

#[cfg(test)]
#[expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    reason = "small numbers"
)]
mod tests {
    use super::*;

    fn wave(k: usize, x: usize, n: usize) -> f64 {
        let much = if k == 0 { 1.0 } else { std::f64::consts::SQRT_2 };
        much * (k as f64 * (x as f64 + 0.5) * std::f64::consts::PI / n as f64).cos()
    }

    /// The transforms against their definition: a mean, and waves times the root of 2.
    #[test]
    fn blocks_are_as_defined() {
        let mut waves = Waves::new(65_536).unwrap();
        for (rows, cols) in
            [(4, 4), (8, 4), (4, 8), (8, 8), (16, 8), (8, 32), (64, 32), (32, 64), (256, 8)]
        {
            let some = |i: usize| ((i * 7919 % 101) as f32 - 50.0) / (1 + i) as f32;
            let from: Vec<f32> = (0..rows * cols).map(some).collect();
            let mut v = from.clone();
            waves.block(&mut v, Sides { rows, cols });
            for i in (0..rows * cols).step_by(37) {
                let (x, y) = (i % cols, i / cols);
                let mut sum = 0.0;
                for f in 0..rows {
                    for g in 0..cols {
                        let at = if rows < cols { f * cols + g } else { g * rows + f };
                        sum += f64::from(from[at]) * wave(f, y, rows) * wave(g, x, cols);
                    }
                }
                assert!((sum as f32 - v[i]).abs() < 1e-3, "{rows}x{cols} at {i}: {sum} {}", v[i]);
            }
        }
    }

    /// The lowest frequencies made of means give back a block with those means.
    #[test]
    fn means_stay() {
        let mut waves = Waves::new(65_536).unwrap();
        for (rows, cols) in [(1, 2), (2, 1), (2, 2), (4, 2), (2, 8), (4, 4), (32, 16)] {
            let means: Vec<f32> = (0..rows * cols).map(|i| (i * 31 % 17) as f32 - 8.0).collect();
            let mut v = vec![0.0; rows * cols * 64];
            waves.lowest(&means, Sides { rows, cols }, &mut v);
            waves.block(&mut v, Sides { rows: rows * 8, cols: cols * 8 });
            for (i, mean) in crate::num::numbered(&*means) {
                let (x, y) = (i % cols * 8, i / cols * 8);
                let sum: f32 = (0..64).map(|k| v[(y + k / 8) * cols * 8 + x + k % 8]).sum();
                assert!(
                    (sum / 64.0 - mean).abs() < 1e-3,
                    "{rows}x{cols} {i}: {} {mean}",
                    sum / 64.0
                );
            }
        }
    }
}
