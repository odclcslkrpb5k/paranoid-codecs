//! The work meter against the clock (docs/plan.md §3), as for the other codecs: every class of
//! input, ordinary and hostile, timed in a release build (the gate runs this file with
//! `--release`); none may cost more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
#[expect(dead_code, reason = "this file does not read with libtiff")]
mod common;

use clock::Clock;
use common::{Entry, Form, Spec, Values, file, plain, samples, with, write};
use paranoid_tiff::{Error, Limits, decode_metered};

/// The best of five decodes: nanoseconds a unit, and the units.
fn per_unit(data: &[u8]) -> (f64, u64) {
    let (mut best, mut units) = (f64::MAX, 0);
    for _ in 0..5 {
        units = 0;
        let start = Clock::now();
        let result = decode_metered(data, Limits::default(), &mut units);
        best = best.min(start.elapsed().as_nanos() as f64);
        assert!(!matches!(result, Err(Error::WorkLimit | Error::OutOfMemory)), "{result:?}");
    }
    (best / units as f64, units)
}

/// A page whose `count` strips or tiles are all the same few bytes, given once.
fn shared(fields: Vec<Entry>, count: usize, bytes: &[u8]) -> Vec<u8> {
    let tiled = fields.iter().any(|(tag, _)| *tag == 322);
    let (at, len) = if tiled { (324, 325) } else { (273, 279) };
    let form = Form { little: true, big: false };
    // The first chunk of a file made here lies at byte 8.
    let data = file(form, &[(fields, vec![bytes.to_vec(); count])], true);
    let offsets: Vec<u8> =
        (0..count).flat_map(|i| ((8 + i * bytes.len()) as u32).to_le_bytes()).collect();
    let place = data.windows(offsets.len()).position(|w| w == offsets).unwrap();
    let mut data = data;
    for offset in data.iter_mut().skip(place).take(offsets.len()).collect::<Vec<_>>().chunks_mut(4)
    {
        for (to, from) in offset.iter_mut().zip(8u32.to_le_bytes()) {
            **to = from;
        }
    }
    assert!(at < len);
    data
}

#[test]
fn no_class_of_input_costs_more_than_it_is_charged() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let mut classes: Vec<(String, Vec<u8>)> = Vec::new();
    let page = |bits: usize, count: usize, keys: &[&str]| {
        let spec = Spec {
            width: 1024,
            height: 1024,
            bits,
            samples: count,
            keys: keys.iter().map(|&k| k.to_owned()).collect(),
        };
        write(&spec, &samples(1024 * 1024 * count, bits, 9)).unwrap()
    };
    for keys in [
        &["compression=1", "photometric=2"][..],
        &["compression=32773", "photometric=2", "rows=16"],
        &["compression=5", "photometric=2", "predictor=2", "rows=16"],
        &["compression=8", "photometric=2", "predictor=2", "tile=256"],
        &["compression=7", "photometric=6", "h=2", "v=2", "tile=256"],
        &["compression=1", "photometric=2", "planar=2", "rows=1"],
        &["compression=5", "photometric=2", "tile=16"],
    ] {
        classes.push((keys.join(" "), page(8, 3, keys)));
    }
    classes.push(("16 bits, associated alpha".into(), page(16, 4, &["photometric=2", "extra=1"])));
    classes.push(("16-bit palette".into(), page(16, 1, &["photometric=3"])));
    classes.push(("1-bit palette".into(), page(1, 1, &["photometric=3"])));
    classes.push(("Group 4".into(), page(1, 1, &["photometric=0", "compression=4"])));
    let short = |v| Values::Short(vec![v]);
    // 65 536 strips of a pixel in each compression, all of them the same bytes.
    for (compression, bytes) in [
        (1u16, &[7u8][..]),
        (5, &[0x80, 0x01, 0xE0, 0x40]),
        (8, &[0x78, 0x01, 0x63, 0x07, 0x00, 0x00, 0x08, 0x00, 0x08]),
        (32773, &[0, 7]),
        (4, &[0x80]),
        (7, &[0xFF, 0xD8, 0xFF, 0xD9]),
    ] {
        let bits = if compression == 4 { 1 } else { 8 };
        let fields =
            with(with(plain(1, 65_536, &[bits], 1), 278, short(1)), 259, short(compression));
        classes.push((
            format!("65 536 strips of a pixel, compression {compression}"),
            shared(fields, 65_536, bytes),
        ));
    }
    // Tiles far larger than the page, of nothing.
    let huge = |compression| {
        let fields = with(with(plain(1, 1, &[8, 8, 8], 2), 322, short(8192)), 323, short(8192));
        with(fields, 259, short(compression))
    };
    let run: Vec<u8> = [0x81, 0].repeat(8192 * 8192 * 3 / 128);
    classes.push(("a tile of 64 MP for a pixel".into(), shared(huge(32773), 1, &run)));
    // Directories and entries.
    let reduced = with(plain(1, 1, &[8], 1), 254, Values::Long(vec![1]));
    let form = Form { little: true, big: false };
    classes.push((
        "4000 reduced pages".into(),
        file(form, &vec![(reduced, vec![vec![1]]); 4000], true),
    ));
    let mut many = plain(1, 1, &[8], 1);
    many.extend((0..60_000).map(|_| (40_000, short(1))));
    classes.push(("60 000 fields".into(), file(form, &[(many, vec![vec![1]])], true)));
    let mut dearest = (0.0, String::new());
    for (name, data) in classes {
        let (ns, units) = per_unit(&data);
        eprintln!("{name:66} {units:>11} units {ns:>7.3} ns/unit");
        if ns > dearest.0 {
            dearest = (ns, name);
        }
    }
    assert!(dearest.0 <= 4.0, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
