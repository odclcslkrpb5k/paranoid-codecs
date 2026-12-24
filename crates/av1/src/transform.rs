//! From a transform's numbers to what is left after prediction (§7.13).
#![expect(clippy::many_single_char_names, reason = "names of the specification")]

use crate::tables::{COS128_LOOKUP, TRANSFORM_ROW_SHIFT};
use crate::tile::{at, tx_log2};

/// The most numbers a side has.
const SIDE: usize = 64;

type Line = [i32; SIDE];

/// `Round2`.
fn rounded(v: i64, bits: u32) -> i32 {
    let v = v.wrapping_add(1i64.wrapping_shl(bits) / 2).wrapping_shr(bits);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "what is too large goes round"
    )]
    let v = v as i32;
    v
}

fn cosine(angle: usize) -> i64 {
    let angle = angle & 255;
    let v: i32 = match angle {
        0..=64 => at(&COS128_LOOKUP, angle),
        65..=128 => at::<i32>(&COS128_LOOKUP, 128usize.wrapping_sub(angle)).wrapping_neg(),
        129..=192 => at::<i32>(&COS128_LOOKUP, angle.wrapping_sub(128)).wrapping_neg(),
        _ => at(&COS128_LOOKUP, 256usize.wrapping_sub(angle)),
    };
    v.into()
}

/// The `bits` lowest bits the other way round.
fn turned(bits: u32, v: usize) -> usize {
    v.reverse_bits().wrapping_shr(usize::BITS.wrapping_sub(bits))
}

/// One line of a transform.
struct Work<'a> {
    line: &'a mut Line,
    /// The most a sum may be, and the least is one less than that less than nothing.
    most: i32,
}

impl Work<'_> {
    /// `B`: turns two numbers by an angle; `over`: and changes them over.
    fn turn(&mut self, a: usize, b: usize, angle: usize, over: bool) {
        let (cos, sin) = (cosine(angle), cosine(angle.wrapping_sub(64)));
        if let Ok([a, b]) = self.line.get_disjoint_mut([a, b]) {
            let (x, y) = (i64::from(*a), i64::from(*b));
            let first = rounded(x.wrapping_mul(cos).wrapping_sub(y.wrapping_mul(sin)), 12);
            let second = rounded(x.wrapping_mul(sin).wrapping_add(y.wrapping_mul(cos)), 12);
            (*a, *b) = if over { (second, first) } else { (first, second) };
        }
    }

    /// `H`: sum and difference.
    fn sum(&mut self, a: usize, b: usize, over: bool) {
        let (a, b) = if over { (b, a) } else { (a, b) };
        if let Ok([a, b]) = self.line.get_disjoint_mut([a, b]) {
            let least = self.most.wrapping_neg().wrapping_sub(1);
            let (x, y) = (*a, *b);
            *a = x.saturating_add(y).max(least).min(self.most);
            *b = x.saturating_sub(y).max(least).min(self.most);
        }
    }

    /// §7.13.2.3, of 4 to 64 numbers; `n` is which power of two.
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "places of 64 at most, from counters of 32 at most"
    )]
    #[expect(clippy::too_many_lines, reason = "31 steps, as they are written")]
    fn cosines(&mut self, n: u32) {
        let copy = *self.line;
        for (i, slot) in self.line.iter_mut().enumerate().take(1usize.wrapping_shl(n)) {
            *slot = at(&copy, turned(n, i));
        }
        let odd = |i: usize| i & 1 == 1;
        if n == 6 {
            (0..16).for_each(|i| self.turn(32 + i, 63 - i, 63 - 4 * turned(4, i), false));
        }
        if n >= 5 {
            (0..8).for_each(|i| self.turn(16 + i, 31 - i, 6 + 8 * turned(3, 7 - i), false));
        }
        if n == 6 {
            (0..16).for_each(|i| self.sum(32 + i * 2, 33 + i * 2, odd(i)));
        }
        if n >= 4 {
            (0..4).for_each(|i| self.turn(8 + i, 15 - i, 12 + 16 * turned(2, 3 - i), false));
        }
        if n >= 5 {
            (0..8).for_each(|i| self.sum(16 + 2 * i, 17 + 2 * i, odd(i)));
        }
        if n == 6 {
            for i in 0..4 {
                (0..2).for_each(|j| {
                    self.turn(
                        62 - i * 4 - j,
                        33 + i * 4 + j,
                        60 - 16 * turned(2, i) + 64 * j,
                        true,
                    );
                });
            }
        }
        if n >= 3 {
            (0..2).for_each(|i| self.turn(4 + i, 7 - i, 56 - 32 * i, false));
        }
        if n >= 4 {
            (0..4).for_each(|i| self.sum(8 + 2 * i, 9 + 2 * i, odd(i)));
        }
        if n >= 5 {
            for i in 0..2 {
                (0..2).for_each(|j| {
                    self.turn(30 - 4 * i - j, 17 + 4 * i + j, 24 + 64 * j + 32 * (1 - i), true);
                });
            }
        }
        if n == 6 {
            for i in 0..8 {
                (0..2).for_each(|j| self.sum(32 + i * 4 + j, 35 + i * 4 - j, odd(i)));
            }
        }
        (0..2).for_each(|i| self.turn(2 * i, 2 * i + 1, 32 + 16 * i, i == 0));
        if n >= 3 {
            (0..2).for_each(|i| self.sum(4 + 2 * i, 5 + 2 * i, odd(i)));
        }
        if n >= 4 {
            (0..2).for_each(|i| self.turn(14 - i, 9 + i, 48 + 64 * i, true));
        }
        if n >= 5 {
            for i in 0..4 {
                (0..2).for_each(|j| self.sum(16 + 4 * i + j, 19 + 4 * i - j, odd(i)));
            }
        }
        if n == 6 {
            for i in 0..2 {
                (0..4).for_each(|j| {
                    self.turn(61 - i * 8 - j, 34 + i * 8 + j, 56 - i * 32 + (j / 2) * 64, true);
                });
            }
        }
        (0..2).for_each(|i| self.sum(i, 3 - i, false));
        if n >= 3 {
            self.turn(6, 5, 32, true);
        }
        if n >= 4 {
            for i in 0..2 {
                (0..2).for_each(|j| self.sum(8 + 4 * i + j, 11 + 4 * i - j, odd(i)));
            }
        }
        if n >= 5 {
            (0..4).for_each(|i| self.turn(29 - i, 18 + i, 48 + (i / 2) * 64, true));
        }
        if n == 6 {
            for i in 0..4 {
                (0..4).for_each(|j| self.sum(32 + 8 * i + j, 39 + 8 * i - j, odd(i)));
            }
        }
        if n >= 3 {
            (0..4).for_each(|i| self.sum(i, 7 - i, false));
        }
        if n >= 4 {
            (0..2).for_each(|i| self.turn(13 - i, 10 + i, 32, true));
        }
        if n >= 5 {
            for i in 0..2 {
                (0..4).for_each(|j| self.sum(16 + i * 8 + j, 23 + i * 8 - j, odd(i)));
            }
        }
        if n == 6 {
            (0..8).for_each(|i| self.turn(59 - i, 36 + i, if i < 4 { 48 } else { 112 }, true));
        }
        if n >= 4 {
            (0..8).for_each(|i| self.sum(i, 15 - i, false));
        }
        if n >= 5 {
            (0..4).for_each(|i| self.turn(27 - i, 20 + i, 32, true));
        }
        if n == 6 {
            for i in 0..8 {
                self.sum(32 + i, 47 - i, false);
                self.sum(48 + i, 63 - i, true);
            }
        }
        if n >= 5 {
            (0..16).for_each(|i| self.sum(i, 31 - i, false));
        }
        if n == 6 {
            (0..8).for_each(|i| self.turn(55 - i, 40 + i, 32, true));
            (0..32).for_each(|i| self.sum(i, 63 - i, false));
        }
    }

    /// §7.13.2.9, of 4, 8 or 16 numbers.
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "places of 16 at most, from counters of 8 at most"
    )]
    fn sines(&mut self, n: u32) {
        if n == 2 {
            return self.four_sines();
        }
        let count = 1usize.wrapping_shl(n);
        let copy = *self.line;
        for (i, slot) in self.line.iter_mut().enumerate().take(count) {
            *slot = at(&copy, if i & 1 == 1 { i ^ 1 } else { (count - 1) ^ i });
        }
        if n == 3 {
            (0..4).for_each(|i| self.turn(2 * i, 2 * i + 1, 60 - 16 * i, true));
            (0..4).for_each(|i| self.sum(i, 4 + i, false));
            (0..2).for_each(|i| self.turn(4 + 3 * i, 5 + i, 48 - 32 * i, true));
        } else {
            (0..8).for_each(|i| self.turn(2 * i, 2 * i + 1, 62 - 8 * i, true));
            (0..8).for_each(|i| self.sum(i, 8 + i, false));
            for i in 0..2 {
                self.turn(8 + 2 * i, 9 + 2 * i, 56 - 32 * i, true);
                self.turn(13 + 2 * i, 12 + 2 * i, 8 + 32 * i, true);
            }
            for j in 0..2 {
                (0..4).for_each(|i| self.sum(8 * j + i, 4 + 8 * j + i, false));
            }
            for j in 0..2 {
                (0..2).for_each(|i| self.turn(4 + 8 * j + 3 * i, 5 + 8 * j + i, 48 - 32 * i, true));
            }
        }
        for j in 0..count / 4 {
            (0..2).for_each(|i| self.sum(4 * j + i, 2 + 4 * j + i, false));
        }
        (0..count / 4).for_each(|i| self.turn(2 + 4 * i, 3 + 4 * i, 32, true));
        let copy = *self.line;
        for (i, slot) in self.line.iter_mut().enumerate().take(count) {
            let bit = |shift: u32| i.wrapping_shr(shift) & 1;
            let (a, b, c, d) = (bit(3), bit(2) ^ bit(3), bit(1) ^ bit(2), bit(0) ^ bit(1));
            let v: i32 = at(&copy, (d * 8 + c * 4 + b * 2 + a).wrapping_shr(4u32.wrapping_sub(n)));
            *slot = if i & 1 == 1 { v.wrapping_neg() } else { v };
        }
    }

    /// §7.13.2.6.
    fn four_sines(&mut self) {
        /// Sines of a ninth of a half turn, two, three and four, of 4096 with what goes before them.
        const SINES: [i64; 4] = [1321, 2482, 3344, 3803];
        let [one, two, three, four] = SINES;
        let [a, b, c, d, ..] = self.line;
        let (x0, x1, x2, x3) = (i64::from(*a), i64::from(*b), i64::from(*c), i64::from(*d));
        // (Of 32 bits by 12: they do not go round in 64.)
        let mul = |a: i64, b: i64| a.wrapping_mul(b);
        let first = mul(one, x0).wrapping_add(mul(four, x2)).wrapping_add(mul(two, x3));
        let second = mul(two, x0).wrapping_sub(mul(one, x2)).wrapping_sub(mul(four, x3));
        let both = mul(three, x1);
        let third = mul(three, x0.wrapping_sub(x2).wrapping_add(x3));
        *a = rounded(first.wrapping_add(both), 12);
        *b = rounded(second.wrapping_add(both), 12);
        *c = rounded(third, 12);
        *d = rounded(first.wrapping_add(second).wrapping_sub(both), 12);
    }

    /// §7.13.2.15.
    fn plain(&mut self, n: u32) {
        for slot in self.line.iter_mut().take(1usize.wrapping_shl(n)) {
            *slot = match n {
                2 => rounded(i64::from(*slot).wrapping_mul(5793), 12),
                3 => slot.wrapping_mul(2),
                4 => rounded(i64::from(*slot).wrapping_mul(11_586), 12),
                _ => slot.wrapping_mul(4),
            };
        }
    }

    /// §7.13.2.10: without loss.
    fn exact(&mut self, shift: u32) {
        let [first, second, third, fourth, ..] = self.line;
        let mut a = first.wrapping_shr(shift);
        let mut c = second.wrapping_shr(shift);
        let mut d = third.wrapping_shr(shift);
        let mut b = fourth.wrapping_shr(shift);
        a = a.wrapping_add(c);
        d = d.wrapping_sub(b);
        let e = a.wrapping_sub(d).wrapping_shr(1);
        b = e.wrapping_sub(b);
        c = e.wrapping_sub(c);
        (*first, *second, *third, *fourth) = (a.wrapping_sub(b), b, c, d.wrapping_add(c));
    }
}

/// What a line is made of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Wave {
    Cosines,
    Sines,
    Plain,
}

/// Which waves a kind of transform has down and across, and whether each goes backwards.
fn waves(kind: u8) -> ((Wave, bool), (Wave, bool)) {
    use Wave::{Cosines, Plain, Sines};
    let (dct, adst, flip, none) = ((Cosines, false), (Sines, false), (Sines, true), (Plain, false));
    match kind {
        0 => (dct, dct),
        1 => (adst, dct),
        2 => (dct, adst),
        3 => (adst, adst),
        4 => (flip, dct),
        5 => (dct, flip),
        6 => (flip, flip),
        7 => (adst, flip),
        8 => (flip, adst),
        10 => (dct, none),
        11 => (none, dct),
        12 => (adst, none),
        13 => (none, adst),
        14 => (flip, none),
        15 => (none, flip),
        _ => (none, none),
    }
}

/// What a transform's numbers (of 32 by 32 at most, a row after the other) are to be added to: rows of `out`,
/// each `stride` from the next. They are 0 afterwards.
pub(crate) fn add(
    numbers: &mut [i32],
    (tx, kind, exact): (u8, u8, bool),
    out: &mut [u16],
    stride: usize,
    depth: u8,
) {
    let (wide_log2, high_log2) = tx_log2(tx);
    let (across, down) = (wide_log2.wrapping_add(2), high_log2.wrapping_add(2));
    let (wide, high) = (1usize.wrapping_shl(across), 1usize.wrapping_shl(down));
    let ((down_wave, up), (across_wave, back)) = waves(kind);
    let most = |bits: u8| 1i32.wrapping_shl(u32::from(bits).wrapping_sub(1)).wrapping_sub(1);
    let (row_most, col_most) = (most(depth.wrapping_add(8)), most(depth.wrapping_add(6).max(16)));
    let shift = if exact { 0 } else { u32::from(at::<u8>(&TRANSFORM_ROW_SHIFT, tx)) };
    let mut all = [[0i32; SIDE]; SIDE];
    let stored = wide.min(32);
    let long = across.abs_diff(down) == 1;
    let run = |work: &mut Work<'_>, wave: Wave, n: u32| match wave {
        Wave::Cosines => work.cosines(n),
        Wave::Sines => work.sines(n),
        Wave::Plain => work.plain(n),
    };
    for (line, own) in all.iter_mut().zip(numbers.chunks_mut(stored)).take(high.min(32)) {
        if own.iter().all(|&v| v == 0) {
            continue;
        }
        for (slot, v) in line.iter_mut().zip(own) {
            *slot = if long { rounded(i64::from(*v).wrapping_mul(2896), 12) } else { *v };
            *v = 0;
        }
        let mut work = Work { line, most: row_most };
        if exact {
            work.exact(2);
        } else {
            run(&mut work, across_wave, across);
        }
        for v in line.iter_mut().take(wide) {
            *v = rounded(i64::from(*v), shift)
                .max(col_most.wrapping_neg().wrapping_sub(1))
                .min(col_most);
        }
    }
    let white = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
    for col in 0..wide {
        let mut line = [0i32; SIDE];
        for (slot, row) in line.iter_mut().zip(&all).take(high) {
            *slot = at(row, col);
        }
        let mut work = Work { line: &mut line, most: col_most };
        if exact {
            work.exact(0);
        } else {
            run(&mut work, down_wave, down);
        }
        let x = if back { wide.wrapping_sub(col).wrapping_sub(1) } else { col };
        let slots = out.iter_mut().skip(x).step_by(stride.max(1)).take(high);
        let one = |slot: &mut u16, v: i32| {
            let v = if exact { v } else { rounded(v.into(), 4) };
            *slot =
                u16::try_from(i32::from(*slot).saturating_add(v).max(0).min(white)).unwrap_or(0);
        };
        let line = line.get(..high).unwrap_or_default();
        if up {
            slots.zip(line.iter().rev()).for_each(|(slot, &v)| one(slot, v));
        } else {
            slots.zip(line).for_each(|(slot, &v)| one(slot, v));
        }
    }
}
