//! The work meter against the clock (docs/plan.md §3), in a release build (the gate runs this file with `--release`). None may take more than 4 nanoseconds a
//! unit, neither when it is looked at nor when its picture is made.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: made inputs, a clock, and a printed table"
)]

mod made;

use made::film;
use paranoid_lossless::{Limits, ffv1, huffyuv};
use std::sync::atomic::AtomicBool;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// Each is done so many times at once: the clock is not finer than some milliseconds.
const TIMES: usize = 8;

/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long a unit takes: `own` is done some times, and says how many units it was.
fn each(mut own: impl FnMut() -> u64) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..3 {
        let start = on_processor();
        let mut units = 0;
        for _ in 0..TIMES {
            units += own();
        }
        best = best.min((on_processor() - start) / units.max(1) as f64);
    }
    best
}

fn noise(count: usize) -> Vec<u8> {
    let mut now = 0x1234_5678_9ABC_DEF1u64;
    let mut next = || {
        now ^= now << 13;
        now ^= now >> 7;
        now ^= now << 17;
        now.to_le_bytes()[3]
    };
    (0..count).map(|_| next()).collect()
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let go = AtomicBool::new(false);
    let mut worst: f64 = 0.0;
    let mut say = |name: &str, what: &str, own: f64| {
        eprintln!("{own:5.2} ns a unit: {name}, {what}");
        worst = worst.max(own);
    };
    for (kind, size, how) in [
        ("yuv422p", "400x300", "-c:v huffyuv -pred median"),
        ("bgra", "400x300", "-c:v huffyuv -pred plane"),
        ("yuv444p16", "400x300", "-c:v ffvhuff -pred median"),
        ("yuv420p", "400x300", "-c:v ffvhuff -context 1"),
        ("yuv420p", "8x4", "-c:v ffvhuff -context 1"),
    ] {
        let made = film(kind, size, how);
        let decoder = huffyuv::Decoder::new(Limits::default(), &made.setup).unwrap();
        let long = made.samples[0].len();
        // (Of tables that are in the picture only as much is noise as comes after them.)
        let head = if how.contains("context") { long / 4 } else { 0 };
        let some = [&made.samples[0][..head], &noise(long * 2)].concat();
        for (what, own) in [("as made", made.samples[0].clone()), ("noise", some)] {
            let one = each(|| {
                (0..if size == "8x4" { 200 } else { 1 })
                    .map(|_| decoder.picture(&own, &go).map_or(1, |own| own.work))
                    .sum()
            });
            say(&format!("{kind} {size} {how}"), what, one);
        }
    }
    for (kind, size, how) in [
        ("yuv420p", "64x300", "-level 1 -coder 0"),
        ("yuv420p", "64x300", "-level 1 -coder 1"),
        ("yuv422p", "64x300", "-level 3 -coder 0 -slices 4 -slicecrc 1"),
        ("bgra", "64x300", "-level 3 -coder 0 -context 1 -slices 4 -slicecrc 0"),
        ("yuv422p", "64x300", "-level 3 -coder 1 -slices 4 -slicecrc 1"),
        ("yuv444p16", "64x300", "-level 3 -coder 1 -context 1 -slices 4 -slicecrc 0"),
        ("gbrap16", "64x300", "-level 3 -coder 1 -slices 4 -slicecrc 0"),
        ("yuv420p", "64x36", "-level 3 -coder 1 -context 1 -slices 16 -slicecrc 0"),
        ("yuv420p", "64x36", "-level 3 -coder 0 -context 1 -slices 16 -slicecrc 0"),
    ] {
        let made = film(kind, size, &format!("-c:v ffv1 -g 9 {how}"));
        // The second goes on from the first: what the contexts know is copied.
        let mut spoilt = made.samples.clone();
        for (own, fill) in [(1, 0xFF), (2, 0)] {
            let own = &mut spoilt[own];
            let long = own.len();
            // (The first bits say what it is, and the last ones how long its last slice is.)
            let to = &mut own[60.min(long / 2)..long - 8];
            let some = noise(to.len());
            for (to, some) in to.iter_mut().zip(some) {
                *to = if fill == 0 { some } else { 0xFF };
            }
        }
        for (what, samples) in [("as made", &made.samples), ("other bits", &spoilt)] {
            let begin = || {
                let setup = Some(&made.setup[..]).filter(|own| !own.is_empty());
                ffv1::Run::new(Limits::default(), made.size, setup).unwrap()
            };
            let look = each(|| {
                let mut units = 0;
                for _ in 0..200 {
                    let mut run = begin();
                    for own in samples {
                        run.push(own).unwrap();
                        units += run.spent();
                    }
                }
                units
            });
            say(&format!("{kind} {size} {how}, a look"), what, look);
            let mut run = begin();
            for own in samples {
                assert!(run.push(own).unwrap().shows);
            }
            for at in 0..3 {
                let one = each(|| {
                    // (Only its own work: the ones before are held.)
                    let mut units = 0;
                    for _ in 0..4 {
                        run.let_go(0);
                        let _own = run.picture(at, |at| &samples[at][..], &go).unwrap();
                        units += run.spent();
                    }
                    units
                });
                say(&format!("{kind} {size} {how}, picture {at}"), what, one);
            }
        }
    }
    assert!(worst < MOST, "{worst} nanoseconds a unit");
}
