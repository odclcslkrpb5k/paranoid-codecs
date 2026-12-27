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
mod openexr;

use clock::Clock;
use common::{Part, file, part};
use openexr::openexr;
use paranoid_exr::{Limits, Look, decode_metered};
use std::time::Duration;

const SOFT: Look = Look { exposure: 0.5, soft: true };

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for packing in 0..10 {
        for rest in
            ["600 600 0 0 0 h B,G,R", "600 600 0 0 64 h A,B,G,R", "600 600 0 0 0 fu B,G,R,Z"]
        {
            let spec = format!("{packing} {rest}");
            let data = openexr(&["write", &spec], &[]);
            all.push((spec, data));
        }
        let spec = format!("{packing} 600 600 0 0");
        let data = openexr(&["sparse", &spec], &[]);
        all.push((format!("sparse {spec}"), data));
    }
    for (name, spec) in [
        ("small tiles, piz", "4 100 100 0 0 4 h B,G,R"),
        ("small tiles, DWA", "8 100 100 0 0 4 h B,G,R"),
        ("small tiles, zip", "3 200 200 0 0 2 h B,G,R"),
        ("one column", "4 1 20000 0 0 0 h B,G,R"),
    ] {
        all.push((name.to_owned(), openexr(&["write", spec], &[])));
    }
    let own =
        Part { tile: Some((1, 1)), ..part([0, 0, 199, 199], vec![("Y", 1, vec![1.0; 40_000])]) };
    all.push(("tiles of a pixel".to_owned(), file(std::slice::from_ref(&own), false)));
    let mut lost = file(&[own], false);
    let start = lost.len() - 40_000 * 30;
    if let Some(places) = lost.get_mut(start..start + 320_000) {
        places.fill(0);
    }
    all.push(("tiles that are searched for".to_owned(), lost));
    let more = vec![("a", "b", vec![]); 50_000];
    let own = Part { more, ..part([0, 0, 0, 0], vec![("Y", 1, vec![1.0])]) };
    all.push(("attributes".to_owned(), file(&[own], false)));
    let channels = vec![("x.Z", 1, vec![1.0; 40]); 2000];
    all.push(("channels".to_owned(), file(&[part([0, 0, 0, 39], channels)], false)));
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
