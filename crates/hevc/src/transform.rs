//! From how much there is of each wave to samples (§8.6.4).

use crate::at;

/// The most samples of a square.
pub(crate) const MOST: usize = 1024;
/// How much there is of each wave, or by how much each sample is off, a row after the other.
pub(crate) type Block = [i32; MOST];

/// The slowest waves' first samples: 64 times the root of two times the cosine of so many 64ths of half a turn, as the
/// standard rounds them (the first column of `transMatrix`, 8-319).
const COSINES: [i8; 33] = [
    64, 90, 90, 90, 89, 88, 87, 85, 83, 82, 80, 78, 75, 73, 70, 67, 64, 61, 57, 54, 50, 46, 43, 38,
    36, 31, 25, 22, 18, 13, 9, 4, 0,
];

/// Each of 32 waves at the first 16 of 32 places (`transMatrix`, 8-318 to 8-321): at the others it is the same from the end, or
/// for every other wave less than none by as much.
const WAVES: [[i16; 16]; 32] = waves();

#[expect(
    clippy::as_conversions,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn waves() -> [[i16; 16]; 32] {
    let mut all = [[0; 16]; 32];
    let mut wave = 0;
    while wave < 32 {
        let mut place = 0;
        while place < 16 {
            // Of 128 parts of a turn; the second half is as the first from its end, and the second quarter as the first, less.
            let turn = wave * (2 * place + 1) % 128;
            let turn = if turn > 64 { 128 - turn } else { turn };
            all[wave][place] =
                if turn > 32 { -(COSINES[64 - turn] as i16) } else { COSINES[turn] as i16 };
            place += 1;
        }
        wave += 1;
    }
    all
}

/// Waves for light in squares of four (8-316).
const SMALL: [[i16; 4]; 4] =
    [[29, 55, 74, 84], [74, 74, 0, -74], [84, -29, -74, 55], [55, -84, 74, -29]];

/// What is cut off after the first step.
const FIRST: u32 = 7;

/// The nearest there is of 16 bits, which all values are held to.
fn short(v: i32) -> i16 {
    i16::try_from(v.clamp(i16::MIN.into(), i16::MAX.into())).unwrap_or(0)
}

/// A sum with `bits` cut off.
fn cut(v: i32, bits: u32) -> i32 {
    v.wrapping_add(1i32.wrapping_shl(bits.wrapping_sub(1))).wrapping_shr(bits)
}

/// The transform of a square of `side`: `waves` says how much there is of each, no further than `far` across and down; `block` is what comes
/// of it. `shift` is of its end.
pub(crate) fn transform(
    waves: &[i16; MOST],
    block: &mut Block,
    side: usize,
    (far_x, far_y): (usize, usize),
    shift: u32,
    small: bool,
) {
    if small {
        return smallest(waves, block, shift);
    }
    if (far_x, far_y) == (0, 0) {
        // (The slowest wave is the same everywhere.)
        let first = short(cut(times(waves[0], 64), FIRST));
        let level = cut(times(first, 64), shift);
        block.iter_mut().take(side.wrapping_mul(side)).for_each(|slot| *slot = level);
        return;
    }
    // (As long as is known when it is built, so that it is done some at a time.)
    match side {
        4 => both::<4, 2>(waves, block, (far_x, far_y), shift),
        8 => both::<8, 4>(waves, block, (far_x, far_y), shift),
        16 => both::<16, 8>(waves, block, (far_x, far_y), shift),
        _ => both::<32, 16>(waves, block, (far_x, far_y), shift),
    }
}

/// Light in a square of four that is predicted from its own picture has waves of its own (8.6.4.2, `trType` 1).
fn smallest(waves: &[i16; MOST], block: &mut Block, shift: u32) {
    let line = |own: [i16; 4], bits: u32| {
        let mut sums = [0i32; 4];
        for (much, wave) in own.iter().zip(&SMALL) {
            for (sum, v) in sums.iter_mut().zip(wave) {
                *sum = sum.wrapping_add(times(*much, *v));
            }
        }
        sums.map(|sum| cut(sum, bits))
    };
    let mut between = [[0i16; 4]; 4];
    for x in 0..4 {
        let own = [0usize, 4, 8, 12].map(|row| at(waves, row.wrapping_add(x)));
        for (row, own) in between.iter_mut().zip(line(own, FIRST)) {
            if let Some(slot) = row.get_mut(x) {
                *slot = short(own);
            }
        }
    }
    for (row, own) in block.as_chunks_mut::<4>().0.iter_mut().zip(between) {
        *row = line(own, shift);
    }
}

/// [`transform`] of a square of `N`, twice `H`: down, for each column that has something, and then across.
///
/// Most squares have few numbers that are not 0, so that what is gained by leaving out the others is more than what could be by sharing sums
/// between lines, or by making some lines at once.
fn both<const N: usize, const H: usize>(
    waves: &[i16; MOST],
    block: &mut Block,
    (far_x, far_y): (usize, usize),
    shift: u32,
) {
    let mut between = [[0i16; N]; N];
    let far = (far_x.min(N.wrapping_sub(1)), far_y.min(N.wrapping_sub(1)));
    for x in 0..=far.0 {
        let sums = line::<N, H>(|y| at(waves, y.wrapping_mul(N).wrapping_add(x)), far.1, FIRST);
        for (row, sum) in between.iter_mut().zip(sums) {
            if let Some(slot) = row.get_mut(x) {
                *slot = short(sum);
            }
        }
    }
    for (row, own) in block.as_chunks_mut::<N>().0.iter_mut().zip(&between) {
        *row = line::<N, H>(|x| at(own, x), far.0, shift);
    }
}

/// A line of `N` samples, twice `H`, with `shift` cut off: `own` is how much there is of each wave up to number `far`.
#[inline]
fn line<const N: usize, const H: usize>(
    own: impl Fn(usize) -> i16,
    far: usize,
    shift: u32,
) -> [i32; N] {
    // (Those that are the same from the end, and the others: each kind apart, so that a compiler makes some samples at a time.)
    let even = some::<H>(&own, 0, far);
    let odd = some::<H>(&own, 1, far);
    let half = 1i32.wrapping_shl(shift.wrapping_sub(1));
    let mut to = [0i32; N];
    let (first, last) = to.split_at_mut_checked(H).unwrap_or_default();
    for (to, (even, odd)) in first.iter_mut().zip(even.iter().zip(&odd)) {
        *to = even.wrapping_add(*odd).wrapping_add(half).wrapping_shr(shift);
    }
    for (to, (even, odd)) in last.iter_mut().rev().zip(even.iter().zip(&odd)) {
        *to = even.wrapping_sub(*odd).wrapping_add(half).wrapping_shr(shift);
    }
    to
}

/// So many samples of a wave are added at a time.
const LANES: usize = 8;

/// The sums of every other wave from this one on, at the first `H` samples of a line of twice as many.
#[inline]
fn some<const H: usize>(own: &impl Fn(usize) -> i16, first: usize, far: usize) -> [i32; H] {
    let mut sums = [0i32; H];
    let apart = 16usize.checked_div(H).unwrap_or(1);
    let mut number = first;
    while number <= far {
        let much = own(number);
        let wave = WAVES.get(number.wrapping_mul(apart));
        number = number.wrapping_add(2);
        let Some(wave) = wave.filter(|_| much != 0) else { continue };
        if H < LANES {
            for (sum, &wave) in sums.iter_mut().zip(wave) {
                *sum = sum.wrapping_add(times(wave, much));
            }
        } else {
            add(&mut sums, wave, much);
        }
    }
    sums
}

/// Adds so much of a wave to sums.
#[inline(never)] // (In the loop round it a compiler keeps each sum apart, and does one after the other.)
fn add(sums: &mut [i32], wave: &[i16; 16], much: i16) {
    for (sums, wave) in sums.as_chunks_mut::<LANES>().0.iter_mut().zip(wave.as_chunks().0) {
        let wave: &[i16; LANES] = wave;
        for (sum, &wave) in sums.iter_mut().zip(wave) {
            *sum = sum.wrapping_add(times(wave, much));
        }
    }
}

#[inline]
fn times(a: i16, b: i16) -> i32 {
    i32::from(a).wrapping_mul(b.into())
}
