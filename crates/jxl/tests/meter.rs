//! The work meter against the clock (docs/plan.md §3): every kind of data there is, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
mod enc;

use clock::Clock;
use enc::Kind;
use paranoid_jxl::{Limits, Way, decode_metered};
use std::time::Duration;

fn cases() -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for (kind, more) in [
        (Kind::Rgb, "-d 0.1"),
        (Kind::Rgb, "-d 1"),
        (Kind::Rgb, "-d 1 -e 1"),
        (Kind::Rgb, "-d 15 --epf=3"),
        (Kind::Rgb, "-d 2 --resampling=8"),
        (Kind::Rgb, "-d 1 -p"),
        (Kind::Rgb, "-d 3 --photon_noise_iso=6400"),
        (Kind::Rgb, "-d 4 -e 9 --dots=1 --patches=1"),
        (Kind::Rgb, "-d 1 -m 1"),
        (Kind::Rgb, "-d 0 -e 1"),
        (Kind::Rgb, "-d 0 -e 2"),
        (Kind::Rgb, "-d 0 -e 7"),
        (Kind::Rgb, "-d 0 -e 9 -E 3"),
        (Kind::Rgb, "-d 0 -R 1"),
        (Kind::Rgba, "-d 0"),
        (Kind::Rgba, "-d 1 --premultiply=1"),
        (Kind::Grey, "-d 0"),
        (Kind::GreyAlpha, "-d 1"),
        (Kind::Few, "-d 0"),
        (Kind::Float, "-d 0"),
        (Kind::Deep, "-d 1 -x color_space=RGB_D65_202_Rel_PeQ"),
        (Kind::Deep, "-d 0 -x color_space=RGB_D65_202_Rel_HLG"),
        (Kind::Deep, "-d 1 -x color_space=RGB_EER_SRG_Rel_g0.4545455"),
        (Kind::Jpeg("-sample 2x2"), "-j 1"),
        (Kind::Jpeg("-sample 1x1 -quality 100"), "-j 1"),
    ] {
        all.push((format!("{kind:?} {more}"), enc::file(kind, (400, 300), more)));
    }
    for more in ["-d 0", "-d 1", "-d 1 --progressive_dc=1"] {
        all.push((format!("one pixel {more}"), enc::file(Kind::Rgba, (1, 1), more)));
    }
    let (_, whole) = all.first().cloned().unwrap_or_default();
    // Refused at once; and in boxes of a byte each.
    all.push(("nothing".to_owned(), vec![0; 100]));
    all.push(("the beginning".to_owned(), whole.get(..12).unwrap_or_default().to_vec()));
    let mut boxed = b"\0\0\0\x0CJXL \r\n\x87\n".to_vec();
    for byte in &whole {
        boxed.extend_from_slice(b"\0\0\0\x0Djxlp\0\0\0\0");
        boxed.push(*byte);
    }
    all.push(("many boxes".to_owned(), boxed));
    all
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    for (name, data) in cases() {
        let (mut best, mut units) = (f64::MAX, 0);
        // What is too dear is timed again after a while: the machine may have been busy with something else.
        for round in 0..6 {
            if round > 0 {
                if best / units as f64 <= 4.0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            for _ in 0..3 {
                let start = Clock::now();
                let _image = std::hint::black_box(decode_metered(
                    &data,
                    Way::default(),
                    None,
                    Limits::default(),
                    &mut units,
                ));
                best = best.min(start.elapsed().as_nanos() as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:50} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
