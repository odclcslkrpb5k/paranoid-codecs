//! Conformance with libjpeg-turbo (docs/plan.md §4.2): JPEGs made by `cjpeg` from synthetic
//! images, in every configuration that matters to a decoder, decoded by `djpeg` and by us at all
//! four scales; the samples must be equal, every one.
//!
//! The tools run in the build container (Dockerfile: libjpeg-turbo-progs), through pipes only,
//! on images this test makes: never on untrusted data.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_possible_wrap,
    reason = "a test: synthetic images and their comparison (and a thread feeding the reference tool's pipe), where a failure is a test failure"
)]

use paranoid_jpeg::{Limits, Scale, Transform, decode};
use std::io::Write as _;
use std::process::{Command, Stdio};

/// A deterministic test image, `channels` 1 or 3: smooth gradients (DC and low frequencies),
/// edges (high frequencies) and noise (photo-like entropy), from a fixed seed.
fn synthetic(width: u32, height: u32, channels: u32, seed: u32) -> Vec<u8> {
    let mut state = seed.wrapping_mul(2_654_435_761).wrapping_add(1);
    let mut noise = || {
        // xorshift32.
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state % 41) as i32 - 20
    };
    let mut out = Vec::with_capacity((width * height * channels) as usize);
    for y in 0..height {
        for x in 0..width {
            for c in 0..channels {
                let fx = f64::from(x) / f64::from(width.max(1));
                let fy = f64::from(y) / f64::from(height.max(1));
                let wave = ((fx * (3.0 + f64::from(c)) + fy * 2.0) * std::f64::consts::PI).sin();
                let base = 128.0 + 90.0 * wave * (1.0 - fy) + 40.0 * (fx - 0.5);
                let edge = if (x / 7 + y / 5 + c) % 3 == 0 { 35 } else { 0 };
                let v = base as i32 + edge + noise();
                out.push(v.clamp(0, 255) as u8);
            }
        }
    }
    out
}

/// Runs `tool` with `args`, feeding it `input`; its standard output.
fn pipe(tool: &str, args: &[&str], input: &[u8]) -> Vec<u8> {
    pipe_allowing(tool, args, input, &[0])
}

/// As [`pipe`], accepting the exit statuses in `ok` (djpeg exits 2 after a warning, such as a
/// premature end of data).
fn pipe_allowing(tool: &str, args: &[&str], input: &[u8], ok: &[i32]) -> Vec<u8> {
    let mut child = Command::new(tool)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap_or_else(|e| panic!("cannot run {tool} (the build container has it): {e}"));
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap().unwrap();
    assert!(
        out.status.code().is_some_and(|c| ok.contains(&c)),
        "{tool} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

/// A PNM's header and samples.
fn pnm(width: u32, height: u32, channels: u32, samples: &[u8]) -> Vec<u8> {
    let magic = if channels == 1 { "P5" } else { "P6" };
    let mut out = format!("{magic}\n{width} {height}\n255\n").into_bytes();
    out.extend_from_slice(samples);
    out
}

/// The samples of a binary PNM (P5 or P6), and its size.
fn parse_pnm(data: &[u8]) -> (u32, u32, Vec<u8>) {
    let mut fields = Vec::new();
    let mut at = 2;
    while fields.len() < 3 {
        while data[at].is_ascii_whitespace() {
            at += 1;
        }
        let start = at;
        while !data[at].is_ascii_whitespace() {
            at += 1;
        }
        fields.push(std::str::from_utf8(&data[start..at]).unwrap().parse::<u32>().unwrap());
    }
    (fields[0], fields[1], data[at + 1..].to_vec())
}

/// One encoder configuration.
struct Case {
    width: u32,
    height: u32,
    channels: u32,
    args: &'static [&'static str],
}

const CASES: &[Case] = &[
    // The common photo layout, baseline and progressive, at sizes that are and are not whole MCUs.
    Case { width: 64, height: 48, channels: 3, args: &["-sample", "2x2", "-quality", "90"] },
    Case { width: 101, height: 67, channels: 3, args: &["-sample", "2x2", "-quality", "85"] },
    Case { width: 101, height: 67, channels: 3, args: &["-sample", "2x2", "-progressive"] },
    Case {
        width: 77,
        height: 53,
        channels: 3,
        args: &["-sample", "2x2", "-progressive", "-quality", "97"],
    },
    // Every other sampling layout libjpeg-turbo handles: 4:2:2, 4:4:0, 4:4:4, 4:1:1.
    Case { width: 99, height: 41, channels: 3, args: &["-sample", "2x1"] },
    Case { width: 41, height: 99, channels: 3, args: &["-sample", "1x2"] },
    Case { width: 50, height: 50, channels: 3, args: &["-sample", "1x1", "-quality", "100"] },
    Case { width: 133, height: 21, channels: 3, args: &["-sample", "4x1"] },
    Case { width: 99, height: 41, channels: 3, args: &["-sample", "2x1", "-progressive"] },
    // Restart intervals, in rows of MCUs and in MCUs, sequential and progressive.
    Case { width: 120, height: 90, channels: 3, args: &["-sample", "2x2", "-restart", "1"] },
    Case { width: 120, height: 90, channels: 3, args: &["-sample", "2x2", "-restart", "3b"] },
    Case {
        width: 120,
        height: 90,
        channels: 3,
        args: &["-sample", "2x2", "-restart", "2b", "-progressive"],
    },
    // Greyscale, RGB with no colour transform, optimised Huffman tables, a low quality.
    Case { width: 73, height: 55, channels: 1, args: &["-grayscale"] },
    Case { width: 73, height: 55, channels: 1, args: &["-grayscale", "-progressive"] },
    Case { width: 45, height: 30, channels: 3, args: &["-rgb"] },
    Case {
        width: 87,
        height: 61,
        channels: 3,
        args: &["-sample", "2x2", "-optimize", "-quality", "20"],
    },
    // Tiny images: a single pixel, a single row, a single block.
    Case { width: 1, height: 1, channels: 3, args: &["-sample", "2x2"] },
    Case { width: 37, height: 1, channels: 3, args: &["-sample", "2x2"] },
    Case { width: 8, height: 8, channels: 1, args: &["-grayscale"] },
    // Chroma exactly two samples wide, where libjpeg-turbo replicates instead of filtering
    // (fancy upsampling needs more than two), and three; and a factor of 3, replicated.
    Case { width: 4, height: 4, channels: 3, args: &["-sample", "2x1"] },
    Case { width: 3, height: 5, channels: 3, args: &["-sample", "2x2"] },
    Case { width: 6, height: 6, channels: 3, args: &["-sample", "2x2"] },
    Case { width: 48, height: 16, channels: 3, args: &["-sample", "3x1"] },
    Case { width: 47, height: 25, channels: 3, args: &["-sample", "3x2", "-progressive"] },
];

#[test]
fn every_configuration_decodes_as_libjpeg_turbo_does_at_every_scale() {
    let mut checked = 0;
    for (i, case) in CASES.iter().enumerate() {
        let image = synthetic(case.width, case.height, case.channels, u32::try_from(i).unwrap());
        let jpeg = pipe("cjpeg", case.args, &pnm(case.width, case.height, case.channels, &image));
        for scale in [Scale::Eighth, Scale::Quarter, Scale::Half, Scale::Full] {
            let ratio = format!("{}/8", scale.eighths());
            let reference = pipe("djpeg", &["-scale", &ratio, "-pnm"], &jpeg);
            let (rw, rh, expected) = parse_pnm(&reference);
            let ours = decode(&jpeg, scale, Transform::Auto, false, Limits::default())
                .unwrap_or_else(|e| panic!("case {i} {:?} at {ratio}: {e}", case.args));
            assert!(ours.complete, "case {i} at {ratio}: incomplete");
            let size = ours.raster.size();
            assert_eq!(
                (size.width(), size.height()),
                (rw, rh),
                "case {i} {:?} at {ratio}: size",
                case.args
            );
            let got = ours.raster.samples();
            if got != expected.as_slice() {
                let differing = got.iter().zip(&expected).filter(|(a, b)| a != b).count();
                let worst =
                    got.iter().zip(&expected).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                let first = got.iter().zip(&expected).position(|(a, b)| a != b).unwrap_or(0);
                panic!(
                    "case {i} {:?} at {ratio} ({rw}x{rh}): {differing} of {} samples differ, by up to {worst}; the first at sample {first}",
                    case.args,
                    got.len()
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, CASES.len() * 4);
}

/// A real photo: a phone's own encoder, 4000x2250, 4:2:0 (fixtures/PROVENANCE).
static PHOTO: &[u8] = include_bytes!("../../../fixtures/photo-bacon.jpg");

#[test]
fn a_real_photo_decodes_as_libjpeg_turbo_does_at_every_scale() {
    for scale in [Scale::Eighth, Scale::Quarter, Scale::Half, Scale::Full] {
        let ratio = format!("{}/8", scale.eighths());
        let (rw, rh, expected) = parse_pnm(&pipe("djpeg", &["-scale", &ratio, "-pnm"], PHOTO));
        let ours = decode(PHOTO, scale, Transform::Auto, false, Limits::default()).unwrap();
        assert!(ours.complete);
        let size = ours.raster.size();
        assert_eq!((size.width(), size.height()), (rw, rh), "at {ratio}");
        let differing = ours.raster.samples().iter().zip(&expected).filter(|(a, b)| a != b).count();
        assert_eq!(differing, 0, "at {ratio}: {differing} samples differ");
        assert_eq!(ours.raster.samples().len(), expected.len());
    }
}

/// A sequential JPEG cut short decodes as libjpeg-turbo decodes it: what the data reached, and
/// mid-grey from the MCU after the one it ran out in. (Progressive is not compared: libjpeg
/// smooths blocks whose coefficients are incomplete, which this decoder does not.)
#[test]
fn a_truncated_sequential_jpeg_decodes_as_libjpeg_turbo_does() {
    let configs: &[&[&str]] =
        &[&["-sample", "2x2"], &["-sample", "2x1", "-restart", "2b"], &["-grayscale"]];
    for (i, args) in configs.iter().enumerate() {
        let image = synthetic(96, 64, 3, u32::try_from(i).unwrap() + 100);
        let jpeg = pipe("cjpeg", args, &pnm(96, 64, 3, &image));
        // Cut at a third and two thirds of the file, with and without an EOI appended.
        for cut in [jpeg.len() / 3, jpeg.len() * 2 / 3] {
            for eoi in [false, true] {
                let mut data = jpeg[..cut].to_vec();
                if eoi {
                    data.extend_from_slice(&[0xFF, 0xD9]);
                }
                for scale in [Scale::Eighth, Scale::Half, Scale::Full] {
                    let ratio = format!("{}/8", scale.eighths());
                    let reference =
                        pipe_allowing("djpeg", &["-scale", &ratio, "-pnm"], &data, &[0, 2]);
                    let (_, _, expected) = parse_pnm(&reference);
                    let ours =
                        decode(&data, scale, Transform::Auto, false, Limits::default()).unwrap();
                    assert!(!ours.complete);
                    let differing =
                        ours.raster.samples().iter().zip(&expected).filter(|(a, b)| a != b).count();
                    assert_eq!(
                        differing, 0,
                        "{args:?} cut at {cut}, EOI {eoi}, at {ratio}: {differing} samples differ"
                    );
                }
            }
        }
    }
}
