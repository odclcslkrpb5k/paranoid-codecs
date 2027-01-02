//! The work meter against the clock (docs/plan.md §3): files made to cost much, timed in a release build (the gate runs
//! this file with `--release`). None may take more than 4 nanoseconds a unit.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the reader: built inputs, a clock, and a printed table"
)]

use paranoid_gzip::{Limits, unpack};

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;
/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// A member with nothing but this data.
fn member(text: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1F, 0x8B, 8, 0, 0, 0, 0, 0, 0, 3];
    out.extend(miniz_oxide::deflate::compress_to_vec(text, 6));
    out.extend(paranoid_inflate::crc32(&[text]).to_le_bytes());
    out.extend(u32::try_from(text.len()).unwrap().to_le_bytes());
    out
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let text: Vec<u8> =
        (0..300_000u32).flat_map(|i| (i.wrapping_mul(i) / 7).to_string().into_bytes()).collect();
    let noise: Vec<u8> = (0..1_000_000u32)
        .map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()[3] ^ i.to_le_bytes()[1])
        .collect();
    // A remark of a million bytes.
    let mut remark = vec![0x1F, 0x8B, 8, 16, 0, 0, 0, 0, 0, 3];
    remark.resize(1_000_000, b'x');
    remark.push(0);
    remark.extend(&member(b"a")[10..]);
    vec![
        ("text", member(&text)),
        ("zeros", member(&vec![0; 10_000_000])),
        ("noise", member(&noise)),
        ("members with nothing", member(b"").repeat(50_000)),
        ("small members", member(b"hello, hello").repeat(50_000)),
        ("a long remark", remark),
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
