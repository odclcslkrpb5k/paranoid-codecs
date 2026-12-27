//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::indexing_slicing,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
mod vpx;

use clock::Clock;
use paranoid_vp9::{Limits, Run};
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use vpx::{Asked, Drawn, film};

/// What is stored of each frame after its headers (they are shorter than `head`) is by chance: all kinds of blocks and vectors there are, and many numbers.
fn by_chance(samples: &[Vec<u8>], head: usize, long: usize) -> Vec<Vec<u8>> {
    let mut chance = 0x9E37_79B9u32;
    let mut byte = || {
        chance ^= chance << 13;
        chance ^= chance >> 17;
        chance ^= chance << 5;
        chance.to_le_bytes()[1]
    };
    let one = |own: &Vec<u8>| {
        let mut own: Vec<u8> = own.iter().copied().take(head).collect();
        own.extend((0..long).map(|_| byte()));
        // (Not to be taken for the end of a sample with several frames.)
        own.push(0);
        own
    };
    samples.iter().map(one).collect()
}

/// Films, ordinary and hostile.
fn films() -> Vec<(String, Vec<Vec<u8>>)> {
    let plain = Asked {
        drawn: Drawn::Waves,
        size: (400, 304),
        layout: 0,
        depth: 8,
        coarse: 30,
        count: 6,
        by: (3, 1),
        more: "-lag-in-frames 6 -auto-alt-ref 1 -cpu-used 2",
    };
    let mut all = Vec::new();
    for (drawn, coarse, depth, layout) in [
        (Drawn::Waves, 30, 8, 0),
        (Drawn::Waves, 50, 10, 0),
        (Drawn::Waves, 10, 12, 3),
        (Drawn::Noise, 0, 8, 0),
        (Drawn::Noise, 30, 8, 3),
        (Drawn::Noise, 5, 12, 3),
        (Drawn::Screen, 20, 8, 3),
        (Drawn::Screen, 20, 8, 1),
    ] {
        let asked = Asked { drawn, layout, depth, coarse, ..plain };
        all.push((format!("{drawn:?} {coarse} {depth} {layout}"), film(asked)));
    }
    let one = "-lag-in-frames 0 -cpu-used 5";
    for (layout, depth) in [(0, 8), (3, 8), (3, 12)] {
        let some = film(Asked { more: one, layout, depth, ..plain });
        for long in [1000, 20_000, 200_000] {
            all.push((format!("by chance {layout} {depth} {long}"), by_chance(&some, 300, long)));
        }
    }
    all.push(("without loss".to_owned(), film(Asked { coarse: 0, more: "-lossless 1", ..plain })));
    all.push((
        "still".to_owned(),
        film(Asked { size: (1920, 1080), coarse: 63, count: 4, by: (0, 0), more: one, ..plain }),
    ));
    all.push((
        "small".to_owned(),
        film(Asked { size: (16, 16), coarse: 63, count: 60, more: one, ..plain }),
    ));
    let tiny = film(Asked { size: (1, 1), more: one, ..plain });
    all.push(("one sample".to_owned(), tiny.iter().cycle().take(600).cloned().collect()));
    all
}

/// All of a film: its units of work.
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
    for (name, samples) in films() {
        timed(&name, &|| read(&samples));
    }
}

/// Fails if each unit of work takes too long.
fn timed(name: &str, one: &dyn Fn() -> u64) {
    /// So many units take some 10 ms: the time a thread has had is not told more finely.
    const ENOUGH: u64 = 1 << 22;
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
            units = one();
            let times = (ENOUGH / units).max(1);
            let start = Clock::now();
            for _ in 0..times {
                units = one();
            }
            best = best.min(start.elapsed().as_nanos() as f64 / times as f64);
        }
    }
    let ns = best / units as f64;
    eprintln!("{name:80} {units:>12} units {ns:>8.3} ns/unit");
    assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
}
