//! The work meter against the clock (docs/plan.md §3): pictures with few waves and with all, small numbers and large, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../src/made.rs"]
mod made;

use made::{How, Lot, frame, sample};
use paranoid_apv::{Decoder, Limits};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// A frame by lot, of these waves.
fn made(lot: u32, how: How) -> Vec<u8> {
    sample(&[(1, 1, &frame(&mut Lot(lot), how))])
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let plain = How {
        size: (640, 368),
        kind: 2,
        depth: 10,
        tile: (16, 8),
        has_matrix: false,
        is_told_twice: false,
        tail: 0,
        waves: (6, 30),
    };
    let all = [
        ("plain", made(1, plain)),
        ("grey, nothing", made(2, How { kind: 0, waves: (0, 1), ..plain })),
        ("all waves, ones", made(3, How { waves: (200, 1), ..plain })),
        ("all waves, large", made(4, How { waves: (200, 4000), ..plain })),
        ("one wave", made(5, How { kind: 4, waves: (1, 2), ..plain })),
        ("small tiles", made(6, How { kind: 4, depth: 12, tile: (1, 1), ..plain })),
    ];
    let decoder = Decoder::new(Limits::default());
    let go = AtomicBool::new(false);
    for (name, own) in all {
        let units = decoder.work(&own).unwrap();
        let mut best = f64::MAX;
        // What is too dear is timed again after a pause: the machine may have been busy with something else.
        for round in 0..6 {
            if round > 0 {
                if best / units as f64 <= 4.0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            for _ in 0..3 {
                let times = (ENOUGH / units).max(1);
                let start = on_processor();
                for _ in 0..times {
                    let _own = std::hint::black_box(decoder.picture(&own, &go));
                }
                best = best.min((on_processor() - start) / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:16} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
