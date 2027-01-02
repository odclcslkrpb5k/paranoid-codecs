//! The work meter against the clock (docs/plan.md §3), as for PNG: every class of input, ordinary and
//! hostile, timed in a release build (the gate runs this file with `--release`). None may take more than 4
//! nanoseconds a unit.
#![expect(
    clippy::unwrap_used,
    clippy::as_conversions,
    clippy::indexing_slicing,
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::arithmetic_side_effects,
    clippy::print_stderr,
    clippy::disallowed_methods,
    reason = "a test timing the decoder: built inputs, a clock, and a printed table"
)]

#[path = "../../../tools/on-processor.rs"]
mod clock;
#[expect(dead_code, reason = "this file does not run the reference decoder")]
mod common;
mod scattered;

use clock::Clock;
use paranoid_webp::{Limits, decode_metered};
use scattered::scattered;
use std::process::Command;

/// A picture of 1024 by 1024: noise, a shade, or one colour, made a WebP so.
fn made(kind: usize, how: &str) -> Vec<u8> {
    let mut picture = b"P6\n1024 1024\n255\n".to_vec();
    let mut noise = 0x9E37_79B9u32;
    for i in 0..1usize << 20 {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        let shade = [(i >> 11) as u8, (i >> 2) as u8, (i >> 13) as u8];
        picture.extend(match kind {
            0 => [noise as u8, (noise >> 8) as u8, (noise >> 16) as u8],
            1 => shade,
            2 => shade.map(|v| v.wrapping_add(noise as u8 & 7)),
            _ => [9, 9, 9],
        });
    }
    let mut command = Command::new("cwebp");
    command.arg("-quiet").args(how.split_whitespace()).args(["-o", "-", "--", "-"]);
    common::run(&mut command, &picture).unwrap()
}

#[test]
fn every_class_of_input_costs_about_the_same_per_unit() {
    if cfg!(debug_assertions) {
        // Timing means nothing unoptimised: the gate's "work meters" step runs this in release.
        return;
    }
    // An image of many squares and next to no data; and codes for many parts, over and over.
    let known = |name: &str| std::fs::read(format!("/opt/webp-tests/{name}")).unwrap();
    let mut classes = vec![
        ("noise, lossless", made(0, "-lossless -m 1")),
        ("noise, lossy", made(0, "-q 100")),
        ("shades, lossless", made(1, "-lossless")),
        ("shades and noise, lossless", made(2, "-lossless -m 6")),
        ("shades and noise, lossy", made(2, "-q 80")),
        ("shades and noise, poor", made(2, "-q 5 -f 100")),
        ("one colour, lossless", made(3, "-lossless")),
        ("one colour, lossy", made(3, "-q 50")),
        ("simple smoothing", made(2, "-q 60 -nostrong -f 80")),
        ("all transforms", known("dual_transform.webp")),
        ("the largest cache", known("color_cache_bits_11.webp")),
        ("alpha", known("alpha_filter_3_method_1.webp")),
        ("codes in many places", scattered(2048, 4090)),
        ("codes in some places", scattered(1024, 300)),
    ];
    let small = made(2, "-q 80 -resize 16 16");
    classes.push(("small", small));
    let mut slow = Vec::new();
    for (name, data) in &classes {
        let (mut best, mut units) = (f64::MAX, 0);
        for _ in 0..5 {
            let start = Clock::now();
            let image = std::hint::black_box(decode_metered(data, Limits::default(), &mut units));
            best = best.min(start.elapsed().as_nanos() as f64);
            assert!(image.unwrap().complete, "{name}");
        }
        let ns = best / units as f64;
        eprintln!("{name:32} {units:>12} units {ns:>8.3} ns/unit");
        if ns > 4.0 {
            slow.push(format!("{name}: {ns:.3} ns/unit"));
        }
    }
    assert!(slow.is_empty(), "{slow:?}");
}
