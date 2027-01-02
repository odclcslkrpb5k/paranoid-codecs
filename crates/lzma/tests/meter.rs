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

use paranoid_lzma::{Error, Limits, unpack_xz};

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
    // The head of a file with LZMA2 alone, without a checksum of what is unpacked; its index is not there.
    let small = include_bytes!("small.bin");
    let head = |chunks: &[u8]| [&small[..24], chunks].concat();
    // Chunks that begin all anew with each of their few bytes: 4 bits of literals.
    let anew = [0xE0, 0, 0, 0, 5, 4, 0, 0, 0, 0, 0, 0];
    vec![
        ("text", include_bytes!("text.bin").to_vec()),
        ("noise, text and zeros", include_bytes!("noise.bin").to_vec()),
        ("SHA-256", include_bytes!("sha.bin").repeat(100)),
        ("differences", include_bytes!("delta.bin").repeat(100)),
        ("small files", small.repeat(5000)),
        ("chunks that begin anew", head(&anew.repeat(20_000))),
        ("chunks as they are", head(&[1, 0, 0, b'x'].repeat(50_000))),
    ]
}

#[test]
fn units_are_nanoseconds() {
    let mut dearest = (0.0, "");
    for (name, data) in &cases() {
        // Once before the clock runs, so that the memory is there.
        let limits = Limits { max_output: usize::MAX, max_work: u64::MAX };
        // (Some have no end: what comes before it is measured all the same.)
        assert!(matches!(unpack_xz(data, limits).problem, None | Some(Error::CutShort)), "{name}");
        let (mut units, begin) = (0, on_processor());
        while units < ENOUGH {
            units += unpack_xz(data, limits).spent;
        }
        let each = (on_processor() - begin) / units as f64;
        eprintln!("{name:32} {units:>12} units {each:>8.3} ns/unit");
        if each > dearest.0 {
            dearest = (each, name);
        }
    }
    assert!(dearest.0 <= MOST, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
