//! The work meter against the clock (docs/plan.md §3): files made to cost much, timed in a release build (the gate runs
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

use paranoid_7z::{Limits, SevenZip};

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;
/// The most nanoseconds that a unit may take.
const MOST: f64 = 4.0;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// An archive of this head, and this packed data before it.
fn archive(packed: &[u8], head: &[u8]) -> Vec<u8> {
    let sum = |data: &[u8]| paranoid_inflate::crc32(&[data]).to_le_bytes();
    let begin =
        [&(packed.len() as u64).to_le_bytes()[..], &(head.len() as u64).to_le_bytes(), &sum(head)]
            .concat();
    [&b"7z\xBC\xAF\x27\x1C\0\x04"[..], &sum(&begin), &begin, packed, head].concat()
}

/// A number in nine bytes.
fn number(own: usize) -> Vec<u8> {
    [&[255][..], &(own as u64).to_le_bytes()].concat()
}

/// A list of files without data, with these names.
fn files(names: &[String]) -> Vec<u8> {
    let units: Vec<u8> = names
        .iter()
        .flat_map(|name| name.encode_utf16().chain([0]))
        .flat_map(u16::to_le_bytes)
        .collect();
    let none = vec![255; names.len().div_ceil(8)];
    let about = [
        &[14][..],
        &number(none.len()),
        &none,
        &[17],
        &number(units.len() + 1),
        &[0],
        &units,
        &[0],
    ]
    .concat();
    [&[5][..], &number(names.len()), &about].concat()
}

fn cases() -> Vec<(&'static str, Vec<u8>)> {
    let many = |name: fn(u32) -> String| files(&(0..50_000).map(name).collect::<Vec<_>>());
    let folders = |one: &[u8], packed: usize| {
        // So many blocks, each of nothing.
        let sizes =
            [vec![6, 0], number(20_000 * packed), vec![9], vec![0; 20_000 * packed], vec![0]]
                .concat();
        let unpacked = vec![0; 20_000 * usize::from(one[0])];
        let all = [
            &[1, 4][..],
            &sizes,
            &[7, 11],
            &number(20_000),
            &[0],
            &one.repeat(20_000),
            &[12],
            &unpacked,
            &[0, 0, 0],
        ]
        .concat();
        archive(b"", &all)
    };
    // 7 steps of differences behind each other, over 300 KB.
    let steps = [&[8][..], &[0x21, 3, 1, 0].repeat(8), &[0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7]]
        .concat();
    let size = number(300_000);
    let long = [
        &[1, 4, 6, 0, 1, 9][..],
        &size,
        &[0, 7, 11, 1, 0],
        &steps,
        &[12],
        &size.repeat(8),
        &[0, 0, 5, 1, 17, 5, 0, b'a', 0, 0, 0, 0, 0],
    ]
    .concat();
    vec![
        ("LZMA", include_bytes!("lzma.bin").to_vec()),
        ("deflate", include_bytes!("deflate.bin").to_vec()),
        ("BCJ2", include_bytes!("bcj2.bin").to_vec()),
        (
            "files with long names",
            archive(
                b"",
                &[&[1][..], &many(|i| format!("a long name that all begin with {i}")), &[0]]
                    .concat(),
            ),
        ),
        (
            "files with short names",
            archive(b"", &[&[1][..], &many(|_| String::new()), &[0]].concat()),
        ),
        ("files in order", archive(b"", &[&[1][..], &many(|i| format!("{i:08}")), &[0]].concat())),
        ("blocks", folders(&[1, 1, 0], 1)),
        ("blocks of many steps", folders(&steps, 1)),
        ("eight steps", archive(&[1; 300_000], &long)),
    ]
}

#[test]
fn units_are_nanoseconds() {
    let mut dearest = (0.0, "");
    for (name, data) in &cases() {
        let limits = Limits { max_output: usize::MAX, max_work: u64::MAX };
        let run = || {
            let archive = SevenZip::open(data, limits).unwrap();
            (0..archive.blocks().min(1000)).map(|at| archive.block(at, limits).spent).sum::<u64>()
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
    assert!(dearest.0 <= MOST, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
