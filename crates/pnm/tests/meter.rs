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
use paranoid_pnm::{Limits, decode_metered};

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let many = 1usize << 20;
    let file = |head: &str, inside: Vec<u8>| [head.as_bytes(), &inside].concat();
    for (name, data) in [
        ("bytes", file("P6 1024 1024 255 ", vec![7; 3 * many])),
        ("bytes of few levels", file("P6 1024 1024 31 ", vec![7; 3 * many])),
        ("pairs", file("P6 1024 1024 65535 ", vec![7; 6 * many])),
        ("bits", file("P4 4096 4096 ", vec![0xA5; 2 * many])),
        ("narrow bits", file("P4 1 1000000 ", vec![0xA5; many])),
        ("numbers of one digit", file("P2 1024 1024 9 ", b"7 ".repeat(many))),
        ("numbers of five", file("P2 1024 1024 65535 ", b"65535 ".repeat(many))),
        ("written bits", file("P1 1024 1024 ", b"1".repeat(many))),
        ("spaces", file("P2 1 1 255 ", b" ".repeat(4 * many))),
        ("remarks", file("P2 1 1 255 ", b"#\n".repeat(2 * many))),
        ("one long number", file("P2 1 1 255 ", b"9".repeat(4 * many))),
        ("a long header", file("P7\n", b"\n".repeat(4 * many))),
        ("nothing", file("P6 4096 4096 255 ", vec![])),
    ] {
        let (mut best, mut units) = (f64::MAX, 0);
        for _ in 0..5 {
            let start = Clock::now();
            let _image = std::hint::black_box(decode_metered(&data, Limits::default(), &mut units));
            best = best.min(start.elapsed().as_nanos() as f64);
        }
        // (A header is read before there is anything to charge: its bytes are what it may cost.)
        let units = units.max(u64::try_from(data.len()).unwrap());
        let ns = best / units as f64;
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
