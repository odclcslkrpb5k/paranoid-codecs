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

use made::{Asked, film};
use paranoid_mpeg2::{Limits, Run};
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// The headers of a film, and one of these slices for each row, again and again.
fn repeated(asked: Asked, slice: &[u8], times: usize) -> Vec<Vec<u8>> {
    let mut samples = film(asked);
    for sample in &mut samples {
        let first = sample.windows(4).position(|own| own == [0, 0, 1, 1]).unwrap();
        sample.truncate(first);
        for time in 0..times {
            sample.extend([0, 0, 1, 1 + u8::try_from(time % 4).unwrap()]);
            sample.extend(slice);
        }
    }
    samples
}

fn cases() -> Vec<(&'static str, Vec<Vec<u8>>)> {
    let plain = Asked { size: (320, 256), kinds: "IPBBPB", ..Asked::default() };
    let one = Asked { is_two: false, fields: 0, ..plain };
    vec![
        ("frames", film(Asked { fields: 0, ..plain })),
        ("fields", film(Asked { fields: 1, ..plain })),
        ("4:2:2", film(Asked { chroma: 2, ..plain })),
        ("4:4:4", film(Asked { chroma: 3, ..plain })),
        ("MPEG-1", film(one)),
        ("nothing said of most", film(Asked { skips: 1, ..plain })),
        ("keys", film(Asked { kinds: "IIII", ..plain })),
        ("rough", film(Asked { kinds: "DDDD", ..one })),
        ("small", film(Asked { size: (16, 32), kinds: "IPBBPBBPBBPBBPBB", ..plain })),
        ("no slices", repeated(plain, &[], 0)),
        ("empty slices", repeated(plain, &[], 30_000)),
        ("slices of nothing", repeated(plain, &[0xFF; 60], 3_000)),
        ("one slice again and again", repeated(plain, &[0x12, 0x34, 0x56, 0x78], 20_000)),
        ("headers only", vec![[0, 0, 1, 0xB8].repeat(50_000); 4]),
        ("weights only", vec![[0, 0, 1, 0xB5, 0x37, 0xFF, 0xFF, 0xFF].repeat(30_000); 4]),
    ]
}

/// All of a film: its units.
fn read(samples: &[Vec<u8>]) -> u64 {
    let mut run = Run::new(Limits::default());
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
    for (name, samples) in cases() {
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
                units = read(&samples);
                let times = (ENOUGH / units).max(1);
                let start = on_processor();
                for _ in 0..times {
                    units = read(&samples);
                }
                best = best.min((on_processor() - start) / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:26} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
