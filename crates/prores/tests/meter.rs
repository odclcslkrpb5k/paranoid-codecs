//! The work meter against the clock (docs/plan.md §3): every kind of picture, and pictures whose data is made to be dear, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

use paranoid_prores::{Decoder, Limits};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

/// How many units each case is timed for, at least.
const ENOUGH: u64 = 20_000_000;

/// How long this thread has had a processor, in nanoseconds: whatever else runs on the machine does not count.
fn on_processor() -> f64 {
    let own = std::fs::read_to_string("/proc/thread-self/schedstat").unwrap();
    own.split(' ').next().unwrap().parse().unwrap()
}

/// The first picture of a film of noise, 640 by 360.
fn made(name: &str, how: &str) -> Vec<u8> {
    let to = format!("{}/prm-{}-{name}.mov", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let source = "testsrc2=s=640x360,noise=alls=60:allf=t";
    let ended = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", source, "-frames:v", "1"])
        .args(["-c:v", "prores_ks"])
        .args(how.split(' '))
        .arg(&to)
        .status()
        .unwrap();
    assert!(ended.success(), "{how}");
    let film = std::fs::read(&to).unwrap();
    std::fs::remove_file(&to).unwrap();
    let at = film.windows(4).position(|own| own == b"icpf").unwrap() - 4;
    let size = u32::from_be_bytes(*film[at..].first_chunk().unwrap()) as usize;
    film[at..at + size].to_vec()
}

/// The same, with the data of most slices turned into these bytes again and again.
fn filled(own: &[u8], bytes: &[u8]) -> Vec<u8> {
    let mut own = own.to_vec();
    // (Well past the headers and the table of slices.)
    let from = own.len() / 8;
    for (to, from) in own[from..].iter_mut().zip(bytes.iter().cycle()) {
        *to = *from;
    }
    own
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let plain = made("a", "-profile:v 3 -pix_fmt yuv422p10le");
    let all = [
        ("proxy", made("b", "-profile:v 0 -pix_fmt yuv422p10le")),
        ("fields", made("c", "-profile:v 3 -pix_fmt yuv422p10le -flags +ildct")),
        ("4:4:4", made("d", "-profile:v 5 -pix_fmt yuv444p10le")),
        ("with alpha", made("e", "-profile:v 4 -pix_fmt yuva444p10le -alpha_bits 16")),
        ("small slices", made("f", "-profile:v 3 -pix_fmt yuv422p10le -mbs_per_slice 1")),
        ("noughts", filled(&plain, &[0])),
        ("ones", filled(&plain, &[0xFF])),
        ("by turns", filled(&plain, &[0xAA])),
        ("mixed", filled(&plain, &[0x93, 0x4E, 0xD1, 0x68, 0xB4])),
        ("high quality", plain),
    ];
    let decoder = Decoder::new(Limits::default());
    let go = AtomicBool::new(false);
    for (name, own) in all {
        let units = decoder.work(&own).unwrap();
        let mut best = f64::MAX;
        // What is too dear is timed again after a pause: the machine may have been busy with something else.
        for round in 0..6 {
            if round > 0 {
                if best / units as f64 <= 4.0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(400));
            }
            for _ in 0..3 {
                let times = (ENOUGH / units).max(1);
                let start = on_processor();
                for _ in 0..times {
                    let _own = std::hint::black_box(decoder.picture(&own, &go));
                }
                best = best.min((on_processor() - start) / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:16} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
