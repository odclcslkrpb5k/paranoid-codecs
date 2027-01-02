//! The work meter against the clock (docs/plan.md §3): files made to cost much, timed in a release build (the gate runs
//! this file with `--release`). None may take more than 4 nanoseconds a unit.

#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the reader: built inputs, a clock, and a printed table"
)]

use paranoid_zstd::{Limits, unpack};

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;
/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// A frame of these blocks (kind, size, content), with a window of 128 KB.
fn frame(blocks: &[(u32, usize, Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![0x28, 0xB5, 0x2F, 0xFD, 0, 7 << 3];
    for (i, (kind, size, content)) in blocks.iter().enumerate() {
        let word =
            u32::from(i + 1 == blocks.len()) | kind << 1 | u32::try_from(*size).unwrap() << 3;
        out.extend(&word.to_le_bytes()[..3]);
        out.extend(content);
    }
    out
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("text", include_bytes!("text.bin").to_vec()),
        ("fast text", include_bytes!("fast.bin").to_vec()),
        ("long text", include_bytes!("long.bin").to_vec()),
        ("noise and zeros", include_bytes!("noise.bin").to_vec()),
        ("one byte", frame(&vec![(1, 128 << 10, vec![b'x']); 200])),
        ("as it is", frame(&vec![(0, 100_000, vec![b'x'; 100_000]); 20])),
        ("blocks with nothing", frame(&vec![(0, 0, vec![]); 50_000])),
        ("frames with nothing", frame(&[(0, 0, vec![])]).repeat(50_000)),
        ("small files", include_bytes!("small.bin").repeat(20_000)),
        ("frames to pass over", [0x50, 0x2A, 0x4D, 0x18, 0, 0, 0, 0].repeat(50_000)),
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
