//! From a block's numbers to its samples, with fractions of the numbers and samples of more than 8 bits: as `ProRes` (SMPTE RDD 36, §7.4) and DV
//! (SMPTE 314M, §5.2) have it.
//!
//! The first says how near the result has to come (its Annex A, which a test here holds this to), and not how it is made. This is the plain way:
//! each line is a sum of eight waves, those that are alike to both sides of the middle and those that are not each taken together.

/// `cos(i * pi / 16) * sqrt(2) * 2^14` for `i` from 1 to 7, to the nearest.
const W: [i32; 7] = [22725, 21407, 19266, 16384, 12873, 8867, 4520];
/// By how many bits the sums of the first pass are made smaller: those of [`W`], so that eighths go in and come out.
const FIRST: u32 = 14;
/// Half of that, so that what is cut off is to the nearest.
const HALF: i32 = 1 << (FIRST - 1);
/// By how many bits a sum of the second pass is larger than a value: 14 of [`W`], 3 of those eighths, and 3 for the size of a block.
const SECOND: u32 = 20;
/// Values go from -256 to 256, which is 2 to the power of 9 of them.
const VALUES: u32 = 9;

/// A line or a column of a block.
type Eight = [i16; 8];

/// So many of a number.
#[inline]
fn times(own: i16, by: i32) -> i32 {
    i32::from(own).wrapping_mul(by)
}

/// The waves of four numbers that are alike to both sides of the middle, as far as that; `more` is added to all.
#[inline]
fn alike([a0, a2, a4, a6]: [i16; 4], more: i32) -> [i32; 4] {
    let [_, w2, _, w4, _, w6, _] = W;
    let (high, low) = (
        times(a0, w4).wrapping_add(times(a4, w4)).wrapping_add(more),
        times(a0, w4).wrapping_sub(times(a4, w4)).wrapping_add(more),
    );
    let wide = times(a2, w2).wrapping_add(times(a6, w6));
    let narrow = times(a2, w6).wrapping_sub(times(a6, w2));
    [
        high.wrapping_add(wide),
        low.wrapping_add(narrow),
        low.wrapping_sub(narrow),
        high.wrapping_sub(wide),
    ]
}

/// Sums and differences: the second are those of the lines on the other side of the middle.
#[inline]
fn both(even: [i32; 4], odd: [i32; 4]) -> [i32; 8] {
    let ([e0, e1, e2, e3], [o0, o1, o2, o3]) = (even, odd);
    [
        e0.wrapping_add(o0),
        e1.wrapping_add(o1),
        e2.wrapping_add(o2),
        e3.wrapping_add(o3),
        e3.wrapping_sub(o3),
        e2.wrapping_sub(o2),
        e1.wrapping_sub(o1),
        e0.wrapping_sub(o0),
    ]
}

/// One line of 8 numbers.
#[inline]
fn line([a0, a1, a2, a3, a4, a5, a6, a7]: Eight, more: i32) -> [i32; 8] {
    let [w1, _, w3, _, w5, _, w7] = W;
    let four = |x1: i32, x3: i32, x5: i32, x7: i32| {
        let first = times(a1, x1).wrapping_add(times(a3, x3));
        first.wrapping_add(times(a5, x5).wrapping_add(times(a7, x7)))
    };
    let odd = [
        four(w1, w3, w5, w7),
        four(w3, w7.wrapping_neg(), w1.wrapping_neg(), w5.wrapping_neg()),
        four(w5, w1.wrapping_neg(), w7, w3),
        four(w7, w5.wrapping_neg(), w3, w1.wrapping_neg()),
    ];
    both(alike([a0, a2, a4, a6], more), odd)
}

/// Eight lines side by side, `of` being given the numbers of one and giving what they become. (Written so that a compiler sees that they are all
/// alike, and does eight at once.)
#[inline]
fn pass<T: Copy + Default>(all: &[Eight; 8], of: impl Fn(Eight) -> [T; 8]) -> [[T; 8]; 8] {
    let [a, b, c, d, e, f, g, h] = all;
    let mut out = [[T::default(); 8]; 8];
    let [p, q, r, s, t, u, v, w] = &mut out;
    let from = a.iter().zip(b).zip(c.iter().zip(d)).zip(e.iter().zip(f).zip(g.iter().zip(h)));
    let to = p.iter_mut().zip(q).zip(r.iter_mut().zip(s));
    let to = to.zip(t.iter_mut().zip(u).zip(v.iter_mut().zip(w)));
    for ((((a, b), (c, d)), ((e, f), (g, h))), (((p, q), (r, s)), ((t, u), (v, w)))) in from.zip(to)
    {
        [*p, *q, *r, *s, *t, *u, *v, *w] = of([*a, *b, *c, *d, *e, *f, *g, *h]);
    }
    out
}

/// Without so many of its lowest bits; what does not fit is the largest there is, or the least.
#[inline]
fn cut(own: i32, down: u32) -> i16 {
    let own = own.wrapping_shr(down).clamp(-0x8000, 0x7FFF);
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "it fits, by the line above"
    )]
    let own = own as i16;
    own
}

/// The first pass: across all lines.
#[inline]
fn across(own: &[i16; 64]) -> [Eight; 8] {
    let mut lines = [[0; 8]; 8];
    for (to, own) in lines.iter_mut().zip(own.as_chunks::<8>().0) {
        *to = *own;
    }
    turned(&pass(&lines, |own| line(own, HALF).map(|own| cut(own, FIRST))))
}

/// Columns for rows: three times what is four lines apart is put side by side.
#[inline]
fn turned(own: &[Eight; 8]) -> [Eight; 8] {
    step(&step(&step(own)))
}

/// The first four lines and the last four, a number of the one and a number of the other in turn.
#[inline]
fn step(own: &[Eight; 8]) -> [Eight; 8] {
    let [a, b, c, d, e, f, g, h] = own;
    let low = |a: &Eight, b: &Eight| [a[0], b[0], a[1], b[1], a[2], b[2], a[3], b[3]];
    let high = |a: &Eight, b: &Eight| [a[4], b[4], a[5], b[5], a[6], b[6], a[7], b[7]];
    [low(a, e), high(a, e), low(b, f), high(b, f), low(c, g), high(c, g), low(d, h), high(d, h)]
}

/// How sums of the second pass become samples.
#[derive(Clone, Copy, Debug)]
struct Last {
    /// By how many bits they are too large.
    down: u32,
    /// The least and the largest value: 0 is in the middle of them. (-32768 to 32767 for 16 bits, so that all is in 16 bits here too.)
    least: i16,
    most: i16,
}

impl Last {
    #[inline]
    fn new(bits: u32) -> Self {
        let most = cut(1i32.wrapping_shl(bits.wrapping_sub(1)).wrapping_sub(1), 0);
        Self { down: SECOND.wrapping_add(VALUES).wrapping_sub(bits), least: !most, most }
    }

    /// What is added to a sum, so that what is cut off is to the nearest.
    #[inline]
    fn more(self) -> i32 {
        1i32.wrapping_shl(self.down.wrapping_sub(1))
    }

    #[inline]
    fn sample(self, own: i32) -> u16 {
        let own = cut(own, self.down).max(self.least).min(self.most);
        own.wrapping_sub(self.least).cast_unsigned()
    }
}

/// The samples of a block, line after line: of numbers in eighths, a column after the other.
#[inline]
#[must_use]
pub fn samples(own: &[i16; 64], bits: u32) -> [[u16; 8]; 8] {
    let last = Last::new(bits);
    // (Of columns the first of each comes first: so across, and then down.)
    pass(&across(own), |own| line(own, last.more()).map(|own| last.sample(own)))
}

/// The same where only the first number is not 0.
#[inline]
#[must_use]
pub fn flat(own: &[i16; 64], bits: u32) -> [[u16; 8]; 8] {
    let [own, ..] = own;
    let [_, _, _, w4, ..] = W;
    let last = Last::new(bits);
    // (The first pass gives the number itself.)
    [[last.sample(times(*own, w4).wrapping_add(last.more())); 8]; 8]
}

/// The samples of a block whose lines are of two fields (SMPTE 314M's 2-4-8): the first four numbers down are of the sums of each two lines, the
/// others of their differences.
#[must_use]
pub fn fields(own: &[i16; 64], bits: u32) -> [[u16; 8]; 8] {
    let last = Last::new(bits);
    pass(&across(own), |[s0, s1, s2, s3, d0, d1, d2, d3]| {
        // (Half as many lines have every other wave of eight, as far as the middle.)
        let [a, b, c, d] = alike([s0, s1, s2, s3], last.more());
        let [p, q, r, s] = alike([d0, d1, d2, d3], 0);
        [
            a.wrapping_add(p),
            a.wrapping_sub(p),
            b.wrapping_add(q),
            b.wrapping_sub(q),
            c.wrapping_add(r),
            c.wrapping_sub(r),
            d.wrapping_add(s),
            d.wrapping_sub(s),
        ]
        .map(|own| last.sample(own))
    })
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::arithmetic_side_effects,
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "a test: numbers of a few bits"
    )]

    use std::f64::consts::PI;

    /// How much of wave `u` there is at place `x`.
    fn wave(x: usize, u: usize) -> f64 {
        let size = if u == 0 { 0.5f64.sqrt() } else { 1.0 };
        size / 2.0 * ((2 * x + 1) as f64 * u as f64 * PI / 16.0).cos()
    }

    fn transform(own: &[f64; 64], is_back: bool) -> [f64; 64] {
        let mut out = *own;
        for _ in 0..2 {
            let mut new = [0.0; 64];
            for (row, line) in out.as_chunks::<8>().0.iter().enumerate() {
                for to in 0..8 {
                    let by = |from: usize| if is_back { wave(to, from) } else { wave(from, to) };
                    // (Turned as well, so that the second time goes the other way.)
                    new[to * 8 + row] =
                        line.iter().enumerate().map(|(from, own)| own * by(from)).sum();
                }
            }
            out = new;
        }
        out
    }

    /// Annex A of the standard: how far from the true values this may be, of blocks drawn by lot. The samples of 16 bits stand for
    /// values with their fractions.
    #[test]
    fn it_is_as_near_as_the_standard_wants() {
        let mut state = 1i32;
        let mut lot = |low: i32, high: i32| {
            // (The generator of IEEE 1180-1990.)
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let part = f64::from(state & 0x7FFF_FFFE) / f64::from(0x7FFF_FFFF);
            (part * f64::from(low + high + 1)) as i32 - low
        };
        for (low, high) in [(2048, 2047), (40, 40), (2400, 2400)] {
            let blocks: Vec<[i32; 64]> =
                (0..10_000).map(|_| std::array::from_fn(|_| lot(low, high))).collect();
            for sign in [1, -1] {
                let (mut mean, mut square) = ([0.0; 64], [0.0; 64]);
                for block in &blocks {
                    let block = block.map(|own| f64::from(own * sign) / 8.0);
                    let numbers = transform(&block, false)
                        .map(|own| ((own * 4.0).round() / 4.0).clamp(-2048.0, 2047.75));
                    let wanted = transform(&numbers, true).map(|own| own.clamp(-256.0, 256.0));
                    let eighths: [i16; 64] =
                        std::array::from_fn(|at| (numbers[at % 8 * 8 + at / 8] * 8.0) as i16);
                    let own = super::samples(&eighths, 16);
                    for (at, wanted) in wanted.iter().enumerate() {
                        let own = own[at / 8][at % 8];
                        // (The last number there is stands for all that is clipped, which the annex has as 256.)
                        let own =
                            if own == u16::MAX { 256.0 } else { f64::from(own) / 128.0 - 256.0 };
                        let off = own - wanted;
                        assert!(off.abs() <= 0.15, "{off}");
                        mean[at] += off / 10_000.0;
                        square[at] += off * off / 10_000.0;
                    }
                }
                assert!(square.iter().all(|own| *own <= 0.002));
                assert!(square.iter().sum::<f64>() / 64.0 <= 0.001);
                assert!(mean.iter().all(|own| own.abs() <= 0.0015), "{mean:?}");
                let all = mean.iter().sum::<f64>() / 64.0;
                assert!(all.abs() <= 0.00015, "{low} {sign}: {all}");
            }
        }
    }

    /// By the sums that SMPTE 314M has.
    #[test]
    fn fields_are_as_is_written() {
        let mut state = 7u32;
        for _ in 0..200 {
            let mut own = [0i16; 64];
            for own in &mut own {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *own = (state >> 21) as i16 - 1024;
            }
            let found = super::fields(&own, 16);
            for (y, line) in found.iter().enumerate() {
                for (x, found) in line.iter().enumerate() {
                    let mut sum = 0.0;
                    for h in 0..8 {
                        for u in 0..4 {
                            let sign = if y % 2 == 1 { -1.0 } else { 1.0 };
                            let both =
                                f64::from(own[h * 8 + u]) + sign * f64::from(own[h * 8 + u + 4]);
                            sum += both / 8.0 * wave(x, h) * wave(y / 2, 2 * u);
                        }
                    }
                    let found = f64::from(*found) / 128.0 - 256.0;
                    assert!((found - sum.clamp(-256.0, 255.99)).abs() < 0.15, "{found} {sum}");
                }
            }
        }
    }

    #[test]
    fn a_block_of_one_number_is_the_same_either_way() {
        for first in (-17_000..17_000).step_by(37) {
            let mut own = [0; 64];
            own[0] = first;
            for bits in [10, 12] {
                assert_eq!(super::samples(&own, bits), super::flat(&own, bits), "{first}");
            }
        }
    }
}
