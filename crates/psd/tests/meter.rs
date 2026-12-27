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
use common::{File, PLAIN, noise};
use paranoid_psd::{Limits, decode_metered};

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let size = (1024u32, 1024u32);
    let many = 1usize << 20;
    let of = |mode: u16, depth: u16, count: u32, packed: bool, layers: i16| {
        let len = many * usize::from(depth) / 8;
        let channels = (1..=count).map(|i| noise(len, i)).collect();
        File { mode, depth, size, layers, packed, channels, ..PLAIN }.bytes()
    };
    let resources = (0..4000).map(|_| (0x7D0, vec![1; 3])).collect();
    let narrow = File { size: (1, 1 << 17), channels: vec![noise(1 << 17, 1); 3], ..PLAIN };
    // 65 535 rows of 56 channels, of no length each.
    let mut empty = File { size: (1, 60_000), channels: vec![vec![]; 56], ..PLAIN }.bytes();
    empty.truncate(empty.len() - 2);
    empty.extend([&[0, 1][..], &vec![0; 2 * 56 * 60_000]].concat());
    for (name, data) in [
        ("8 bits", of(3, 8, 3, false, 0)),
        ("8 bits, packed", of(3, 8, 3, true, 0)),
        ("8 bits, alpha", of(3, 8, 4, false, -1)),
        ("grey", of(1, 8, 1, false, 0)),
        ("16 bits", of(3, 16, 3, false, 0)),
        ("32 bits", of(3, 32, 3, false, 0)),
        ("inks", of(4, 8, 4, false, 0)),
        ("inks with alpha", of(4, 8, 5, true, -1)),
        ("Lab", of(9, 8, 3, false, 0)),
        ("black and white", of(0, 1, 1, false, 0)),
        ("narrow", File { packed: true, ..narrow }.bytes()),
        ("rows of nothing", empty),
        (
            "resources",
            File { size: (1, 1), resources, channels: vec![vec![1]; 3], ..PLAIN }.bytes(),
        ),
        ("nothing", of(3, 8, 3, false, 0)[..40].to_vec()),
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
