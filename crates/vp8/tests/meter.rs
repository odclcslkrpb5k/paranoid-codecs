//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
#[path = "vpx/lots.rs"]
mod made;
mod vpx;

use clock::Clock;
use made::{Lot, Seen, frame};
use paranoid_vp8::{Limits, Run};
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use vpx::{Asked, Drawn, film};

/// Films, ordinary and hostile.
fn films() -> Vec<(String, Vec<Vec<u8>>)> {
    let plain = Asked {
        drawn: Drawn::Waves,
        size: (400, 304),
        coarse: 30,
        count: 6,
        by: (3, 1),
        more: "-lag-in-frames 6 -auto-alt-ref 1 -cpu-used 0",
    };
    let mut all = Vec::new();
    for (drawn, coarse) in [
        (Drawn::Waves, 30),
        (Drawn::Waves, 50),
        (Drawn::Noise, 0),
        (Drawn::Noise, 30),
        (Drawn::Screen, 20),
        (Drawn::Soft, 50),
    ] {
        let asked = Asked { drawn, coarse, ..plain };
        all.push((format!("{drawn:?} {coarse}"), film(asked)));
    }
    let one = "-lag-in-frames 0 -cpu-used 5";
    // All kinds of squares, vectors and numbers there are, and every way of filtering: the worst that is there to be read and made.
    // (Where there are few bytes a part ends early, where there are many they are not all read.)
    for (version, each) in [(0, 400), (0, 100), (0, 30), (1, 100), (2, 100), (3, 100)] {
        for seed in 0..3 {
            let mut lot = Lot::new(seed);
            let of = |at| frame(&mut lot, at == 0, version, (400, 304), &mut Seen::default(), each);
            all.push((format!("by lot {version} {each} {seed}"), (0..5).map(of).collect()));
        }
    }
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
