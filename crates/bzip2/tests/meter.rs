//! The work meter against the clock (docs/plan.md §3): files made to cost much, timed in a release build (the gate runs
//! this file with `--release`). None may take more than 4 nanoseconds a unit.

#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the reader: built inputs, a clock, and a printed table"
)]

use paranoid_bzip2::{Limits, unpack};

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;
/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("text", include_bytes!("blocks.bin").to_vec()),
        ("noise", include_bytes!("noise.bin").to_vec()),
        ("runs", include_bytes!("runs.bin").to_vec()),
        ("small files", include_bytes!("small.bin").repeat(3000)),
        ("files with nothing", b"BZh9\x17\x72\x45\x38\x50\x90\0\0\0\0".repeat(50_000)),
        ("a large block of noise", include_bytes!("large.bin").to_vec()),
        ("zeros", include_bytes!("zeros.bin").to_vec()),
    ]
}

#[test]
fn units_are_nanoseconds() {
    let mut dearest = (0.0, "");
    for (name, data) in &cases() {
        // Once before the clock runs, so that the memory is there.
        let limits = Limits { max_output: usize::MAX, max_work: u64::MAX };
        assert_eq!(unpack(data, limits).problem, None);
        let (mut units, begin) = (0, on_processor());
        while units < ENOUGH {
            units += unpack(data, limits).spent;
        }
        let each = (on_processor() - begin) / units as f64;
        eprintln!("{name:32} {units:>12} units {each:>8.3} ns/unit");
        if each > dearest.0 {
            dearest = (each, name);
        }
    }
    assert!(dearest.0 <= MOST, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
