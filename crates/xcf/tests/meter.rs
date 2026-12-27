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
use common::{File, Layer, PLAIN, layer, noise};
use paranoid_xcf::{Limits, decode_metered};
use std::time::Duration;

const SIDE: u32 = 512;
const ALL: usize = 512 * 512;

fn number(v: u32) -> Vec<u8> {
    v.to_be_bytes().to_vec()
}

/// A layer on another, in a mode, with more said of it.
fn on(mode: u32, said: Vec<(u32, Vec<u8>)>) -> File {
    let half = 0.7f32.to_be_bytes().to_vec();
    let properties = [vec![(7, number(mode)), (33, half)], said].concat();
    let over = Layer { properties, ..layer((SIDE, SIDE), 1, noise(ALL * 4, 2)) };
    let layers = vec![over, layer((SIDE, SIDE), 1, noise(ALL * 4, 1))];
    File { size: (SIDE, SIDE), layers, ..PLAIN }
}

fn one(precision: u32, bytes: usize, packing: u8) -> File {
    let version = if precision == 150 { 11 } else { 12 };
    let layers = vec![layer((SIDE, SIDE), 1, noise(ALL * 4 * bytes, 1))];
    File { version, precision, packing, size: (SIDE, SIDE), layers, ..PLAIN }
}

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    let mut add = |name: &str, file: &File| all.push((name.to_owned(), file.bytes()));
    for packing in 0..3 {
        add(&format!("8 bits, packing {packing}"), &one(150, 1, packing));
    }
    for (name, precision, bytes) in [
        ("8 bits of light", 100, 1),
        ("16 bits", 250, 2),
        ("32 bits", 300, 4),
        ("halves", 550, 2),
        ("floats", 650, 4),
        ("doubles", 750, 8),
    ] {
        add(name, &one(precision, bytes, 0));
    }
    for mode in 0..=60 {
        add(&format!("mode {mode}"), &on(mode, vec![]));
    }
    for (space, keep) in [(1, 3), (2, 1), (2, 2), (2, 4), (3, 1)] {
        let ways =
            [35, 36, 37].map(|which| (which, number(if which == 35 { keep } else { space })));
        add(&format!("space {space}, keeping {keep}"), &on(30, ways.to_vec()));
    }
    let masked = |file: File| {
        let layers = file.layers.iter().map(|own| {
            let properties = [own.properties.clone(), vec![(11, number(1))]].concat();
            Layer { mask: Some(noise(ALL, 5)), properties, ..own.clone() }
        });
        File { layers: layers.collect(), ..file }
    };
    add("masks", &masked(on(28, vec![])));
    add("a group that lets through, masked", &masked(on(61, vec![(29, vec![])])));
    // Many small ones, hidden ones, ones somewhere else, and groups in groups.
    let size = (SIDE, SIDE);
    let small = Layer { properties: vec![(7, number(28))], ..layer((3, 3), 1, noise(36, 1)) };
    let hidden = Layer { properties: vec![(8, number(0))], ..small.clone() };
    let away = Layer { properties: vec![(15, number(9000).repeat(2))], ..small.clone() };
    add("small layers", &File { size, layers: vec![small.clone(); 300], ..PLAIN });
    add("hidden layers", &File { size, layers: vec![hidden; 10_000], ..PLAIN });
    add("layers not in it", &File { size: (1, 4096), layers: vec![away; 1000], ..PLAIN });
    let group = |i: usize| {
        let properties = vec![(29, vec![]), (30, number(0).repeat(i + 1))];
        Layer { properties, ..layer(size, 1, vec![]) }
    };
    add("groups in groups", &File { size, layers: (0..60).map(group).collect(), ..PLAIN });
    let many = vec![(99, vec![]); 4000];
    let said = vec![Layer { properties: many, ..small }; 50];
    add("properties", &File { size: (1, 1), layers: said, ..PLAIN });
    add("nothing", &File { size, ..PLAIN });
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
                let _image =
                    std::hint::black_box(decode_metered(&data, Limits::default(), &mut units));
                best = best.min(start.elapsed().as_nanos() as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:36} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
