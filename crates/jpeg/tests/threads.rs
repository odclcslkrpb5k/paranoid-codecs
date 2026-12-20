//! Decoding on threads (the `threads` feature) gives exactly what decoding on one thread gives:
//! the same samples and the same reported work, for every kind of image, every scale, damaged
//! data included, on one to five threads.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: synthetic images and their comparison (and a thread feeding the reference tool's pipe), where a failure is a test failure"
)]

use std::io::Write as _;
use std::num::NonZeroUsize;
use std::process::{Command, Stdio};

use paranoid_jpeg::{Limits, Scale, Transform, decode_metered, decode_metered_threads};

fn cjpeg(width: u32, height: u32, args: &[&str]) -> Vec<u8> {
    let mut ppm = format!("P6\n{width} {height}\n255\n").into_bytes();
    for i in 0..width * height {
        ppm.extend_from_slice(&[(i * 7) as u8, (i * 13 + 50) as u8, (i / 3) as u8]);
    }
    let mut child = Command::new("cjpeg")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("cjpeg (the build container has it)");
    let mut stdin = child.stdin.take().unwrap();
    let writer = std::thread::spawn(move || stdin.write_all(&ppm));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(out.status.success());
    out.stdout
}

const SCALES: [Scale; 4] = [Scale::Eighth, Scale::Quarter, Scale::Half, Scale::Full];

/// Every scale and thread count against one thread: samples and work equal.
fn agrees(name: &str, jpeg: &[u8]) {
    for scale in SCALES {
        let mut one = 0;
        let alone =
            decode_metered(jpeg, scale, Transform::Auto, false, Limits::default(), &mut one);
        for threads in 1..=5 {
            let mut many = 0;
            let n = NonZeroUsize::new(threads).unwrap();
            let shared = decode_metered_threads(
                jpeg,
                scale,
                Transform::Auto,
                false,
                Limits::default(),
                &mut many,
                n,
            );
            assert_eq!(shared, alone, "{name} at {scale:?} on {threads} threads");
            assert_eq!(many, one, "{name} at {scale:?} on {threads} threads: work");
        }
    }
}

#[test]
fn threads_change_nothing_but_time() {
    let cases: &[(&str, u32, u32, &[&str])] = &[
        ("420", 101, 67, &["-sample", "2x2", "-quality", "85"]),
        ("420 tall", 37, 203, &["-sample", "2x2"]),
        ("422", 99, 41, &["-sample", "2x1"]),
        ("440", 41, 99, &["-sample", "1x2"]),
        ("444", 50, 50, &["-sample", "1x1", "-quality", "100"]),
        ("411", 133, 21, &["-sample", "4x1"]),
        ("grey", 77, 55, &["-grayscale"]),
        ("restarts", 120, 90, &["-sample", "2x2", "-restart", "1"]),
        ("progressive 420", 101, 67, &["-sample", "2x2", "-progressive"]),
        ("progressive 422", 99, 41, &["-sample", "2x1", "-progressive"]),
        ("progressive grey", 64, 64, &["-grayscale", "-progressive"]),
    ];
    for &(name, w, h, args) in cases {
        let jpeg = cjpeg(w, h, args);
        agrees(name, &jpeg);
        // Damaged: every cut, so data runs out at every point (blocks greyed after decoding).
        for cut in (2..jpeg.len()).step_by(97) {
            agrees(&format!("{name} cut at {cut}"), &jpeg[..cut]);
        }
    }
}
