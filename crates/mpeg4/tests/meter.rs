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

mod made;

use made::real::{self, Real};
use made::{Asked, film};
use paranoid_mpeg4::{Limits, Run};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// The films, each picture cut off after its head, and then these bytes again and again.
fn repeated(asked: Asked, bytes: &[u8], times: usize) -> Vec<Vec<u8>> {
    let mut samples = film(asked);
    for sample in &mut samples {
        let head = sample.windows(4).position(|own| own == [0, 0, 1, 0xB6]).unwrap();
        sample.truncate(head + 9);
        sample.extend(bytes.repeat(times));
    }
    samples
}

/// A name, what is said of the film before if it is of `RealVideo`, and its samples.
type Case = (&'static str, Option<Vec<u8>>, Vec<Vec<u8>>);

fn cases() -> Vec<Case> {
    let plain = Asked { size: (320, 256), kinds: "IPBBPB", ..Asked::default() };
    let all = vec![
        ("frames", film(plain)),
        ("fields", film(Asked { has_fields: true, ..plain })),
        ("quarters", film(Asked { is_quarter: true, ..plain })),
        ("quarters of fields", film(Asked { is_quarter: true, has_fields: true, ..plain })),
        ("turned", film(Asked { kinds: "ISSSS", warp: (3, 3), skips: 1, ..plain })),
        ("turned, and between", film(Asked { kinds: "ISBSB", warp: (2, 0), ..plain })),
        ("weights", film(Asked { weights: 2, ..plain })),
        ("packets", film(Asked { has_packets: true, ..plain })),
        ("told apart", film(Asked { is_apart: true, is_two_way: true, ..plain })),
        ("nothing said of most", film(Asked { skips: 1, ..plain })),
        ("keys", film(Asked { kinds: "IIII", ..plain })),
        ("small", film(Asked { size: (16, 32), kinds: "IPBBPBBPBBPBBPBB", ..plain })),
        ("nothing at all", repeated(plain, &[], 0)),
        ("noughts", repeated(plain, &[0], 60_000)),
        ("ones", repeated(plain, &[0xFF], 60_000)),
        ("fillings", repeated(plain, &[0b0000_0000, 0b1000_0000, 0b0100_0000], 20_000)),
        (
            "packets of nothing",
            repeated(Asked { has_packets: true, ..plain }, &[0, 0, 0x80, 0x12], 20_000),
        ),
        ("headers only", vec![[0, 0, 1, 0xB3].repeat(50_000); 4]),
        ("colours only", vec![[0, 0, 1, 0xB5, 0x8D, 0xFF, 0xFF, 0xFF].repeat(30_000); 4]),
    ];
    all.into_iter().map(|(name, samples)| (name, None, samples)).collect()
}

/// Films of `RealVideo`, with what is said of them before.
fn cases_of_real() -> Vec<Case> {
    let second = Real {
        seed: 5,
        size: (320, 256),
        kinds: "IPBBPB",
        version: 0x2020_1002,
        has_long: true,
        other: None,
    };
    let first = Real { kinds: "IPPPP", version: 0x1000_3001, ..second };
    let film = |name, asked| {
        let (setup, samples) = real::film(asked);
        (name, Some(setup), samples)
    };
    // Each picture as so many pieces of the same: its first head and then these bytes.
    let again = |name, asked, bytes: &[u8], count: u8| {
        let (setup, mut samples) = real::film(asked);
        for sample in &mut samples {
            let start = usize::from(sample[0]) * 8 + 9;
            let mut own = sample[start..start + 5].to_vec();
            own.extend(bytes.repeat(40_000 / usize::from(count)));
            *sample = vec![count - 1];
            for at in 0..usize::from(count) {
                sample.extend([1, 0, 0, 0]);
                sample.extend(u32::try_from(at * own.len()).unwrap().to_le_bytes());
            }
            sample.extend(own.repeat(count.into()));
        }
        (name, Some(setup), samples)
    };
    vec![
        film("RealVideo 1", first),
        film("RealVideo 2", second),
        film("RealVideo 2, small", Real { size: (16, 32), kinds: "IPBBPBBPBBPBBP", ..second }),
        again("RealVideo 1, noughts", first, &[0], 200),
        again("RealVideo 1, ones", first, &[0xFF], 200),
        again("RealVideo 2, noughts", second, &[0], 200),
        again("RealVideo 2, ones", second, &[0xFF], 200),
        again("RealVideo 2, one piece", second, &[0xFF], 1),
        again("RealVideo 2, anything", second, &[0x5A, 0x93, 0xC6, 0x2D, 0x71], 100),
    ]
}

/// All of a film: its units.
fn read((_, setup, samples): &Case) -> u64 {
    let mut run = match setup {
        Some(own) => Run::real(Limits::default(), own).unwrap(),
        None => Run::new(Limits::default()),
    };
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

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    for case in cases().into_iter().chain(cases_of_real()) {
        let name = case.0;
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
                units = read(&case);
                let times = (ENOUGH / units).max(1);
                let start = on_processor();
                for _ in 0..times {
                    units = read(&case);
                }
                best = best.min((on_processor() - start) / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:26} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
