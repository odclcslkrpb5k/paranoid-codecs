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
use paranoid_ico::{Limits, decode_metered};

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    // A list of 65535 pictures, each of which is the same few bytes.
    let list = |own: &[u8]| {
        let len = u32::try_from(own.len()).unwrap_or(0).to_le_bytes();
        let at = (6 + 65_535 * 16u32).to_le_bytes();
        let one = [&[0; 8][..], &len, &at].concat();
        [&[0, 0, 1, 0, 255, 255][..], &one.repeat(65_535), own].concat()
    };
    let bitmap = |side: u32, pixels: usize| {
        let head = [40, side, side * 2, 32 << 16 | 1, 0, 0, 0, 0, 0, 0].map(u32::to_le_bytes);
        [head.concat(), vec![7; pixels]].concat()
    };
    let broken = [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &[0, 0, 9, 9, 0, 0, 9, 9]].concat();
    let one = |own: &[u8]| {
        let len = u32::try_from(own.len()).unwrap_or(0).to_le_bytes();
        [&[0, 0, 1, 0, 1, 0][..], &[0; 8], &len, &22u32.to_le_bytes(), own].concat()
    };
    for (name, data) in [
        ("a large bitmap", one(&bitmap(1024, 4 << 20))),
        ("a large bitmap that is not there", one(&bitmap(4096, 4))),
        ("many small ones", list(&bitmap(1, 8))),
        ("many that are none", list(&broken)),
        ("many of nothing", list(&[])),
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
