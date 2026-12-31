//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
mod made;

use clock::Clock;
use made::{Kind, film};
use paranoid_vp6::{Limits, Run, Shape};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Films by lot: of small and large squares, with numbers of all three kinds of storing; and what breaks off.
fn films() -> Vec<(String, Vec<Vec<u8>>)> {
    let mut all = Vec::new();
    for version in [6, 8] {
        for (is_simple, is_apart) in [(false, false), (false, true), (true, false)] {
            for (squares, long) in
                [((1, 1), 400), ((20, 15), 30), ((20, 15), 60_000), ((20, 15), 6_000)]
            {
                for seed in 0..3 {
                    let kind = Kind {
                        version,
                        is_simple,
                        is_apart,
                        has_fields: seed == 2,
                        squares,
                        fine: 40,
                        long,
                    };
                    let count = if squares.0 == 1 { 400 } else { 5 };
                    all.push((format!("{kind:?} {seed}"), film(seed, kind, count, 1000)));
                }
            }
        }
    }
    all
}

/// All of a film: its units of work.
fn read(samples: &[Vec<u8>]) -> u64 {
    let mut run = Run::new(Limits::default(), Shape::default());
    let go = AtomicBool::new(false);
    let mut units = 0;
    for sample in samples {
        let _said = std::hint::black_box(run.push(sample));
        units += run.spent();
    }
    for at in 0..samples.len() {
        let _own = std::hint::black_box(run.picture(at, |at| &samples[at], &go));

        units += run.spent();
    }
    units
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    for (name, samples) in films() {
        timed(&name, &|| read(&samples));
    }
}

/// Fails if each unit of work takes too long.
fn timed(name: &str, one: &dyn Fn() -> u64) {
    /// So many units take some 10 ms: the time a thread has had is not told more finely.
    const ENOUGH: u64 = 1 << 22;
    let (mut best, mut units) = (f64::MAX, 0);
    // What is too dear is timed again after a while: the machine may have been busy with something else.
    for round in 0..6 {
        if round > 0 {
            if best / units as f64 <= 4.0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(400));
        }
        for _ in 0..3 {
            units = one();
            let times = (ENOUGH / units).max(1);
            let start = Clock::now();
            for _ in 0..times {
                units = one();
            }
            best = best.min(start.elapsed().as_nanos() as f64 / times as f64);
        }
    }
    let ns = best / units as f64;
    eprintln!("{name:80} {units:>12} units {ns:>8.3} ns/unit");
    assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
}
