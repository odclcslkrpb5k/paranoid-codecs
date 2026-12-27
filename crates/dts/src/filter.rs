//! From bands to sound (C.3.6), in whole numbers and rounded where decoders round: sound without loss is what this lacks, so that
//! it has to be the same to the last bit.

use crate::numbers::{EVEN, EXACT_WINDOW, ODD, TURN_ALL, TURN_EVEN, TURN_ODD, WINDOW};
use crate::vectors::LOW_WINDOW;
use crate::wide::{SLOW_WINDOW, WIDE_ALL, WIDE_EVEN, WIDE_ODD, WIDE_WINDOW};

/// Bands of a channel, and samples that one number of each band makes.
pub(crate) const BANDS: usize = 32;
/// The same for sound of twice as many samples a second.
pub(crate) const WIDE: usize = 64;
/// Samples of the low channel that a stored one makes (`LFF` 2).
pub(crate) const LOW_STEP: usize = 64;
/// Stored samples of the low channel that a sample needs then.
pub(crate) const LOW_PAST: usize = 8;
/// The same if there are half as many of them (`LFF` 1): each makes twice as many samples, out of half as many.
pub(crate) const SLOW_STEP: usize = 2 * LOW_STEP;
/// Half of [`BANDS`], and half of that: the sums are made out of those of half as many.
const HALF: usize = 16;
const QUARTER: usize = 8;
/// Rows of numbers that the window needs: every second of 16.
const ROWS: usize = 16;
/// Of how many bits after the point numbers of the tables are, those of the window excepted.
const POINT: u32 = 23;
/// Of how many those of the window are.
const WINDOW_POINT: u32 = 21;
/// The same of the window for [`WIDE`].
const WIDE_POINT: u32 = 20;
/// The greatest number of 24 bits. All that comes out of a step is kept within them.
const MOST: i32 = 0x7F_FFFF;
/// How large all numbers of a time may be together for sums of them to stay within 24 bits; if they are larger, they are made less first.
const LOUD: u32 = 0x40_0000;

/// What fits into 24 bits.
#[inline]
pub(crate) fn fit(own: i32) -> i32 {
    own.clamp(!MOST, MOST)
}

/// A product or a sum of some, rounded, without the bits after the point.
#[inline]
pub(crate) fn round(own: i64, point: u32) -> i32 {
    let half = 1i64.wrapping_shl(point).wrapping_shr(1);
    let own = own.wrapping_add(half).wrapping_shr(point);
    // (What is too large for 32 bits is cut, as decoders do: only streams that nobody makes have it.)
    let [a, b, c, d, ..] = own.to_le_bytes();
    i32::from_le_bytes([a, b, c, d])
}

#[inline]
pub(crate) fn times(one: i32, two: i32, point: u32) -> i32 {
    round(i64::from(one).wrapping_mul(two.into()), point)
}

/// Splits numbers into those that sums of the even kind need, and those for the odd kind.
fn split<const N: usize, const H: usize>(from: &[i32; N]) -> ([i32; H], [i32; H]) {
    let (mut even, mut odd) = ([0; H], [0; H]);
    let mut last = 0i32;
    for ((even, odd), own) in even.iter_mut().zip(&mut odd).zip(from.as_chunks::<2>().0) {
        let [one, two] = *own;
        *even = fit(one.wrapping_add(two));
        *odd = fit(last.wrapping_add(one));
        last = two;
    }
    (even, odd)
}

/// The same for numbers that are of the odd kind already.
fn split_odd<const N: usize, const H: usize>(from: &[i32; N]) -> ([i32; H], [i32; H]) {
    let (mut even, mut odd) = ([0; H], [0; H]);
    let mut last = 0i32;
    for ((even, odd), own) in even.iter_mut().zip(&mut odd).zip(from.as_chunks::<2>().0) {
        let [one, two] = *own;
        *even = fit(one);
        *odd = fit(last.wrapping_add(two));
        last = two;
    }
    (even, odd)
}

fn sums(from: &[i32; QUARTER], table: &[[i32; QUARTER]; QUARTER]) -> [i32; QUARTER] {
    std::array::from_fn(|at| {
        let row = table.get(at).copied().unwrap_or_default();
        let sum = row.iter().zip(from).fold(0i64, |sum, (one, two)| {
            sum.wrapping_add(i64::from(*one).wrapping_mul((*two).into()))
        });
        fit(round(sum, POINT))
    })
}

/// Puts two halves together: sums of both forwards, and what the first is more than the second backwards.
fn join<const H: usize, const N: usize>(one: &[i32; H], two: &[i32; H]) -> [i32; N] {
    let mut to = [0; N];
    let (first, second) = to.split_at_mut(H);
    let both = one.iter().zip(two);
    for ((to, back), (one, two)) in first.iter_mut().zip(second.iter_mut().rev()).zip(both) {
        *to = one.wrapping_add(*two);
        *back = one.wrapping_sub(*two);
    }
    to
}

fn turn<const N: usize>(from: [i32; N], table: &[i32; N]) -> [i32; N] {
    let mut to = from;
    for (to, by) in to.iter_mut().zip(table) {
        *to = times(*to, *by, POINT);
    }
    to
}

/// Sums of 16 bands of the even kind.
fn even(from: &[i32; HALF]) -> [i32; HALF] {
    let (one, two): ([i32; QUARTER], [i32; QUARTER]) = split(from);
    turn(join(&sums(&one, &EVEN), &sums(&two, &ODD)), &TURN_EVEN).map(fit)
}

/// The same for the odd kind.
fn odd(from: &[i32; HALF]) -> [i32; HALF] {
    let (one, two): ([i32; QUARTER], [i32; QUARTER]) = split_odd(from);
    join(&sums(&one, &ODD), &turn(sums(&two, &ODD), &TURN_ODD)).map(fit)
}

/// Makes numbers less if all of them together are so large that sums would not fit, and says by how many bits.
fn quieter<const N: usize>(from: &[i32; N]) -> ([i32; N], u32) {
    let all = from.iter().fold(0u32, |all, own| all.wrapping_add(own.unsigned_abs()));
    let less = if all > LOUD { 2 } else { 0 };
    (from.map(|own| own.wrapping_add(less).wrapping_shr(less.unsigned_abs())), less.unsigned_abs())
}

/// Makes sums as loud as they were, and puts their ends together: what the first are more than the last, and then both.
fn ends<const N: usize, const H: usize>(all: [i32; N], less: u32) -> [i32; N] {
    let all = all.map(|own| fit(own.wrapping_shl(less)));
    let mut to = [0; N];
    let (first, second) = to.split_at_mut(H);
    let ends = all.iter().zip(all.iter().rev());
    for ((first, second), (one, two)) in first.iter_mut().zip(second).zip(ends) {
        *first = fit(one.wrapping_sub(*two));
        *second = fit(one.wrapping_add(*two));
    }
    to
}

/// Sums of all bands: the numbers that the window is laid on.
fn waves(from: &[i32; BANDS]) -> [i32; BANDS] {
    let (from, less) = quieter(from);
    let (one, two): ([i32; HALF], [i32; HALF]) = split(&from);
    ends::<BANDS, HALF>(turn(join(&even(&one), &odd(&two)), &TURN_ALL), less)
}

/// The same for [`WIDE`].
fn wide_waves(from: &[i32; WIDE]) -> [i32; WIDE] {
    let (from, less) = quieter(from);
    let (one, two): ([i32; BANDS], [i32; BANDS]) = split(&from);
    let (a, b): ([i32; HALF], [i32; HALF]) = split(&one);
    let (c, d): ([i32; HALF], [i32; HALF]) = split_odd(&two);
    let one: [i32; BANDS] = turn(join(&even(&a), &odd(&b)), &WIDE_EVEN).map(fit);
    let two: [i32; BANDS] = join(&odd(&c), &turn(odd(&d), &WIDE_ODD)).map(fit);
    ends::<WIDE, BANDS>(turn(join(&one, &two), &WIDE_ALL), less)
}

/// What a channel keeps from one time to the next.
#[derive(Clone, Debug)]
pub(crate) struct Filter {
    /// Sums of the last times, and which of them is the newest: those before it follow, and then begin again. Only the wide filter has more
    /// than 32 of them.
    rows: [[i32; WIDE]; ROWS],
    newest: usize,
    /// What the last time has for the samples of the next.
    rest: [i32; WIDE],
}

impl Filter {
    pub(crate) const fn new() -> Self {
        Self { rows: [[0; WIDE]; ROWS], newest: 0, rest: [0; WIDE] }
    }

    /// The 32 samples that the numbers of all bands for a time make.
    pub(crate) fn sound(&mut self, bands: &[i32; BANDS], is_exact: bool) -> [i32; BANDS] {
        let window = if is_exact { &EXACT_WINDOW } else { &WINDOW };
        self.lay::<BANDS, HALF>(&waves(bands), window, WINDOW_POINT)
    }

    /// The 64 samples that 64 bands make.
    pub(crate) fn wide(&mut self, bands: &[i32; WIDE]) -> [i32; WIDE] {
        self.lay::<WIDE, BANDS>(&wide_waves(bands), &WIDE_WINDOW, WIDE_POINT)
    }

    /// Lays the window on the sums of this time and of those before it. `H` is half of `N`.
    fn lay<const N: usize, const H: usize>(
        &mut self,
        waves: &[i32; N],
        window: &[i32],
        point: u32,
    ) -> [i32; N] {
        if let Some(to) = self.rows.get_mut(self.newest & 15) {
            for (to, own) in to.iter_mut().zip(waves) {
                *to = *own;
            }
        }
        let mut sums = [[0i64; H]; 4];
        for (sum, rest) in sums.iter_mut().zip(self.rest.as_chunks::<H>().0) {
            for (to, own) in sum.iter_mut().zip(rest).take(H) {
                *to = i64::from(*own).wrapping_shl(point);
            }
        }
        let places = (0..ROWS).step_by(2).map(|own| own.wrapping_add(self.newest));
        for (parts, at) in window.as_chunks::<H>().0.as_chunks::<4>().0.iter().zip(places) {
            let Some(row) = self.rows.get(at & 15) else { continue };
            let [row, more, ..] = row.as_chunks::<H>().0 else { continue };
            let (mut back, mut back_more) = (*row, *more);
            back.reverse();
            back_more.reverse();
            let from: [&[i32; H]; 4] = [row, &back, more, &back_more];
            for ((sum, part), from) in sums.iter_mut().zip(parts).zip(from) {
                for ((to, by), own) in sum.iter_mut().zip(part).zip(from) {
                    *to = to.wrapping_add(i64::from(*by).wrapping_mul((*own).into()));
                }
            }
        }
        self.newest = self.newest.wrapping_sub(1) & 15;
        let mut to = [0; N];
        let [one, two, three, four] = sums;
        for (to, own) in to.iter_mut().zip(one.iter().chain(&two)) {
            *to = fit(round(*own, point));
        }
        for (to, own) in self.rest.iter_mut().zip(three.iter().chain(&four)) {
            *to = round(*own, point);
        }
        to
    }
}

/// How much a sample of the low channel has of the one that is nearer to it, and of the other, times 2^23, if there are to be twice as
/// many: 1/4 and 3/4, as nearly as decoders have them.
const LOW_SHARES: [i32; 2] = [2_097_471, 6_291_137];

/// Two samples of the low channel for one, where there are twice as many a second.
pub(crate) fn low_wide(own: i32, last: &mut i32) -> [i32; 2] {
    let [less, more] = LOW_SHARES.map(i64::from);
    let (now, before) = (i64::from(own), i64::from(*last));
    *last = own;
    let sum = |one: i64, two: i64| {
        let own = one.wrapping_mul(now).wrapping_add(two.wrapping_mul(before));
        fit(round(own, POINT))
    };
    [sum(less, more), sum(more, less)]
}

/// The samples of the low channel that the newest of the stored ones makes, with those before it. (The last of `from` is the newest.) `N` is
/// how many: [`LOW_STEP`] or [`SLOW_STEP`].
pub(crate) fn low<const N: usize>(from: &[i32; LOW_PAST]) -> [i32; N] {
    let window = if N == SLOW_STEP { &SLOW_WINDOW } else { &LOW_WINDOW };
    std::array::from_fn(|at| {
        let window = window.iter().skip(at).step_by(N.max(1));
        let sum = window.zip(from.iter().rev()).fold(0i64, |sum, (one, two)| {
            sum.wrapping_add(i64::from(*one).wrapping_mul((*two).into()))
        });
        fit(round(sum, POINT))
    })
}
