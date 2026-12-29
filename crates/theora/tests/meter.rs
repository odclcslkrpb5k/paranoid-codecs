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
#[path = "made/lots.rs"]
mod lots;
mod made;

use clock::Clock;
use lots::{Kind, Maker};
use made::{Asked, Drawn, film};
use paranoid_theora::Limits;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// Films, ordinary and hostile.
fn films() -> Vec<(String, Vec<Vec<u8>>)> {
    let plain = Asked {
        drawn: Drawn::Waves,
        size: (400, 304),
        colours: "yuv420p",
        good: 6,
        count: 6,
        by: (3, 1),
        more: "-g 100",
    };
    let mut all = Vec::new();
    for (drawn, good, colours) in [
        (Drawn::Waves, 6, "yuv420p"),
        (Drawn::Waves, 0, "yuv422p"),
        (Drawn::Noise, 10, "yuv420p"),
        (Drawn::Noise, 5, "yuv444p"),
        (Drawn::Screen, 8, "yuv444p"),
        (Drawn::Soft, 1, "yuv420p"),
    ] {
        let asked = Asked { drawn, colours, good, ..plain };
        all.push((format!("{drawn:?} {good} {colours}"), film(asked)));
    }
    // All kinds of blocks, vectors and numbers there are: the worst that is there to be read and made.
    for (colours, many) in
        [(0, 2), (3, 2), (0, 5), (3, 5), (0, 40), (3, 40), (3, 1000), (0, 0), (3, 0)]
    {
        for seed in 0..3 {
            let kind = Kind { squares: (25, 19), colours, many };
            let (mut maker, mut packets) = Maker::new(seed, kind);
            packets.extend((0..5).map(|at| maker.frame(at == 0)));
            all.push((format!("by lot {colours} {many} {seed}"), packets));
        }
    }
    let still = Asked { size: (1920, 1088), good: 0, count: 4, by: (0, 0), ..plain };
    all.push(("still".to_owned(), film(still)));
    let mut small = film(Asked { size: (16, 16), ..plain });
    let samples = small.split_off(3);
    small.extend(samples.iter().cycle().take(600).cloned());
    all.push(("small".to_owned(), small));
    all
}

/// All of a film: its units of work.
fn read(packets: &[Vec<u8>]) -> u64 {
    let mut run = made::run(packets, Limits::default());
    let samples = &packets[3..];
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
