//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
mod x265;

use clock::Clock;
use paranoid_hevc::{Limits, decode_metered, units};
use std::time::Duration;
use x265::{Asked, Drawn, stream};

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for (drawn, coarse) in [
        (Drawn::Noise, 0),
        (Drawn::Noise, 4),
        (Drawn::Noise, 20),
        (Drawn::Waves, 1),
        (Drawn::Waves, 40),
        (Drawn::Screen, 1),
        (Drawn::Screen, 20),
    ] {
        for (layout, depth) in [(0, 8), (1, 8), (2, 12), (3, 10)] {
            let asked = Asked { drawn, size: (400, 300), layout, depth, coarse, more: "" };
            all.push((format!("{drawn:?} {coarse} {layout} {depth}"), stream(asked)));
        }
    }
    for more in [
        "--lossless",
        "--max-tu-size 4 --ctu 16 --tu-intra-depth 3 --rd 6",
        "--max-tu-size 4 --ctu 16 --tskip",
        "--scaling-list default --aq-mode 3 --qg-size 8",
        "--ctu 16 --slices 8",
        "--ctu 64 --min-cu-size 32",
    ] {
        for coarse in [6, 32] {
            let asked =
                Asked { drawn: Drawn::Noise, size: (400, 300), layout: 3, depth: 10, coarse, more };
            all.push((format!("{more} {coarse}"), stream(asked)));
        }
    }
    all
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    for (name, data) in cases() {
        let units: Vec<&[u8]> = units(&data).collect();
        let decode = || {
            let mut work = 0;
            let _image = std::hint::black_box(decode_metered(&units, Limits::default(), &mut work));
            work
        };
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
                let start = Clock::now();
                units = decode();
                best = best.min(start.elapsed().as_nanos() as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:36} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
