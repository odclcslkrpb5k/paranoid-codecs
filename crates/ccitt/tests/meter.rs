//! The work meter against the clock (docs/plan.md §3), as for the other codecs: every class of
//! input, ordinary and hostile, timed in a release build (the gate runs this file with
//! `--release`); none may cost more than 4 nanoseconds a unit. (There is no lower bound: a bit is
//! charged as a code of its own, and long codes and fill cost less.)
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
mod common;

use clock::Clock;
use common::{encode, page, styles};
use paranoid_ccitt::{Coding, Error, Limits, Params, decode_metered};

/// The best of five decodes: nanoseconds a unit, and the units.
fn per_unit(data: &[u8], params: Params) -> (f64, u64) {
    let (mut best, mut units) = (f64::MAX, 0);
    for _ in 0..5 {
        units = 0;
        let start = Clock::now();
        let result = decode_metered(data, params, Limits::default(), &mut units);
        best = best.min(start.elapsed().as_nanos() as f64);
        assert!(!matches!(result, Err(Error::WorkLimit | Error::OutOfMemory)), "{result:?}");
    }
    (best / units as f64, units)
}

#[test]
fn no_class_of_input_costs_more_than_it_is_charged() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let bare = |coding, columns, rows| Params {
        coding,
        columns,
        rows,
        byte_align: false,
        lsb_first: false,
    };
    let (g3, g4) = (Coding::Group3, Coding::Group4);
    let mut classes: Vec<(String, Vec<u8>, Params)> = Vec::new();
    for coding in [g3, Coding::Group3TwoD, g4] {
        let s = *styles()
            .iter()
            .find(|s| s.coding == coding && s.end_of_block && !s.byte_align)
            .unwrap();
        for (kind, what) in [(2, "noise"), (4, "print"), (0, "white"), (1, "black")] {
            let data = encode(&page(kind, 1728, 1000, 1), s).0;
            classes.push((format!("{coding:?}, {what}"), data, s.params(1728, None)));
        }
    }
    // A row a bit, each as the one above: white, a pixel wide and as wide as may be.
    let ones = vec![0xFF; 1 << 17];
    classes.push(("1 048 576 rows of a pixel".into(), ones.clone(), bare(g4, 1, None)));
    classes.push(("white rows, 100 000 wide".into(), vec![0xFF; 250], bare(g4, 100_000, None)));
    // Every pixel a changing element, and each row the same again.
    let s = *styles().iter().find(|s| s.coding == g4 && !s.end_of_block && !s.byte_align).unwrap();
    let stripes: Vec<bool> = (0..4096).map(|x| x % 2 == 0).collect();
    let data = encode(&vec![stripes; 2000], s).0;
    classes.push(("4096 changes a row".into(), data, bare(g4, 4096, Some(2000))));
    // Fill, end-of-line codes with no rows, and rows that are damaged at once.
    let long = 1 << 20;
    classes.push(("nothing but fill".into(), vec![0; long], bare(g3, 1728, None)));
    let pairs: Vec<u8> = [0x00, 0x1F, 0x00, 0x80].repeat(long / 4);
    classes.push(("damaged rows".into(), pairs, bare(g3, 1728, Some(100_000))));
    let two: Vec<u8> = [0x00, 0x10, 0x01, 0xF0].repeat(long / 4);
    classes.push(("empty rows".into(), two, bare(g3, 16, None)));
    // Runs of no pixels: white 0 (00110101) and black 0 (0000110111), for ever.
    let nothing: Vec<u8> = "001101010000110111"
        .repeat(4 << 16)
        .as_bytes()
        .chunks(8)
        .map(|bits| bits.iter().fold(0, |v, &b| v << 1 | u8::from(b == b'1')))
        .collect();
    classes.push(("runs of nothing".into(), nothing, bare(g3, 1728, None)));
    // Make-up codes for ever: 2560 (000000011111), never ended.
    let longest: Vec<u8> = [0x01, 0xF0, 0x1F].repeat(long / 3);
    classes.push(("make-up codes".into(), longest, bare(g3, 1728, None)));
    let mut dearest = (0.0, String::new());
    for (name, data, params) in classes {
        let (mut ns, units) = per_unit(&data, params);
        // What is too dear is timed again after a while: it stays so, unless it was the machine that was busy.
        for _ in 0..6 {
            if ns <= 4.0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(400));
            ns = ns.min(per_unit(&data, params).0);
        }
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        if ns > dearest.0 {
            dearest = (ns, name);
        }
    }
    assert!(dearest.0 <= 4.0, "{}: {:.3} ns/unit", dearest.1, dearest.0);
}
