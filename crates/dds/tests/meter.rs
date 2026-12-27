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
mod common;

use clock::Clock;
use common::{Said, file, noise};
use paranoid_dds::{Limits, Look, decode_metered};
use std::time::Duration;

const SOFT: Look = Look { exposure: 0.5, soft: true };

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for number in [
        2, 6, 10, 11, 13, 16, 24, 26, 28, 31, 34, 35, 37, 41, 49, 51, 54, 56, 58, 61, 63, 65, 67,
        71, 74, 77, 80, 81, 83, 84, 85, 86, 87, 88, 95, 96, 98, 115, 191,
    ] {
        for alpha in [0, 2] {
            let data = file(Said::Numbered(number, alpha), (512, 512), 1, &noise(1 << 22, number));
            all.push((format!("kind {number}, alpha {alpha}"), data));
        }
    }
    let palette = Said::Bits(0x20, 8, [0; 4]);
    all.push(("palette".to_owned(), file(palette, (512, 512), 1, &noise(1 << 19, 1))));
    // Squares of which one column is in the picture, each of the hardest ways.
    for way in 0..8u8 {
        let mut data = noise(1 << 18, 5);
        data.iter_mut().step_by(16).for_each(|v| *v = 1 << way);
        let narrow = file(Said::Numbered(98, 0), (1, 65_535), 1, &data);
        all.push((format!("one column of BC7, way {way}"), narrow));
        all.push((format!("BC7, way {way}"), file(Said::Numbered(98, 0), (512, 512), 1, &data)));
    }
    let named = file(Said::Named(*b"DXT4"), (512, 512), 1, &noise(1 << 18, 1));
    all.push(("DXT4".to_owned(), named));
    all.push(("nothing".to_owned(), file(Said::Numbered(98, 0), (512, 512), 1, &[])));
    all
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    for (name, data) in cases() {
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
                let _image = std::hint::black_box(decode_metered(
                    &data,
                    0,
                    SOFT,
                    Limits::default(),
                    &mut units,
                ));
                best = best.min(start.elapsed().as_nanos() as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:36} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
