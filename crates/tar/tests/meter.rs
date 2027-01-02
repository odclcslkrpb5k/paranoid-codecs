//! The work meter against the clock (docs/plan.md §3): archives made to cost much, timed in a release build (the gate runs
//! this file with `--release`). None may take more than 4 nanoseconds a unit.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the reader: built inputs, a clock, and a printed table"
)]

use paranoid_tar::Tar;

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;
/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// An entry of this name, in two pieces, and with this data.
fn entry(prefix: &str, name: &str, mark: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0; 512];
    let size = format!("{:011o}", data.len());
    for (at, bytes) in [
        (0, name.as_bytes()),
        (100, b"0000644\0"),
        (108, b"0001750\0"),
        (116, b"0001751\0"),
        (124, size.as_bytes()),
        (136, b"07256746425\0"),
        (148, b"        "),
        (156, &[mark]),
        (257, b"ustar\x0000"),
        (345, prefix.as_bytes()),
    ] {
        out[at..at + bytes.len()].copy_from_slice(bytes);
    }
    let sum: u32 = out.iter().map(|&b| u32::from(b)).sum();
    out[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    out.extend(data);
    out.resize(out.len().next_multiple_of(512), 0);
    out
}

/// A number of eight digits for each, in an order that is none.
fn mixed(i: usize) -> usize {
    i * 7919 % 99_999_989
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let many = |count: usize, one: &dyn Fn(usize) -> Vec<u8>| {
        (0..count).flat_map(one).collect::<Vec<u8>>()
    };
    let (half, parts) = ("n".repeat(150), "a/".repeat(75));
    let long = "n".repeat(50_000);
    vec![
        ("small entries", many(50_000, &|i| entry("", &format!("{:08}", mixed(i)), b'0', b""))),
        (
            "names that begin alike",
            many(50_000, &|i| entry(&half, &format!("{half:.90}{:08}", mixed(i)), b'0', b"")),
        ),
        (
            "names of many parts",
            many(50_000, &|i| entry(&parts, &format!("{parts:.90}{:08}", mixed(i)), b'0', b"")),
        ),
        (
            "long names",
            many(200, &|i| {
                [
                    entry("", "", b'L', format!("{long}{:08}", mixed(i)).as_bytes()),
                    entry("", "a", b'0', b""),
                ]
                .concat()
            }),
        ),
        (
            "small lines before an entry",
            many(200, &|_| {
                [entry("", "", b'x', &b"5 a=\n".repeat(8000)), entry("", "a", b'0', b"")].concat()
            }),
        ),
        ("zeros behind the end", [entry("", "a", b'0', b""), vec![0; 50_000_000]].concat()),
        ("much data", many(20, &|i| entry("", &i.to_string(), b'0', &[1; 100_000]))),
    ]
}

#[test]
fn units_are_nanoseconds() {
    let mut dearest = (0.0, "");
    for (name, data) in &cases() {
        // Once before the clock runs, so that the memory is there.
        Tar::open(data, u64::MAX).unwrap();
        let (mut units, begin) = (0, on_processor());
        while units < ENOUGH {
            units += Tar::open(data, u64::MAX).unwrap().spent();
        }
        let each = (on_processor() - begin) / units as f64;
        eprintln!("{name:32} {units:>12} units {each:>8.3} ns/unit");
        if each > dearest.0 {
            dearest = (each, name);
        }
    }
    assert!(dearest.0 <= MOST, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
