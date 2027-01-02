//! The work meter against the clock (docs/plan.md §3): data made to cost much, timed in a release build (the gate runs
//! this file with `--release`). None may take more than 4 nanoseconds a unit.

#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the reader: made inputs, a clock, and a printed table"
)]

use paranoid_ppmd::{RarModel, RarRange, Settings};

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;
/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// Reads until there is no more, or the data is at odds with the model; then a new model goes on, up to 5 of them.
fn units(data: &[u8], settings: Settings) -> u64 {
    let (mut range, mut spent) = (RarRange::new(data), 0);
    for _ in 0..5 {
        let mut model = RarModel::new(settings, u64::MAX).unwrap();
        while range.read() < data.len() && model.byte(&mut range).is_ok() {}
        spent += model.take_work();
    }
    spent
}

#[test]
fn units_are_nanoseconds() {
    let mut state = 1u32;
    let noise: Vec<u8> = (0..100_000)
        .map(|_| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) as u8
        })
        .collect();
    // What is likely takes few bits: many bytes from little.
    let likely = vec![0; 3000];
    let mut dearest = (0.0, "");
    for (name, data, order, memory) in [
        ("noise, little memory", &noise, 64, 1 << 12),
        ("noise, more memory", &noise, 6, 1 << 20),
        ("noise, much memory", &noise, 16, 1 << 25),
        ("likely, little memory", &likely, 64, 1 << 12),
        ("likely, much memory", &likely, 64, 1 << 25),
        ("a model alone", &vec![255; 8], 2, 1 << 28),
    ] {
        let settings = Settings { order, memory };
        // Once before the clock runs, so that the memory is there.
        units(data, settings);
        let (mut all, begin) = (0, on_processor());
        while all < ENOUGH {
            all += units(data, settings);
        }
        let each = (on_processor() - begin) / all as f64;
        eprintln!("{name:32} {all:>12} units {each:>8.3} ns/unit");
        if each > dearest.0 {
            dearest = (each, name);
        }
    }
    assert!(dearest.0 <= MOST, "{dearest:?}");
}
