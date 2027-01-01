//! The work meter against the clock (docs/plan.md §3): every kind of film there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

mod films;

use films::{ALL, Film};
use paranoid_vc1::{Limits, older};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// The pictures of a film cut off after their heads, and then these bytes again and again.
fn repeated(name: &str, bytes: &[u8], times: usize) -> Film {
    let mut film = Film::read(name);
    let head = if film.size.is_some() { 6 } else { 10 };
    for sample in &mut film.samples {
        sample.truncate(head);
        sample.extend(bytes.repeat(times));
    }
    film
}

/// One of the main profile whose pictures are large, and nothing but a few bytes.
fn large(bytes: &[u8]) -> Film {
    let mut film = repeated("main", bytes, 40);
    film.size = Some((640, 480));
    film
}

fn cases() -> Vec<(&'static str, Film)> {
    let mut own: Vec<_> = ALL.into_iter().map(|name| (name, Film::read(name))).collect();
    own.extend([
        ("nothing at all", repeated("main", &[], 0)),
        ("noughts", repeated("main", &[0], 60_000)),
        ("ones", repeated("main", &[0xFF], 60_000)),
        ("halves", repeated("main", &[0x55], 60_000)),
        ("noughts, large", large(&[0])),
        ("ones, large", large(&[0xFF])),
        ("halves, large", large(&[0x55])),
        ("thirds, large", large(&[0x49, 0x24, 0x92])),
        ("fields of noughts", repeated("fields", &[0, 0, 3], 20_000)),
        ("fields of ones", repeated("fields", &[0xFF], 60_000)),
        ("frames of halves", repeated("frames", &[0x55], 60_000)),
        ("headers only", repeated("advanced", &[0, 0, 1, 0x0E, 0x40, 1, 2], 10_000)),
        ("slices only", repeated("slices", &[0, 0, 1, 0x0B, 0, 0x40, 0xFF], 10_000)),
        ("fields only", repeated("fields", &[0, 0, 1, 0x0C, 0x40, 0xFF], 10_000)),
    ]);
    own
}

/// All of a film: its units.
fn read(film: &Film) -> u64 {
    let mut run = film.run(Limits::default());
    let go = AtomicBool::new(false);
    let mut units = 0;
    for sample in &film.samples {
        let _said = std::hint::black_box(run.push(sample));
        units += run.spent();
    }
    for at in 0..film.samples.len() {
        let _own = std::hint::black_box(run.picture(at, |at| &film.samples[at], &go));
        units += run.spent();
    }
    units
}

/// A film from before VC-1: version, size, setup and samples.
struct Older(older::Version, (u32, u32), Vec<u8>, Vec<Vec<u8>>);

enum Any {
    New(Film),
    Old(Older),
}

impl Any {
    fn units(&self) -> u64 {
        let Older(version, size, setup, samples) = match self {
            Self::New(film) => return read(film),
            Self::Old(own) => own,
        };
        let mut run = older::Run::new(*version, *size, setup, Limits::default()).unwrap();
        let go = AtomicBool::new(false);
        let mut units = 0;
        for sample in samples {
            let _said = std::hint::black_box(run.push(sample));
            units += run.spent();
        }
        for at in 0..samples.len() {
            let _own = std::hint::black_box(run.picture(at, |at| &samples[at], &go));
            units += run.spent();
        }
        units
    }
}

/// The kept films of each version, and large pictures of them that go on with the same few bytes.
fn older() -> Vec<(String, Any)> {
    use older::Version::{Eight, First, Second, Seven, Third};
    let kinds = [
        ("first", First),
        ("second", Second),
        ("third", Third),
        ("seven", Seven),
        ("eight", Eight),
        ("fine", Eight),
        ("cuts", Eight),
    ];
    let mut all = Vec::new();
    for (name, version) in kinds {
        let path = format!("{}/tests/older/{name}.bin", env!("CARGO_MANIFEST_DIR"));
        let data = std::fs::read(path).unwrap();
        let size = (u32::from(data[1]) + 1, u32::from(data[2]) + 1);
        let (mut rest, mut samples) = (&data[7..], Vec::new());
        while let Some((len, more)) = rest.split_first_chunk() {
            let (own, more) = more.split_at(u16::from_le_bytes(*len).into());
            samples.push(own.to_vec());
            rest = more;
        }
        let setup = data[3..7].to_vec();
        for (what, bytes) in [
            ("noughts", vec![0]),
            ("ones", vec![255]),
            ("halves", vec![0x55]),
            ("thirds", vec![0x49, 0x24, 0x92]),
        ] {
            let long = |own: &Vec<u8>| [&own[..own.len().min(8)], &bytes.repeat(60_000)].concat();
            let samples = samples.iter().map(long).collect();
            all.push((
                format!("{name}, {what}"),
                Any::Old(Older(version, (640, 480), setup.clone(), samples)),
            ));
        }
        all.push((name.to_owned(), Any::Old(Older(version, size, setup, samples))));
    }
    all
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let all = cases().into_iter().map(|(name, film)| (name.to_owned(), Any::New(film)));
    let mut dear = Vec::new();
    for (name, film) in all.chain(older()) {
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
                // (So often that it takes some 10 ms: the time a thread has had is not told more finely.)
                units = film.units();
                let times = (ENOUGH / units).max(1);
                let start = on_processor();
                for _ in 0..times {
                    units = film.units();
                }
                best = best.min((on_processor() - start) / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:26} {units:>12} units {ns:>8.3} ns/unit");
        if ns > 4.0 {
            dear.push(name);
        }
    }
    assert!(dear.is_empty(), "more than 4 ns a unit: {dear:?}");
}
