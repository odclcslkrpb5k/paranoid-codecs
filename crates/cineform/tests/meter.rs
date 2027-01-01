//! The work meter against the clock (docs/plan.md §3): every kind of picture, and pictures whose data is made to be dear, timed in a release build
//! (the gate runs this file with `--release`). None may take more than 4 nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::cast_precision_loss,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

use paranoid_cineform::{Decoder, Limits};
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

/// A picture of noise.
fn made(name: &str, size: &str, how: &str) -> Vec<u8> {
    let to = format!("{}/cfm-{}-{name}.cf", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let source = format!("testsrc2=s={size}:r=25,noise=alls=60:allf=t");
    let ended = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y", "-f", "lavfi", "-i", &source, "-frames:v", "1"])
        .args(["-c:v", "cfhd"])
        .args(how.split(' '))
        .args(["-f", "rawvideo"])
        .arg(&to)
        .status()
        .unwrap();
    assert!(ended.success(), "{how}");
    let film = std::fs::read(&to).unwrap();
    std::fs::remove_file(&to).unwrap();
    film
}

/// The same, with the codes of its bands turned into these bytes again and again.
fn filled(own: &[u8], bytes: &[u8]) -> Vec<u8> {
    let mut own = own.to_vec();
    let mut is_code = false;
    let mut next = bytes.iter().cycle();
    for four in own.as_chunks_mut::<4>().0 {
        if *four == [0, 56, 0, 0] {
            is_code = false;
        }
        if is_code {
            four.fill_with(|| *next.next().unwrap());
        }
        if *four == [0, 55, 0, 0] {
            is_code = true;
        }
    }
    own
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    let size = "640x360";
    let plain = made("a", size, "-pix_fmt yuv422p10le -quality film3+");
    let all = [
        ("least", made("b", size, "-pix_fmt yuv422p10le -quality low")),
        ("most", plain.clone()),
        ("alpha", made("c", size, "-pix_fmt gbrap12le -quality film3+")),
        // Ones; numbers by lot; the longest codes; nothing but noughts, one at a time.
        ("ones", filled(&plain, &[0b1010_1010])),
        ("by lot", filled(&plain, &[0x9E, 0x37, 0x79, 0xB9, 0x7F, 0x4A, 0x7C, 0x15, 0xF3])),
        ("longest", filled(&plain, &[0xFF])),
        ("noughts", filled(&plain, &[0])),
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
                    let _own = std::hint::black_box(decoder.picture(&own, 0, &go));
                }
                best = best.min((on_processor() - start) / times as f64);
            }
        }
        let ns = best / units as f64;
        eprintln!("{name:16} {units:>12} units {ns:>8.3} ns/unit");
        assert!(ns <= 4.0, "{name}: {ns:.3} ns/unit");
    }
}
