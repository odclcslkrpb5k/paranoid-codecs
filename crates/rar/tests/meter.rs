//! The work meter against the clock (docs/plan.md §3): files made to cost much, timed in a release build (the gate runs
//! this file with `--release`). None may take more than 4 nanoseconds a unit.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the reader: built inputs, a clock, and a printed table"
)]

mod made;

use made::{archive, block, file, old_archive, old_file};
use paranoid_rar::{Limits, Rar};

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;
/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// Files of RAR 5 without data.
fn names(name: fn(u32) -> String) -> Vec<u8> {
    archive(&(0..50_000).map(|at| file(&name(at), 0, 0, b"")).collect::<Vec<_>>())
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    // A table without codes, in seven bytes.
    let tables = block(&[0xFE, 0, 0x01, 0x7F, 0x7F, 0x7F, 0x7F], 8, false, true).repeat(5000);
    // A model of 256 MB, and hardly anything for it.
    let model = old_archive(&[old_file(
        "a",
        false,
        30,
        0,
        &[&[0x80 | 0x20 | 5, 255][..], &[90; 40]].concat(),
    )]);
    vec![
        ("ARM", include_bytes!("arm.bin").to_vec()),
        ("solid", include_bytes!("solid.bin").to_vec()),
        ("a model", include_bytes!("old.bin").to_vec()),
        ("a program with filters", include_bytes!("old-filter.bin").to_vec()),
        ("many copies", include_bytes!("old-tables.bin").to_vec()),
        ("the longest copies", made::long(&[])),
        ("differences", made::long(&[1; 20])),
        ("differences in 32 lots", made::long(&[32; 20])),
        ("tables", archive(&[file("a", 1 << 7, 1, &tables)])),
        ("a large model", model),
        ("files with long names", names(|at| format!("a long name that all begin with {at}"))),
        ("files with short names", names(|_| String::from("a"))),
        ("files in order", names(|at| format!("{at:08}"))),
    ]
}

#[test]
fn units_are_nanoseconds() {
    let mut dearest = (0.0, "");
    for (name, data) in &cases() {
        let limits = Limits { max_output: usize::MAX, max_work: u64::MAX };
        let run = || {
            let archive = Rar::open(&[data], limits).unwrap();
            (0..archive.blocks()).map(|at| archive.block(at, limits).spent).sum::<u64>()
                + archive.spent()
        };
        // Once before the clock runs, so that the memory is there.
        run();
        let (mut units, begin) = (0, on_processor());
        while units < ENOUGH {
            units += run();
        }
        let each = (on_processor() - begin) / units as f64;
        eprintln!("{name:32} {units:>12} units {each:>8.3} ns/unit");
        if each > dearest.0 {
            dearest = (each, name);
        }
    }
    assert!(dearest.0 <= MOST, "{dearest:?}");
}
