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
use common::file;
use paranoid_bmp::{Limits, decode_metered};

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let size = (1024, 1024);
    let many = 1usize << 20;
    let mut v = 0x9E37_79B9u32;
    let mut noise = |count: usize| -> Vec<u8> {
        let next = |_| {
            v ^= v << 13;
            v ^= v >> 17;
            v ^= v << 5;
            v.to_le_bytes()[1]
        };
        (0..count).map(next).collect()
    };
    let colours = noise(1024);
    let four = noise(4 * many);
    let wide = [0x3FF0_0000u32, 0x000F_FC00, 0x3FF].map(u32::to_le_bytes).concat();
    for (name, data) in [
        ("32 bits", file(size, 32, 0, &[], &four)),
        ("32 bits, wide fields", file(size, 32, 3, &wide, &four)),
        ("24 bits", file(size, 24, 0, &[], &four)),
        ("16 bits", file(size, 16, 0, &[], &four)),
        ("8 bits", file(size, 8, 0, &colours, &four)),
        ("4 bits", file(size, 4, 0, &colours, &four)),
        ("1 bit", file(size, 1, 0, &colours, &four)),
        ("narrow, 1 bit", file((1, 1 << 20), 1, 0, &colours, &four)),
        ("runs of one", file(size, 8, 1, &colours, &[1, 7].repeat(many))),
        ("runs past the row", file(size, 8, 1, &colours, &[255, 7].repeat(many))),
        ("runs of three by themselves", file(size, 4, 2, &colours, &[0, 3, 1, 2].repeat(many))),
        (
            "long runs",
            file(size, 8, 1, &colours, &[255, 7, 255, 7, 255, 7, 255, 7, 4, 7, 0, 0].repeat(1024)),
        ),
        ("runs to nowhere", file((1024, 1 << 17), 8, 1, &colours, &[0, 2, 1, 0].repeat(many))),
        ("nothing", file(size, 32, 0, &[], &[])),
    ] {
        let (mut best, mut units) = (f64::MAX, 0);
        for _ in 0..5 {
            let start = Clock::now();
            let _image = std::hint::black_box(decode_metered(&data, Limits::default(), &mut units));
            best = best.min(start.elapsed().as_nanos() as f64);
        }
        let ns = best / units as f64;
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
