//! The work meter against the clock (docs/plan.md §3): archives made to cost much, timed in a release build (the gate runs
//! this file with `--release`). None may take more than 4 nanoseconds a unit.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the reader: built inputs, a clock, and a printed table"
)]

mod common;

use common::{File, end, end64, file, parts, stored, zip};
use paranoid_zip::{Archive, Meter, Ordinary, Rules};

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;
/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// An archive of these, however many they are.
fn large(files: &[File]) -> Vec<u8> {
    let (mut out, mut directory, mut count) = (vec![], vec![], 0u64);
    for some in files.chunks(10_000) {
        let (entries, listed, number) = parts(some);
        // The places in the directory are from the beginning of these.
        let mut at = 0;
        for f in some {
            let mut one =
                listed[at..][..46 + f.name.len() + f.extra[1].len() + f.comment.len()].to_vec();
            at += one.len();
            let place = u32::from_le_bytes(one[42..46].try_into().unwrap()) + out.len() as u32;
            one[42..46].copy_from_slice(&place.to_le_bytes());
            directory.extend(one);
        }
        out.extend(entries);
        count += u64::from(number);
    }
    let start = out.len() as u64;
    out.extend(directory);
    let long = end64(count, start, out.len() as u64);
    out.extend([long, end(u16::MAX, u32::MAX, u32::MAX)].concat());
    out
}

/// Names that begin alike, in an order that is none.
fn names(count: usize, letters: usize) -> Vec<File> {
    (0..count)
        .map(|i| stored(&format!("{}{:08}", "n".repeat(letters), i * 7919 % 99_999_989), b""))
        .collect()
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let text: Vec<u8> =
        (0..300_000u32).flat_map(|i| (i.wrapping_mul(i) / 7).to_string().into_bytes()).collect();
    // Extra fields of four bytes, as many as there can be.
    let fields = File {
        extra: [[2, 0x99, 0, 0].repeat(16_000), [2, 0x99, 0, 0].repeat(16_000)],
        ..stored("a", b"")
    };
    let times = File { extra: [vec![], [0x55, 0x54, 0, 0].repeat(16_000)], ..stored("a", b"") };
    let parted = |i: usize| stored(&format!("{}{i:04}", "a/".repeat(2000)), b"");
    let empty = |i: usize| stored(&format!("{}{i:04}", "/".repeat(4000)), b"");
    let mut ends = zip(&[stored("a", b"")]);
    ends.extend(b"PK\x05\x06".repeat(20_000));
    ends.extend(end(0, 0, 0));
    vec![
        ("small entries", large(&names(100_000, 0))),
        ("names that begin alike", large(&names(20_000, 400))),
        ("long names", large(&names(400, 60_000))),
        ("names of many parts", large(&(0..2000).map(parted).collect::<Vec<_>>())),
        ("names of parts with nothing", large(&(0..2000).map(empty).collect::<Vec<_>>())),
        ("extra fields", zip(&vec![fields; 40])),
        ("extra fields of times", zip(&vec![times; 40])),
        ("many ends", ends),
        ("packed data", zip(&[file("a", &text)])),
        ("data of zeros", zip(&[file("a", &vec![0; 10_000_000])])),
        ("data that is not packed", zip(&[stored("a", &text)])),
    ]
}

#[test]
fn units_are_nanoseconds() {
    let mut dearest = (0.0, "");
    for (name, data) in &cases() {
        for (way, rules) in [("ordinary", None), ("strict", Some(Rules::Epub))] {
            let run = || {
                let mut meter = Meter::new(u64::MAX);
                if let Some(rules) = rules {
                    // Refused files count too: what was done by then was charged.
                    if let Ok(archive) = Archive::open(data, rules, &mut meter) {
                        for entry in archive.entries() {
                            Archive::read(entry, usize::MAX, &mut meter).unwrap();
                        }
                    }
                } else {
                    for item in Ordinary::open(data, &mut meter).unwrap().items() {
                        Ordinary::read(item, usize::MAX, &mut meter).unwrap();
                    }
                }
                meter.used()
            };
            // Once before the clock runs, so that the memory is there.
            if run() < 10_000 {
                continue;
            }
            let (mut units, begin) = (0, on_processor());
            while units < ENOUGH {
                units += run();
            }
            let each = (on_processor() - begin) / units as f64;
            eprintln!("{name:32} {way:10} {units:>12} units {each:>8.3} ns/unit");
            if each > dearest.0 {
                dearest = (each, name);
            }
        }
    }
    assert!(dearest.0 <= MOST, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
