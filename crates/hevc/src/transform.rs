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

/// Each of 32 waves at 32 places (`transMatrix`, 8-318 to 8-321).
const WAVES: [[i8; 32]; 32] = waves();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn waves() -> [[i8; 32]; 32] {
    let mut all = [[0; 32]; 32];
    let mut wave = 0;
    while wave < 32 {
        let mut place = 0;
        while place < 32 {
            // Of 128 parts of a turn; the second half is as the first from its end, and the second quarter as the first, less.
            let turn = wave * (2 * place + 1) % 128;
            let turn = if turn > 64 { 128 - turn } else { turn };
            all[wave][place] = if turn > 32 { -COSINES[64 - turn] } else { COSINES[turn] };
            place += 1;
        }
        wave += 1;
    }
    all
}

/// Waves for light in squares of four (8-316).
const SMALL: [[i8; 4]; 4] =
    [[29, 55, 74, 84], [74, 74, 0, -74], [84, -29, -74, 55], [55, -84, 74, -29]];

/// Values between are so large at most.
const MOST_BETWEEN: i32 = 32_767;

/// One wave after the other is added to a line of `side` sums.
#[inline]
fn add(sums: &mut [i32; 32], side: usize, much: i32, wave: usize, small: bool) {
    if small {
        for (sum, &own) in sums.iter_mut().zip(&at(&SMALL, wave)) {
            *sum = sum.wrapping_add(much.wrapping_mul(own.into()));
        }
        return;
    }
    let apart = 32usize.checked_div(side).unwrap_or(1);
    let Some(row) = WAVES.get(wave.wrapping_mul(apart)) else { return };
    // (As long as is known here, so that it is done some at a time.)
    match side {
        4 => add_some::<4>(sums, row, much),
        8 => add_some::<8>(sums, row, much),
        16 => add_some::<16>(sums, row, much),
        _ => add_some::<32>(sums, row, much),
    }
}

#[inline]
fn add_some<const N: usize>(sums: &mut [i32; 32], row: &[i8; 32], much: i32) {
    if let (Some(sums), Some(row)) = (sums.first_chunk_mut::<N>(), row.first_chunk::<N>()) {
        for (sum, &own) in sums.iter_mut().zip(row) {
            *sum = sum.wrapping_add(much.wrapping_mul(own.into()));
        }
    }
}

/// The transform of a square of `side`: what is in it is no further than `far` across and down. `shift` is of its end.
pub(crate) fn transform(
    block: &mut Block,
    side: usize,
    (far_x, far_y): (usize, usize),
    shift: u32,
    small: bool,
) {
    // Down, for each column that has something: its samples are kept as a row, which the second step then reads across.
    let mut turned = [[0i32; 32]; 32];
    let (cols, rows) = (far_x.min(31).wrapping_add(1), far_y.min(31).wrapping_add(1));
    for (wave, row) in (0..rows).zip(block.chunks_exact(side)) {
        for (sums, &much) in turned.iter_mut().zip(row).take(cols) {
            if much != 0 {
                add(sums, side, much, wave, small);
            }
        }
    }
    for sums in turned.iter_mut().take(cols) {
        for sum in sums.iter_mut().take(side) {
            *sum = sum
                .wrapping_add(64)
                .wrapping_shr(7)
                .clamp(MOST_BETWEEN.wrapping_neg().wrapping_sub(1), MOST_BETWEEN);
        }
    }
    let half = 1i32.wrapping_shl(shift.wrapping_sub(1));
    for (y, row) in (0..side).zip(block.chunks_exact_mut(side)) {
        let mut sums = [0i32; 32];
        for (wave, column) in (0..cols).zip(turned.iter()) {
            let much = at(column, y);
            if much != 0 {
                add(&mut sums, side, much, wave, small);
            }
        }
        for (slot, sum) in row.iter_mut().zip(sums) {
            *slot = sum.wrapping_add(half).wrapping_shr(shift);
        }
    }
}
