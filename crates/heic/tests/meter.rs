//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../avif/tests/build/mod.rs"]
mod build;
#[path = "../../../tools/on-processor.rs"]
mod clock;
mod enc;
#[path = "../../avif/tests/film/mod.rs"]
mod film;

use build::{Item, boxed, file, frame};
use clock::Clock;
use paranoid_heic::{Frames, Limits, Way, decode_metered};
use std::time::Duration;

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
    all.extend(made_of_others());
    all.extend(films());
    all
}

/// Films: as they are made, and of many samples with nothing in them, of which the last is shown first.
fn films() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for (channels, size) in [(3, (400, 300)), (4, (64, 64)), (1, (16, 16))] {
        let data = enc::film(channels, size, 8, 9, "--gop-structure unrestricted");
        all.push((format!("film {channels} {size:?}"), data));
    }
    let entry = boxed("hvc1", &[0; 78]);
    for (name, one) in [("nothing", &[][..]), ("a byte", &[7]), ("a unit", &[0, 0, 0, 2, 2, 1])] {
        let count = 200_000u32;
        let samples = vec![one.to_vec(); usize::try_from(count).unwrap_or(0)];
        let times = vec![1; samples.len()];
        let later: Vec<i32> = (0..200_000).map(|at| 400_000 - 2 * at).collect();
        let data = film::made(&entry, &samples, (&[count], false), (&times, &later));
        all.push((format!("film of samples with {name}"), data));
    }
    all
}

/// Pictures over each other, and cut and turned again: large ones, many small ones, some that are not there, and as many
/// of each other as there may be.
fn made_of_others() -> Vec<(String, Vec<u8>)> {
    let frame_of = |channels, size, more: &str| {
        let data = enc::file(channels, size, 8, more);
        let at = data.windows(4).position(|own| own == b"hvcC").map_or(0, |at| at + 4);
        let len = data.get(at - 8..at - 4).unwrap_or_default();
        let len = len.iter().fold(0, |v, &own| v << 8 | usize::from(own));
        let config = data.get(at..at + len - 8).unwrap_or_default().to_vec();
        let said = vec![("hvcC", config)];
        Item { kind: "hvc1", data: frame(&data), said, ..Item::default() }
    };
    let over = |fill: u8, (wide, high): (u16, u16), of: Vec<u16>| Item {
        kind: "iovl",
        data: [&[0, 0, 0, 0, 0, 0, 0, 0, fill, fill][..], &wide.to_be_bytes(), &high.to_be_bytes()]
            .concat()
            .into_iter()
            .chain(of.iter().flat_map(|_| [0, 1, 0, 1]))
            .collect(),
        links: vec![("dimg", of)],
        ..Item::default()
    };
    let again = |of: u16, turns: u8| Item {
        kind: "iden",
        said: vec![("irot", vec![turns])],
        links: vec![("dimg", vec![of])],
        ..Item::default()
    };
    let large = frame_of(3, (640, 480), "-q 10 -p chroma=420");
    let small = frame_of(3, (64, 64), "-q 10 -p chroma=420");
    let mut seen = frame_of(1, (640, 480), "-q 10");
    seen.said.push(("auxC", b"\0\0\0\0urn:mpeg:hevc:2015:auxid:1\0".to_vec()));
    seen.links = vec![("auxl", vec![2])];
    [
        ("large ones over each other", vec![over(255, (640, 480), vec![2; 6]), large.clone()]),
        ("on nothing", vec![over(0, (640, 480), vec![2; 6]), large.clone()]),
        ("seen through", vec![over(0, (640, 480), vec![2; 6]), large.clone(), seen]),
        ("small ones", vec![over(0, (64, 64), vec![2; 900]), small.clone()]),
        ("a small one on much", vec![over(255, (3000, 2000), vec![2]), small.clone()]),
        ("turned three times", vec![again(2, 1), again(3, 1), again(4, 1), large]),
        ("not there", vec![over(0, (64, 64), vec![9; 60_000]), small.clone()]),
        ("of each other", {
            vec![over(0, (9, 9), vec![2; 30]), over(0, (9, 9), vec![3; 30]), again(4, 1), small]
        }),
        ("of itself", vec![over(0, (9, 9), vec![1; 40])]),
    ]
    .into_iter()
    .map(|(name, items)| (name.to_owned(), file(&items, 1)))
    .collect()
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    /// Fewer units than so many, some 10 ms, are timed as often as it takes to have them: to look at the clock costs more than a few of them, and not
    /// always as much.
    const ENOUGH: u64 = 1 << 22;
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    for (name, data) in cases() {
        let mut units = 0;
        let mut one = || {
            if name.starts_with("film") {
                let frames = Frames::new(&data, Way::default(), Limits::default());
                let mut frames = frames.expect("a film");
                while std::hint::black_box(frames.next_frame()) != Ok(None) {}
                units = frames.spent();
            } else {
                let image = decode_metered(&data, Way::default(), Limits::default(), &mut units);
                let _image = std::hint::black_box(image);
            }
            units
        };
        let mut best = f64::MAX;
        let units = one();
        let times = (ENOUGH / units.max(1)).max(1);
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
                for _ in 0..times {
                    one();
                }
                best = best.min(start.elapsed().as_nanos() as f64 / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:60} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
