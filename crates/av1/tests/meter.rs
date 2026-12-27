//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

mod aom;
#[path = "../../../tools/on-processor.rs"]
mod clock;

use aom::{Asked, Drawn, film, frame};
use clock::Clock;
use paranoid_av1::{Decoder, Limits, decode_metered};
use std::time::Duration;

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for (drawn, coarse) in [
        (Drawn::Noise, 0),
        (Drawn::Noise, 1),
        (Drawn::Noise, 20),
        (Drawn::Waves, 0),
        (Drawn::Waves, 40),
        (Drawn::Screen, 0),
        (Drawn::Screen, 20),
        (Drawn::Colours, 20),
    ] {
        for (layout, depth) in [(0, 8), (2, 12), (3, 10)] {
            let more = if matches!(drawn, Drawn::Screen | Drawn::Colours) {
                "--tune-content=screen"
            } else {
                ""
            };
            let asked = Asked { drawn, size: (400, 300), layout, depth, coarse, more };
            all.push((format!("{drawn:?} {coarse} {layout} {depth}"), frame(asked)));
        }
    }
    for more in [
        "--film-grain-test=5",
        "--superres-mode=1 --superres-denominator=9 --superres-kf-denominator=9 --enable-restoration=1",
        "--max-partition-size=4",
        "--max-partition-size=8 --cdf-update-mode=0",
        "--enable-qm=1 --qm-min=0 --qm-max=4",
    ] {
        let asked =
            Asked { drawn: Drawn::Noise, size: (400, 300), layout: 2, depth: 10, coarse: 3, more };
        all.push((more.to_owned(), frame(asked)));
    }
    // Small ones, whose tables are most of the work; and units of nothing.
    let small =
        Asked { drawn: Drawn::Noise, size: (1, 1), layout: 2, depth: 8, coarse: 10, more: "" };
    all.push(("one pixel".to_owned(), frame(small)));
    all.push(("one column".to_owned(), frame(Asked { size: (8, 4000), ..small })));
    all.push(("empty units".to_owned(), [0x7A, 0].repeat(200_000)));
    // (Without the unit that begins each, after which they would not be looked at.)
    let one = frame(small).split_off(2);
    all.push(("many frames".to_owned(), one.repeat(2000)));
    all
}

/// The same of films.
fn films() -> Vec<(String, Vec<Vec<u8>>)> {
    let mut all = Vec::new();
    for (drawn, coarse, layout, depth, more) in [
        (Drawn::Waves, 1, 0, 8, ""),
        (Drawn::Waves, 1, 2, 10, "--cpu-used=3"),
        (Drawn::Waves, 40, 0, 8, "--cpu-used=3"),
        (Drawn::Camera, 40, 0, 8, "--cpu-used=3"),
        (Drawn::Waves, 40, 2, 10, "--cpu-used=3"),
        (Drawn::Noise, 1, 0, 10, ""),
        (Drawn::Noise, 50, 2, 8, "--cpu-used=3"),
        (Drawn::Waves, 10, 2, 10, "--cpu-used=3 --max-partition-size=8"),
        (Drawn::Waves, 30, 2, 8, "--max-partition-size=4"),
        (Drawn::Waves, 30, 0, 8, "--resize-mode=2 --lag-in-frames=0"),
        (Drawn::Screen, 30, 0, 8, "--cpu-used=3"),
        (Drawn::Waves, 60, 3, 8, ""),
    ] {
        let asked = Asked { drawn, size: (400, 300), layout, depth, coarse, more };
        all.push((format!("film {drawn:?} {coarse} {layout} {depth} {more}"), film(asked, 6)));
    }
    let plain =
        Asked { drawn: Drawn::Waves, size: (8, 8), layout: 2, depth: 8, coarse: 20, more: "" };
    all.push(("film, small".to_owned(), film(plain, 60)));
    // Frames that are shown again and again: a header that says only which.
    for more in ["", "--film-grain-test=5"] {
        let mut own = film(Asked { size: (400, 300), more, ..plain }, 2);
        own.extend(vec![vec![0x12, 0, 0x1A, 1, 0x88]; 300]);
        all.push((format!("shown again {more}"), own));
    }
    all
}

/// What it is called, and how it is decoded, which gives the units.
type Case = (String, Box<dyn Fn() -> u64>);

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let mut all: Vec<Case> = Vec::new();
    for (name, data) in cases() {
        let decode = move || {
            let mut units = 0;
            let _image = std::hint::black_box(decode_metered(&data, Limits::default(), &mut units));
            units
        };
        all.push((name, Box::new(decode)));
    }
    for (name, film) in films() {
        let decode = move || {
            let mut decoder = Decoder::new(Limits::default());
            for data in &film {
                let _image = std::hint::black_box(decoder.picture(data));
            }
            decoder.spent()
        };
        all.push((name, Box::new(decode)));
    }
    for (name, decode) in all {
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
                units = decode();
                best = best.min(start.elapsed().as_nanos() as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:36} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
