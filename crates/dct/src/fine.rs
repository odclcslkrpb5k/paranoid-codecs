//! From a block's numbers to its samples, with fractions of the numbers and samples of more than 8 bits: as `ProRes` (SMPTE RDD 36, §7.4) and DV
//! (SMPTE 314M, §5.2) have it.
//!
//! The first says how near the result has to come (its Annex A, which a test here holds this to), and not how it is made. This is the plain way:
//! each line is a sum of eight waves, those that are alike to both sides of the middle and those that are not each taken together.

/// `cos(i * pi / 16) * sqrt(2) * 2^14` for `i` from 1 to 7, to the nearest.
const W: [i32; 7] = [22725, 21407, 19266, 16384, 12873, 8867, 4520];
/// By how many bits the sums of the first pass are made smaller: so sixteenths are left of what comes in as eighths.
const FIRST: u32 = 13;
/// By how many bits a sum of the second pass is larger than a value: 14 of [`W`], 4 of those sixteenths, and 3 for the size of a block.
const SECOND: u32 = 21;
/// Values go from -256 to 256, which is 2 to the power of 9 of them.
const VALUES: u32 = 9;

type Eight = [i32; 8];

/// Each of eight by the same.
#[inline]
fn times(own: &Eight, by: i32) -> Eight {
    own.map(|own| own.wrapping_mul(by))
}

#[inline]
fn both(a: &Eight, b: &Eight, by: impl Fn(i32, i32) -> i32) -> Eight {
    let mut own = *a;
    for (own, b) in own.iter_mut().zip(b) {
        *own = by(*own, *b);
    }
    own
}

/// `a * x + b * y`.
#[inline]
fn sum(a: &Eight, x: i32, b: &Eight, y: i32) -> Eight {
    both(a, b, |a, b| a.wrapping_mul(x).wrapping_add(b.wrapping_mul(y)))
}

#[inline]
fn add(a: &Eight, b: &Eight) -> Eight {
    both(a, b, i32::wrapping_add)
}

#[inline]
fn less(a: &Eight, b: &Eight) -> Eight {
    both(a, b, i32::wrapping_sub)
}

/// Eight lines at once, one in each place of the eight; `more` is added to all.
#[inline]
fn pass(own: &[Eight; 8], more: i32, down: u32) -> [Eight; 8] {
    let [a0, a1, a2, a3, a4, a5, a6, a7] = own;
    let [w1, w2, w3, w4, w5, w6, w7] = W;
    let middle = times(a0, w4).map(|own| own.wrapping_add(more));
    let fourth = times(a4, w4);
    let (high, low) = (add(&middle, &fourth), less(&middle, &fourth));
    let (wide, narrow) = (sum(a2, w2, a6, w6), sum(a2, w6, a6, w2.wrapping_neg()));
    let even = [add(&high, &wide), add(&low, &narrow), less(&low, &narrow), less(&high, &wide)];
    let odd = [
        add(&sum(a1, w1, a3, w3), &sum(a5, w5, a7, w7)),
        add(
            &sum(a1, w3, a3, w7.wrapping_neg()),
            &sum(a5, w1.wrapping_neg(), a7, w5.wrapping_neg()),
        ),
        add(&sum(a1, w5, a3, w1.wrapping_neg()), &sum(a5, w7, a7, w3)),
        add(&sum(a1, w7, a3, w5.wrapping_neg()), &sum(a5, w3, a7, w1.wrapping_neg())),
    ];
    let [e0, e1, e2, e3] = &even;
    let [o0, o1, o2, o3] = &odd;
    [
        add(e0, o0),
        add(e1, o1),
        add(e2, o2),
        add(e3, o3),
        less(e3, o3),
        less(e2, o2),
        less(e1, o1),
        less(e0, o0),
    ]
    .map(|own| own.map(|own| own.wrapping_shr(down)))
}

/// Columns for rows.
#[inline]
fn turned(own: &[Eight; 8]) -> [Eight; 8] {
    let mut to = [[0; 8]; 8];
    for (row, x) in own.iter().zip(0..usize::MAX) {
        for (to, own) in to.iter_mut().zip(row) {
            if let Some(to) = to.get_mut(x) {
                *to = *own;
            }
        }
    }
    to
}

/// What is added so that a value of 0 is in the middle, and what is cut off then is to the nearest.
fn more(bits: u32) -> i32 {
    let half = 1i32.wrapping_shl(shift(bits).wrapping_sub(1));
    1i32.wrapping_shl(SECOND.wrapping_add(VALUES).wrapping_sub(1)).wrapping_add(half)
}

fn shift(bits: u32) -> u32 {
    SECOND.wrapping_add(VALUES).wrapping_sub(bits)
}

#[inline]
fn kept(own: i32, bits: u32) -> u16 {
    u16::try_from(own.clamp(0, 1i32.wrapping_shl(bits).wrapping_sub(1))).unwrap_or(0)
}

/// The samples of a block, line after line: of numbers in eighths, a column after the other.
#[inline]
#[must_use]
pub fn samples(own: &[i32; 64], bits: u32) -> [[u16; 8]; 8] {
    let mut lines = [[0; 8]; 8];
    for (to, own) in lines.iter_mut().zip(own.as_chunks::<8>().0) {
        *to = *own;
    }
    // (Of columns the first of each comes first: so across, and then down.)
    let across = pass(&lines, 1i32.wrapping_shl(FIRST.wrapping_sub(1)), FIRST);
    let down = pass(&turned(&across), more(bits), shift(bits));
    down.map(|line| line.map(|own| kept(own, bits)))
}

/// The same where only the first number is not 0.
#[inline]
#[must_use]
pub fn flat(own: &[i32; 64], bits: u32) -> [[u16; 8]; 8] {
    let [own, ..] = own;
    let [_, _, _, w4, ..] = W;
    let half = 1i32.wrapping_shl(FIRST.wrapping_sub(1));
    let own = own.wrapping_mul(w4).wrapping_add(half).wrapping_shr(FIRST);
    let own = own.wrapping_mul(w4).wrapping_add(more(bits)).wrapping_shr(shift(bits));
    [[kept(own, bits); 8]; 8]
}

/// The samples of a block whose lines are of two fields (SMPTE 314M's 2-4-8): the first four numbers down are of the sums of each two lines, the
/// others of their differences.
#[must_use]
pub fn fields(own: &[i32; 64], bits: u32) -> [[u16; 8]; 8] {
    let mut lines = [[0; 8]; 8];
    for (to, own) in lines.iter_mut().zip(own.as_chunks::<8>().0) {
        *to = *own;
    }
    let across = pass(&lines, 1i32.wrapping_shl(FIRST.wrapping_sub(1)), FIRST);
    let [s0, s1, s2, s3, d0, d1, d2, d3] = turned(&across);
    // (Half as many lines have every other wave of eight, as far as the middle.)
    let half = |own: [Eight; 4]| {
        let [a, b, c, d] = own;
        let not = [0; 8];
        let [a, b, c, d, ..] = pass(&[a, not, b, not, c, not, d, not], 0, 0);
        [a, b, c, d]
    };
    let mut to = [[0; 8]; 8];
    let sums = half([s0, s1, s2, s3]);
    let lines = to.as_chunks_mut::<2>().0.iter_mut().zip(sums).zip(half([d0, d1, d2, d3]));
    for (([upper, lower], sum), change) in lines {
        let own = |own: Eight| {
            own.map(|own| kept(own.wrapping_add(more(bits)).wrapping_shr(shift(bits)), bits))
        };
        *upper = own(add(&sum, &change));
        *lower = own(less(&sum, &change));
    }
    to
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
                    let eighths: [i32; 64] =
                        std::array::from_fn(|at| (numbers[at % 8 * 8 + at / 8] * 8.0) as i32);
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
            let mut own = [0i32; 64];
            for own in &mut own {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                *own = (state >> 21).cast_signed() - 1024;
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
