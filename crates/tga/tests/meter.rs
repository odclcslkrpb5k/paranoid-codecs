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
use common::{File, noise};
use paranoid_tga::{Limits, decode_metered};

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let size = (1024, 1024);
    let many = 1usize << 20;
    let plain = |kind: u8, bits: u8, pixels: Vec<u8>| {
        File { kind, size, bits, how: 0x10, palette: None, pixels }.bytes()
    };
    let four = noise(4 * many, 3);
    let palette = |entry: u8| Some((0, entry, noise(256 * usize::from(entry / 8), 4)));
    let mapped =
        File { kind: 1, bits: 8, palette: palette(24), size, how: 0, pixels: noise(many, 9) };
    let wide = File { bits: 16, pixels: [3, 0].repeat(many), ..mapped.clone() };
    // Packets of one pixel each, and of runs of one.
    let singles = [&plain(10, 32, vec![])[..], &[0, 1, 2, 3, 4].repeat(many)].concat();
    let runs = [&plain(10, 32, vec![])[..], &[0x80, 1, 2, 3, 4].repeat(many)].concat();
    let long = [&plain(11, 8, vec![])[..], &[0xFF, 7].repeat(many / 128)].concat();
    for (name, data) in [
        ("four bytes", plain(2, 32, four.clone())),
        ("fives", plain(2, 16, noise(2 * many, 5))),
        ("grey", plain(3, 8, noise(many, 6))),
        ("a palette", mapped.bytes()),
        ("a palette by two bytes", wide.bytes()),
        ("packed", plain(10, 32, four)),
        ("packed one by one", singles),
        ("runs of one", runs),
        ("long runs", long),
        ("nothing", plain(2, 32, vec![])),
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
