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
use clock::Clock;
use paranoid_raw::{Limits, decode_metered};

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    // Directories one after the other, each of 65535 entries that say nothing.
    let entry = [0x34, 0x12, 4, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    let mut directories = b"IIRO\x08\0\0\0".to_vec();
    for i in 1..=8u32 {
        directories.extend([255, 255]);
        directories.extend(entry.repeat(65_535));
        directories.extend((8 + i * (6 + 12 * 65_535)).to_le_bytes());
    }
    let olympus = |inside: &[u8]| [&b"IIRO\0\0\0\0"[..], inside].concat();
    // A JPEG's beginning, and segments up to the most that are looked at.
    let segments = [&[0xFF, 0xD8][..], &[0xFF, 0xFE, 0, 2].repeat(70)].concat();
    let boxes = [
        &[0, 0, 0, 16][..],
        b"ftypcrx ",
        &[0; 4],
        &[0, 0, 0, 8, b'f', b'r', b'e', b'e'].repeat(1 << 18),
    ];
    for (name, data) in [
        ("directories", directories),
        ("nothing to find", olympus(&vec![7; 64 << 20])),
        ("marks everywhere", olympus(&[0xFF].repeat(32 << 20))),
        ("beginnings everywhere", olympus(&[0xFF, 0xD8, 0xFF].repeat(8 << 20))),
        ("beginnings with segments", olympus(&segments.repeat(1 << 15))),
        ("boxes", boxes.concat()),
    ] {
        let (mut best, mut units) = (f64::MAX, 0);
        for _ in 0..5 {
            let start = Clock::now();
            let _image =
                std::hint::black_box(decode_metered(&data, None, Limits::default(), &mut units));
            best = best.min(start.elapsed().as_nanos() as f64);
        }
        let ns = best / units as f64;
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
