//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
mod common;

use clock::Clock;
use common::{Packing, file, light};
use paranoid_hdr::{Limits, Look, decode_metered};
use std::time::Duration;

const SOFT: Look = Look { exposure: 0.5, soft: true };

fn cases() -> Vec<(String, Vec<u8>)> {
    const SIDE: usize = 1024;
    let mut all = Vec::new();
    for packing in [Packing::None, Packing::Old, Packing::New] {
        for size in ["-Y 1024 +X 1024", "+X 1024 -Y 1024"] {
            let data = file(size, SIDE, &light(SIDE * SIDE, 1), packing);
            all.push((format!("{packing:?}, {size}"), data));
        }
    }
    let same = vec![[9, 200, 7, 130]; SIDE * SIDE];
    all.push(("all the same".to_owned(), file("-Y 1024 +X 1024", SIDE, &same, Packing::New)));
    // Runs of nothing at all, and of nothing known.
    let runs = [[1, 1, 1, 0]].repeat(SIDE * SIDE);
    all.push(("runs of none".to_owned(), file("-Y 1024 +X 1024", SIDE, &runs, Packing::None)));
    all.push(("one column".to_owned(), file("-Y 65535 +X 1", 1, &light(65_535, 1), Packing::None)));
    let wide = [
        &b"#?R\nFORMAT=32-bit_rle_xyze"[..],
        &file("-Y 1024 +X 1024", SIDE, &same, Packing::None)[22..],
    ];
    all.push(("other colours".to_owned(), wide.concat()));
    all.push(("lines".to_owned(), [&b"#?R\n"[..], &b"a\n".repeat(40_000)].concat()));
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
