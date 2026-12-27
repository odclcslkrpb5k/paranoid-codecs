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
use paranoid_qoi::{Limits, decode_metered};

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let side = 1024u32;
    let mut noise = 0x9E37_79B9u32;
    let mut random = |_| {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        noise.to_le_bytes()[1]
    };
    let any: Vec<u8> = (0..5 << 20).map(&mut random).collect();
    for (name, inside) in [
        ("any bytes", any),
        ("whole colours", [0xFF, 1, 2, 3, 4].repeat(1 << 20)),
        ("steps of light", [0x91, 0x37].repeat(1 << 20)),
        ("small steps", vec![0x5B; 1 << 20]),
        ("colours seen", vec![0x11; 1 << 20]),
        ("short runs", vec![0xC0; 1 << 20]),
        ("long runs", vec![0xFD; 1 << 15]),
        ("nothing", vec![]),
    ] {
        let head = [&b"qoif"[..], &side.to_be_bytes(), &side.to_be_bytes(), &[4, 0]].concat();
        let data = [head, inside].concat();
        let (mut best, mut units) = (f64::MAX, 0);
        for _ in 0..5 {
            let start = Clock::now();
            std::hint::black_box(decode_metered(&data, Limits::default(), &mut units)).unwrap();
            best = best.min(start.elapsed().as_nanos() as f64);
        }
        let ns = best / units as f64;
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
