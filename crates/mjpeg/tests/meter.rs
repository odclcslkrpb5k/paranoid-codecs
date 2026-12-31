//! The work meter against the clock (docs/plan.md §3): what samples take besides their JPEGs, whose own work is timed by `paranoid-jpeg`. Timed in a
//! release build (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

use paranoid_mjpeg::{Decoder, Limits, Picture};
use std::sync::atomic::AtomicBool;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// A grey JPEG with this in its scan. (Its tables are the usual ones.)
fn grey(width: u16, height: u16, scan: &[u8]) -> Vec<u8> {
    let (high, wide) = (height.to_be_bytes(), width.to_be_bytes());
    let tables = [&[0xFF, 0xD8, 0xFF, 0xDB, 0, 67, 0][..], &[1; 64]].concat();
    let frame = [&[0xFF, 0xC0, 0, 11, 8][..], &high, &wide, &[1, 1, 0x11, 0]].concat();
    [&tables[..], &frame, &[0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 63, 0], scan, &[0xFF, 0xD9]].concat()
}

/// The same in `QuickTime`'s format B, whose bytes of 255 all have to be written in another way.
fn apple(scan: &[u8]) -> Vec<u8> {
    let own = grey(1024, 1024, &[]);
    let parts = [&own[4..71], &own[73..84], &own[86..94]].concat();
    let numbers = [126 + scan.len(), 0, 0, 40, 0, 107, 118, 126];
    let numbers = numbers.map(|own| u32::try_from(own).unwrap().to_be_bytes());
    [&b"\0\0\0\0mjpg"[..], numbers.as_flattened(), &parts, scan].concat()
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let field = grey(1024, 512, &[0x55].repeat(40_000));
    let all = [
        ("fields", field.repeat(2)),
        ("a lone field", field),
        ("bytes that may be markers", grey(1024, 1024, &[0xFF, 0].repeat(1 << 20))),
        ("fill", grey(1024, 1024, &[0xFF].repeat(1 << 21))),
        ("one that never begins", [&[0xFF, 0xD7].repeat(1 << 20)[..], &grey(64, 64, &[])].concat()),
        ("format B", apple(&[0x55].repeat(80_000))),
        ("format B of 255 alone", apple(&[0xFF].repeat(1 << 21))),
    ];
    let go = AtomicBool::new(false);
    for (name, own) in all {
        let high = if name.contains("field") { 1024 } else { 0 };
        let decoder = Decoder::new(Limits::default()).in_film(1024, high);
        let mut best = f64::MAX;
        let mut room: Option<Picture> = None;
        for _ in 0..12 {
            let from = on_processor();
            let picture = decoder.picture_in(&own, &go, room.take()).unwrap();
            best = best.min((on_processor() - from) / picture.work as f64);
            room = Some(picture);
        }
        eprintln!("{name}: {best:.2} ns a unit");
        assert!(best <= 4.0, "{name}: {best:.2} ns a unit");
    }
}
