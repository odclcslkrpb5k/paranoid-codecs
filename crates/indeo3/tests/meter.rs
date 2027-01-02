//! The work meter against the clock (docs/plan.md §3): every kind of film there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../src/made.rs"]
mod made;
#[path = "../src/tables.rs"]
#[expect(dead_code, reason = "the film maker needs only to know which codes are for two samples")]
mod tables;

use made::{Asked, PLAINEST, film};
use paranoid_indeo3::{Limits, Run};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// A name, and a film.
type Case = (&'static str, Vec<Vec<u8>>);

fn cases() -> Vec<Case> {
    let asked = Asked { size: (320, 240), kinds: "IBPBPI", ..PLAINEST };
    let small = Asked { cut: 100, ..asked };
    vec![
        ("plain", film(asked)),
        ("alone", film(Asked { kinds: "IIIIII", ..asked })),
        ("each code for two", film(Asked { empty: 0, codes: 70, ways: &[0], ..asked })),
        ("nothing in them", film(Asked { empty: 100, ..asked })),
        ("the smallest cells", film(small)),
        ("and nothing in them", film(Asked { empty: 100, ..small })),
        ("whole cells", film(Asked { cut: 0, ..asked })),
        ("doubled", film(Asked { ways: &[10], ..asked })),
        ("small", film(Asked { size: (16, 16), kinds: "IPPBPBPPPPPPP", ..PLAINEST })),
    ]
}

/// All of a film: its units.
fn read((_, samples): &Case) -> u64 {
    let mut run = Run::new(Limits::default());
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
    for case in cases() {
        let name = case.0;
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
                // (So often that it takes some 10 ms: the time a thread has had is not told more finely.)
                units = read(&case);
                let times = (ENOUGH / units).max(1);
                let start = on_processor();
                for _ in 0..times {
                    units = read(&case);
                }
                best = best.min((on_processor() - start) / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:26} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
