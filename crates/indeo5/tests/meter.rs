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
#[expect(dead_code, reason = "the film maker needs only some of them")]
mod tables;

use made::{Asked, PLAINEST, film};
use paranoid_indeo5::{Error, Limits, Run};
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
    let asked = Asked { size: (320, 240), kinds: "WLCCLC", ..PLAINEST };
    let full = Asked { empty: 0, values: 64, step: Some(0), ..asked };
    let moved = Asked { empty: 0, values: 1, moved: 100, far: 60, ..asked };
    vec![
        ("plain", film(asked)),
        ("alone", film(Asked { kinds: "WWWWW", ..asked })),
        ("as much as there can be", film(full)),
        ("large numbers", film(Asked { size_of: 1000, ..full })),
        ("nothing in them", film(Asked { empty: 100, ..asked })),
        ("all of it moves", film(moved)),
        ("out of the picture", film(Asked { is_inside: false, ..moved })),
        ("split", film(Asked { split: 1, ..asked })),
        ("split, each with a head", film(Asked { split: 2, ..asked })),
        ("split, all of it", film(Asked { split: 1, ..full })),
        ("split, with nothing", film(Asked { split: 1, empty: 100, ..asked })),
        ("Indeo 4", film(Asked { is_old: true, kinds: "WLSSLS", ..asked })),
        ("Indeo 4, all of it", film(Asked { is_old: true, kinds: "WLSSLS", ..full })),
        ("Indeo 4, all of it moves", film(Asked { is_old: true, kinds: "WLSSLS", ..moved })),
        ("Indeo 4, split", film(Asked { is_old: true, kinds: "WLSSLS", split: 1, ..full })),
        (
            "Indeo 4, split, with nothing",
            film(Asked { is_old: true, kinds: "WLSSLS", split: 1, empty: 100, ..asked }),
        ),
        ("small", film(Asked { size: (16, 16), kinds: "WCCLCLCCCCCCC", ..PLAINEST })),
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
