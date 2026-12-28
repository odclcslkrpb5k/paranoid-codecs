//! Against the formula itself, in numbers with a point: a whole-number transform may be off by one here and there, and not to one side.
#![expect(
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    reason = "a test: small numbers, where a failure is a test failure"
)]

use paranoid_dct::{add, flat, put, samples};
use std::f64::consts::{FRAC_1_SQRT_2, PI};

/// What a block stands for (ITU-T H.262, annex A): the numbers are of a column after the other, and the samples of a row.
fn exact(block: &[i16; 64]) -> [f64; 64] {
    let part = |at: usize, wave: usize| {
        let size = if wave == 0 { FRAC_1_SQRT_2 } else { 1.0 };
        size * ((2 * at + 1) as f64 * wave as f64 * PI / 16.0).cos() / 2.0
    };
    std::array::from_fn(|at| {
        let all = block.iter().enumerate().filter(|own| *own.1 != 0);
        all.map(|(wave, own)| f64::from(*own) * part(at % 8, wave / 8) * part(at / 8, wave % 8))
            .sum()
    })
}

/// A block of a few numbers, by lot, small enough for its samples to fit 8 bits and a sign.
fn drawn(own: &mut u64) -> [i16; 64] {
    let mut next = |below: u64| {
        *own ^= *own << 13;
        *own ^= *own >> 7;
        *own ^= *own << 17;
        *own % below
    };
    let mut block = [0; 64];
    for _ in 0..=next(10) {
        block[next(64) as usize] = next(400) as i16 - 200;
    }
    block
}

#[test]
fn as_the_formula_has_it() {
    let mut lot = 0x9E37_79B9_7F4A_7C15;
    let (mut errors, mut leaning) = (0u32, 0.0);
    for _ in 0..2000 {
        let block = drawn(&mut lot);
        let own = samples(&block);
        // (What is put in a plane is cut to 8 bits; added to grey it is all seen.)
        let mut plane = [128; 64];
        add(&own, &mut plane, 8);
        for (sample, exact) in plane.iter().zip(exact(&block)) {
            let wanted = (exact + 128.0).clamp(0.0, 255.0);
            let off = f64::from(*sample) - wanted;
            assert!(off.abs() < 1.2, "{sample} {wanted} {block:?}");
            errors += u32::from(off.abs() > 0.6);
            leaning += off;
        }
    }
    assert!(errors < 128_000 / 100, "{errors}");
    assert!((leaning / 128_000.0f64).abs() < 0.02, "{leaning}");
}

#[test]
fn a_block_of_one_number_is_flat() {
    for first in -2048..2048 {
        let mut block = [0; 64];
        block[0] = first;
        assert_eq!(flat(first), samples(&block), "{first}");
    }
}

/// Lines go where they should, and nowhere else.
#[test]
fn samples_are_cut_off_where_they_are_put() {
    let mut plane = [7; 10 * 8];
    put(&flat(4000), &mut plane, 10);
    assert!(plane.chunks(10).all(|own| own == [255, 255, 255, 255, 255, 255, 255, 255, 7, 7]));
    add(&flat(-80), &mut plane, 10);
    assert!(plane.chunks(10).all(|own| own[..8] == [245; 8] && own[8..] == [7; 2]));
    put(&flat(-80), &mut plane, 10);
    assert!(plane.chunks(10).all(|own| own[..8] == [0; 8] && own[8..] == [7; 2]));
}
