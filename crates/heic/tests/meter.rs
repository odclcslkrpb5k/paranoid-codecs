//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_types,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../avif/tests/build/mod.rs"]
mod build;
mod enc;

use build::{Item, file, frame};
use paranoid_heic::{Limits, Way, decode_metered};
use std::time::{Duration, Instant};

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for (channels, depth) in [(3, 8), (3, 12), (4, 8), (1, 8)] {
        for more in [
            "-q 40 -p chroma=420",
            "-q 90 -p chroma=444",
            "-q 40 -p chroma=444 --matrix_coefficients 9 --colour_primaries 9 --transfer_characteristic 16",
            "-q 20 --cut-tiles 64",
        ] {
            let data = enc::file(channels, (400, 300), depth, more);
            all.push((format!("{channels} {depth} {more}"), data));
        }
    }
    all.push(("one pixel".to_owned(), enc::file(4, (1, 1), 8, "")));
    // A small frame in every place of a large grid, turned, with settings for all that are long: units that are not known,
    // each as short as there are, and one that is as long as there are.
    let small = enc::file(3, (64, 64), 8, "-q 30 -p chroma=420");
    let at = small.windows(4).position(|own| own == b"hvcC").map_or(0, |at| at + 4);
    let len = small
        .get(at - 8..at - 4)
        .map_or(0, |own| own.iter().fold(0, |v, &own| v << 8 | usize::from(own)));
    let config = small.get(at..at + len - 8).unwrap_or_default().to_vec();
    let mut short = config.clone();
    let count = [250u8, 0];
    short.extend([&[0x27][..], &count, &[0, 1, 0x4E].repeat(64_000)].concat());
    let mut long = config.clone();
    long.extend([&[0x27, 0, 1, 0xFF, 0xFF, 0x4E, 1][..], &vec![7; 65_533]].concat());
    for (name, config, arrays) in
        [("a grid", config, 0), ("short units", short, 1), ("a long unit", long, 1)]
    {
        let mut config = config;
        if let Some(own) = config.get_mut(22) {
            *own += arrays;
        }
        let one = Item {
            kind: "hvc1",
            data: frame(&small),
            said: vec![("hvcC", config)],
            ..Item::default()
        };
        let grid = Item {
            kind: "grid",
            data: vec![0, 0, 15, 15, 4, 0, 4, 0],
            links: vec![("dimg", vec![2; 256])],
            said: vec![("irot", vec![1])],
        };
        all.push((name.to_owned(), file(&[grid, one], 1)));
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
                let start = Instant::now();
                let image = decode_metered(&data, Way::default(), Limits::default(), &mut units);
                let _image = std::hint::black_box(image);
                best = best.min(start.elapsed().as_nanos() as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:60} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
