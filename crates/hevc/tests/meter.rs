//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::indexing_slicing,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
mod x265;

use clock::Clock;
use paranoid_hevc::{Limits, Run, cut, decode_metered, units};
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use x265::{Asked, Drawn, moving, stream};

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for (drawn, coarse) in [
        (Drawn::Noise, 0),
        (Drawn::Noise, 4),
        (Drawn::Noise, 20),
        (Drawn::Waves, 1),
        (Drawn::Waves, 40),
        (Drawn::Screen, 1),
        (Drawn::Screen, 20),
    ] {
        for (layout, depth) in [(0, 8), (1, 8), (2, 12), (3, 10)] {
            let asked = Asked { drawn, size: (400, 300), layout, depth, coarse, more: "" };
            all.push((format!("{drawn:?} {coarse} {layout} {depth}"), stream(asked)));
        }
    }
    for more in [
        "--lossless",
        "--max-tu-size 4 --ctu 16 --tu-intra-depth 3 --rd 6",
        "--max-tu-size 4 --ctu 16 --tskip",
        "--scaling-list default --aq-mode 3 --qg-size 8",
        "--ctu 16 --slices 8",
        "--ctu 64 --min-cu-size 32",
    ] {
        for coarse in [6, 32] {
            let asked =
                Asked { drawn: Drawn::Noise, size: (400, 300), layout: 3, depth: 10, coarse, more };
            all.push((format!("{more} {coarse}"), stream(asked)));
        }
    }
    all
}

/// The units of a film for which this is so are there so many times, and no longer than this.
fn repeated(
    samples: &[Vec<u8>],
    is: impl Fn(u8) -> bool,
    times: usize,
    most: usize,
) -> Vec<Vec<u8>> {
    let own = |sample: &Vec<u8>| {
        let mut out = Vec::new();
        for unit in units(sample) {
            let is_meant = is(unit[0] >> 1);
            for _ in 0..if is_meant { times } else { 1 } {
                out.extend([0, 0, 1]);
                out.extend(&unit[..if is_meant { most.min(unit.len()) } else { unit.len() }]);
            }
        }
        out
    };
    samples.iter().map(own).collect()
}

/// Films, ordinary and hostile.
fn films() -> Vec<(String, Vec<Vec<u8>>)> {
    let split = |asked, count| -> Vec<Vec<u8>> {
        cut(&moving(asked, count, (3, 1))).map(<[u8]>::to_vec).collect()
    };
    let plain =
        Asked { drawn: Drawn::Waves, size: (400, 304), layout: 1, depth: 8, coarse: 24, more: "" };
    let mut all = Vec::new();
    for (drawn, coarse, depth, layout, more) in [
        (Drawn::Waves, 24, 8, 1, "--bframes 3"),
        (Drawn::Waves, 40, 10, 1, "--bframes 4 --weightb"),
        (Drawn::Noise, 4, 8, 1, "--bframes 3"),
        // The smallest blocks there are, each of two pictures.
        (Drawn::Noise, 30, 8, 1, "--ctu 16 --min-cu-size 8 --rect --amp --rd 6 --bframes 3"),
        (Drawn::Waves, 12, 12, 3, "--ctu 16 --min-cu-size 8 --rect --rd 6 --bframes 3 --weightb"),
        (Drawn::Screen, 20, 8, 3, "--bframes 3 --tskip"),
    ] {
        let asked = Asked { drawn, layout, depth, coarse, more, ..plain };
        all.push((format!("film {drawn:?} {coarse} {depth} {more}"), split(asked, 8)));
    }
    let some = split(Asked { size: (72, 64), more: "--bframes 3", ..plain }, 8);
    let is_slice = |own: u8| own < 32;
    let is_header = |own: u8| (32..35).contains(&own);
    for (what, samples) in [
        ("slices again and again", repeated(&some, is_slice, 40, usize::MAX)),
        ("their headers only", repeated(&some, is_slice, 10_000, 16)),
        ("parameters again and again", repeated(&some, is_header, 4_000, usize::MAX)),
        ("no slices", repeated(&some, is_slice, 0, 0)),
        ("empty units", vec![[0, 0, 1, 2, 1].repeat(50_000); 4]),
        ("messages", vec![[0, 0, 1, 78, 1, 1, 1, 0x80].repeat(30_000); 4]),
        ("still", split(Asked { size: (1920, 1088), coarse: 51, ..plain }, 4)),
        ("still, small", split(Asked { size: (72, 64), coarse: 51, ..plain }, 60)),
    ] {
        all.push((what.to_owned(), samples));
    }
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

/// The headers of all pictures of a film, as others that decode it want them.
fn told(samples: &[Vec<u8>]) -> u64 {
    let mut run = Run::new(Limits::default());
    let mut units = 0;
    for sample in samples {
        let _said = run.push(sample);
        units += run.spent();
    }
    for (at, sample) in samples.iter().enumerate() {
        let _own = std::hint::black_box(run.coded(at, sample));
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
    for (name, data) in cases() {
        let units: Vec<&[u8]> = units(&data).collect();
        timed(&name, &|| {
            let mut work = 0;
            let _image = std::hint::black_box(decode_metered(&units, Limits::default(), &mut work));
            work
        });
    }
    for (name, samples) in films() {
        timed(&name, &|| read(&samples));
        timed(&format!("headers of {name}"), &|| told(&samples));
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
