//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

mod build;
#[path = "../../../tools/on-processor.rs"]
mod clock;
mod enc;

use build::{Item, boxed, file, frame};
use clock::Clock;
use paranoid_avif::{Frames, Limits, Way, decode_metered};
use std::time::Duration;

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for (kind, depth) in [("420jpeg", 8), ("444p12", 12), ("444alpha", 8), ("mono", 8)] {
        for more in
            ["--cicp 1/13/6", "--cicp 9/16/9", "--cicp 9/18/9 --irot 1", "--cicp 12/13/6 --imir 0"]
        {
            all.push((format!("{kind} {more}"), enc::file(kind, (400, 300), depth, more)));
        }
    }
    // A small frame in every place of a large grid, turned.
    let one = Item {
        kind: "av01",
        data: frame(&enc::file("420jpeg", (64, 64), 8, "")),
        ..Item::default()
    };
    let grid = Item {
        kind: "grid",
        data: vec![0, 0, 15, 15, 4, 0, 4, 0],
        links: vec![("dimg", vec![2; 256])],
        said: vec![("irot", vec![1])],
    };
    all.push(("a grid".to_owned(), file(&[grid.clone(), one.clone()], 1)));
    // Many items to go through for each of its places; and one in many parts.
    let mut many = vec![grid];
    many.resize(2000, one.clone());
    all.push(("many items".to_owned(), file(&many, 1)));
    all.push(("many parts".to_owned(), file(std::slice::from_ref(&one), 40_000)));
    let nothing = Item { said: vec![("free", Vec::new()); 100], ..one };
    all.push(("many properties".to_owned(), file(&[nothing], 1)));
    all.push(("one pixel".to_owned(), enc::file("444alpha", (1, 1), 8, "")));
    all.push(("layers".to_owned(), enc::file("420jpeg", (400, 300), 8, "--progressive")));
    // (Of these all pictures are read.)
    for (kind, size) in [("420jpeg", (400, 300)), ("444alpha", (400, 300)), ("mono", (8, 8))] {
        all.push((format!("film {kind} {size:?}"), enc::film(kind, size, 8, "", 8)));
    }
    let mut film = enc::film("mono", (8, 8), 8, "", 40);
    // The boxes before the film are gone through for each picture.
    film.splice(
        0..0,
        boxed("ftyp", b"avis\0\0\0\0").into_iter().chain(boxed("free", &[]).repeat(20_000)),
    );
    all.push(("film after many boxes".to_owned(), film));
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
                if name.starts_with("film") {
                    let mut frames = Frames::new(&data, Way::default(), Limits::default()).unwrap();
                    while std::hint::black_box(frames.next_frame()) != Ok(None) {}
                    units = frames.spent();
                } else {
                    let _image = std::hint::black_box(decode_metered(
                        &data,
                        Way::default(),
                        Limits::default(),
                        &mut units,
                    ));
                }
                best = best.min(start.elapsed().as_nanos() as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:36} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
