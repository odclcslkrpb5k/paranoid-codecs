//! Conformance with libjpeg-turbo (docs/plan.md §4.2): JPEGs made by `cjpeg` from synthetic
//! images, in every configuration that matters to a decoder, decoded by `djpeg` and by us at all
//! four scales; the samples must be equal, every one.
//!
//! The tools run in the build container (Dockerfile: libjpeg-turbo-progs), through pipes only,
//! on images this test makes: never on untrusted data.
#![expect(
    clippy::unwrap_used,
    clippy::unwrap_in_result,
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

/// Ours against djpeg's at every scale, for a file both must call whole.
fn equals_djpeg(name: &str, jpeg: &[u8]) {
    for scale in [Scale::Eighth, Scale::Quarter, Scale::Half, Scale::Full] {
        let ratio = format!("{}/8", scale.eighths());
        let (_, _, expected) = parse_pnm(&pipe("djpeg", &["-scale", &ratio, "-pnm"], jpeg));
        let ours = decode(jpeg, scale, Transform::Auto, false, Limits::default()).unwrap();
        assert!(ours.complete, "{name} at {ratio}: incomplete");
        assert_eq!(ours.raster.samples().len(), expected.len(), "{name} at {ratio}");
        let differing = ours.raster.samples().iter().zip(&expected).filter(|(a, b)| a != b).count();
        assert_eq!(differing, 0, "{name} at {ratio}: {differing} samples differ");
    }
}

/// A segment: its marker, length and payload.
fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len() + 2).unwrap().to_be_bytes();
    [&[0xFF, marker], &len[..], payload].concat()
}

/// `jpeg` with `bytes` put in at `at`.
fn inserted(jpeg: &[u8], at: usize, bytes: &[u8]) -> Vec<u8> {
    [&jpeg[..at], bytes, &jpeg[at..]].concat()
}

/// A quantisation table redefined once a component's first scan has begun changes nothing for
/// that component, and everything for one not yet begun (T.81 B.2.4.1; libjpeg's
/// `latch_quant_tables`). Until 2026-12-21 the tables at the end of the file were used for every
/// component of a progressive image.
#[test]
fn a_table_redefined_between_scans_changes_only_components_not_yet_begun() {
    let ppm = pnm(77, 53, 3, &synthetic(77, 53, 3, 9));
    // Each component in a scan of its own; and a progressive image, all of whose components begin
    // in the first scan.
    let script = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("separate-scans-{}", std::process::id()));
    std::fs::write(&script, "0;\n1;\n2;\n").unwrap();
    let separate = pipe("cjpeg", &["-sample", "2x2", "-scans", script.to_str().unwrap()], &ppm);
    std::fs::remove_file(&script).unwrap();
    let progressive = pipe("cjpeg", &["-sample", "2x2", "-progressive"], &ppm);
    for (name, jpeg, least) in [("separate", separate, 3), ("progressive", progressive, 6)] {
        let scans: Vec<usize> =
            (0..jpeg.len() - 1).filter(|&i| jpeg[i..i + 2] == [0xFF, 0xDA]).collect();
        assert!(scans.len() >= least, "{name}: {} scans", scans.len());
        let end = jpeg.len() - 2;
        let whole = decode(&jpeg, Scale::Full, Transform::Auto, false, Limits::default()).unwrap();
        let mut changed = 0;
        for (n, &at) in scans.iter().chain([&end]).enumerate() {
            for table in [0u8, 1] {
                let dqt = segment(0xDB, &[&[table][..], &[7u8; 64]].concat());
                let altered = inserted(&jpeg, at, &dqt);
                equals_djpeg(&format!("{name}: table {table} before scan {n}"), &altered);
                let ours = decode(&altered, Scale::Full, Transform::Auto, false, Limits::default())
                    .unwrap();
                changed += usize::from(ours.raster != whole.raster);
            }
        }
        // Before the first scan either table counts; the separate chroma scans take table 1 late.
        assert_eq!(changed, if name == "separate" { 4 } else { 2 }, "{name}");
    }
}

/// A sequential scan has all coefficients, whatever its header says of them: a PDF of pdf.js's tests has a baseline JPEG whose
/// scan says 0..0 (2026-12-26). The picture is whole. (`djpeg` warns of it, with status 2.)
#[test]
fn a_sequential_scan_has_all_coefficients_whatever_it_says() {
    let ppm = pnm(77, 53, 3, &synthetic(77, 53, 3, 11));
    let script = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("sequential-scans-{}", std::process::id()));
    std::fs::write(&script, "0;\n1 2;\n").unwrap();
    let separate = pipe("cjpeg", &["-sample", "2x2", "-scans", script.to_str().unwrap()], &ppm);
    std::fs::remove_file(&script).unwrap();
    for jpeg in [pipe("cjpeg", &["-sample", "2x2", "-restart", "2b"], &ppm), separate] {
        let whole = decode(&jpeg, Scale::Full, Transform::Auto, false, Limits::default()).unwrap();
        for said in [[0, 0, 0], [1, 63, 0], [0, 62, 0], [5, 5, 0], [0, 63, 0x21], [255; 3]] {
            let mut altered = jpeg.clone();
            for at in (0..jpeg.len() - 1).filter(|&i| jpeg[i..i + 2] == [0xFF, 0xDA]) {
                let end = at + 2 + usize::from(jpeg[at + 3]);
                altered[end - 3..end].copy_from_slice(&said);
            }
            assert_ne!(altered, jpeg);
            for scale in [Scale::Eighth, Scale::Half, Scale::Full] {
                let ratio = format!("{}/8", scale.eighths());
                let args = ["-scale", &ratio, "-pnm"];
                let (_, _, expected) = parse_pnm(&pipe_allowing("djpeg", &args, &altered, &[2]));
                let ours =
                    decode(&altered, scale, Transform::Auto, false, Limits::default()).unwrap();
                assert!(ours.complete, "{said:?} at {ratio}");
                assert!(ours.raster.samples() == expected, "{said:?} at {ratio}");
                assert!(scale != Scale::Full || ours.raster == whole.raster, "{said:?}");
            }
        }
    }
}

/// What three components are, by libjpeg's order of belief (jdapimin.c): JFIF, then Adobe's
/// flag, then their names. Until 2026-12-21 Adobe's flag was believed before JFIF.
#[test]
fn colour_markers_that_disagree_are_believed_in_libjpegs_order() {
    let ppm = pnm(40, 24, 3, &synthetic(40, 24, 3, 5));
    // cjpeg writes JFIF (a segment of 18 bytes after SOI) for YCbCr, Adobe for RGB.
    let with_jfif = pipe("cjpeg", &["-sample", "1x1"], &ppm);
    assert_eq!(&with_jfif[2..4], &[0xFF, 0xE0]);
    let bare = [&with_jfif[..2], &with_jfif[20..]].concat();
    // 14 bytes is the least libjpeg believes.
    let short = inserted(&bare, 2, &segment(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0"));
    let least = inserted(&bare, 2, &segment(0xE0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0"));
    for (name, jpeg) in [("JFIF", with_jfif), ("none", bare), ("short", short), ("least", least)] {
        equals_djpeg(name, &jpeg);
        for flag in [0u8, 1] {
            let adobe = segment(0xEE, &[b'A', b'd', b'o', b'b', b'e', 0, 100, 0, 0, 0, 0, flag]);
            // Before the first table: after any JFIF segment.
            let at = jpeg.windows(2).position(|w| w == [0xFF, 0xDB]).unwrap();
            equals_djpeg(&format!("{name} and Adobe {flag}"), &inserted(&jpeg, at, &adobe));
        }
    }
}

/// djpeg's image of damaged data, in its portable C: its SIMD code overflows differently on the
/// wild coefficients damage makes. `None` when it gives up.
fn djpeg_portable(jpeg: &[u8]) -> Option<Vec<u8>> {
    let mut child = Command::new("djpeg")
        .arg("-pnm")
        .env("JSIMD_FORCENONE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = jpeg.to_vec();
    // djpeg may stop reading early: a broken pipe is not a failure of the test.
    let writer = std::thread::spawn(move || stdin.write_all(&input).is_ok());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    matches!(out.status.code(), Some(0 | 2)).then(|| parse_pnm(&out.stdout).2)
}

/// Bytes overwritten in the middle of the image data: we always give an image, and libjpeg's own
/// wherever it gives one. The exceptions are progressive files that lost a whole scan: libjpeg
/// smooths blocks whose coefficients are incomplete, which this decoder does not.
#[test]
fn corrupted_scans_decode_as_libjpeg_turbo_decodes_them() {
    // Each configuration, and how many of its files lose a scan.
    let configs: &[(&[&str], usize)] = &[
        (&["-sample", "2x2"], 0),
        (&["-sample", "2x1", "-restart", "2b"], 0),
        (&["-grayscale", "-restart", "1"], 0),
        (&["-progressive"], 2),
        (&["-progressive", "-restart", "3b"], 1),
    ];
    for (c, &(args, lost)) in configs.iter().enumerate() {
        let image = synthetic(120, 88, 3, 200 + u32::try_from(c).unwrap());
        let jpeg = pipe("cjpeg", args, &pnm(120, 88, 3, &image));
        let start = jpeg.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap() + 20;
        let (mut given, mut equal, mut noticed) = (0, 0, 0);
        for n in 0..120usize {
            // One to eight bytes, at 120 places from the first scan's data to the end; every
            // ninth the start of a marker.
            let mut data = jpeg.clone();
            let at = start + (jpeg.len() - start - 12) * n / 120;
            for (i, b) in data[at..=at + n % 8].iter_mut().enumerate() {
                *b = (n * 151 + i * 89 + 13) as u8;
            }
            if n % 9 == 0 {
                data[at] = 0xFF;
            }
            let ours = decode(&data, Scale::Full, Transform::Auto, false, Limits::default())
                .unwrap_or_else(|e| panic!("{args:?}, damage {n}: {e}"));
            noticed += usize::from(!ours.complete);
            if let Some(theirs) = djpeg_portable(&data) {
                given += 1;
                equal += usize::from(ours.raster.samples() == theirs.as_slice());
            }
        }
        assert!(given >= 95, "{args:?}: djpeg gave only {given} images");
        assert_eq!(given - equal, lost, "{args:?}: images differ from libjpeg's");
        // Damage that still makes codes shows nowhere: `complete` cannot promise to notice it.
        assert!(noticed >= 25, "{args:?}: {noticed} noticed");
    }
}

/// Restart markers out of order: the 20th interval's marker given every number, with and without
/// its own after it, and stray bytes before it. libjpeg places what follows by the number
/// (`jpeg_resync_to_restart`), and so do we.
#[test]
fn restart_markers_out_of_order_are_resolved_as_libjpeg_turbo_does() {
    for args in [&["-grayscale", "-restart", "1b"][..], &["-sample", "2x1", "-restart", "2b"]] {
        let jpeg = pipe("cjpeg", args, &pnm(96, 64, 3, &synthetic(96, 64, 3, 31)));
        let markers: Vec<usize> = (0..jpeg.len() - 1)
            .filter(|&i| jpeg[i] == 0xFF && (0xD0..=0xD7).contains(&jpeg[i + 1]))
            .collect();
        let at = markers[19];
        assert_eq!(jpeg[at + 1], 0xD3);
        let check = |name: &str, data: &[u8], whole: bool| {
            let ours =
                decode(data, Scale::Full, Transform::Auto, false, Limits::default()).unwrap();
            assert_eq!(ours.complete, whole, "{args:?}, {name}");
            let theirs = djpeg_portable(data).unwrap();
            assert!(ours.raster.samples() == theirs.as_slice(), "{args:?}, {name}: samples differ");
        };
        for number in 0xD0..=0xD7u8 {
            let mut replaced = jpeg.clone();
            replaced[at + 1] = number;
            check(&format!("{number:x} for d3"), &replaced, number == 0xD3);
            // An extra marker ends an interval early: only the one due does no harm to order, and
            // then its own comes one behind.
            check(&format!("{number:x} before d3"), &inserted(&jpeg, at, &[0xFF, number]), false);
        }
        check("stray bytes before d3", &inserted(&jpeg, at, &[1, 2, 3, 4, 5, 6, 7, 8, 9]), false);
        check("a marker no JPEG has before d3", &inserted(&jpeg, at, &[0xFF, 0x05]), false);
        check("fill before d3", &inserted(&jpeg, at, &[0xFF; 5]), true);
    }
}

/// Blocks whose first row holds only two, or four, equal coefficients: after the columns are
/// transformed, a row's terms cancel if they are combined by anything but OR, and the shortcut
/// for a row of zeros would be taken for one that is not. Each block codes its coefficients as
/// (run, size 6) pairs.
#[test]
fn rows_of_equal_coefficients_are_not_taken_for_empty_ones() {
    // The zigzag positions of row 0's columns 1 to 7 (T.81 Figure A.6).
    const FIRST_ROW: [usize; 7] = [1, 5, 6, 14, 15, 27, 28];
    let mut blocks: Vec<Vec<usize>> = Vec::new();
    for (i, &a) in FIRST_ROW.iter().enumerate() {
        blocks.extend(FIRST_ROW[i + 1..].iter().map(|&b| vec![a, b]));
    }
    blocks.push(FIRST_ROW[..4].to_vec());
    let width = u16::try_from(blocks.len() * 8).unwrap().to_be_bytes();
    let mut jpeg = vec![0xFF, 0xD8];
    jpeg.extend(segment(0xDB, &[&[0][..], &[4; 64]].concat()));
    jpeg.extend(segment(0xC0, &[8, 0, 8, width[0], width[1], 1, 1, 0x11, 0]));
    // DC: one code, "0", for a difference of 0. AC: 18 codes of 5 bits, in this order.
    let mut counts = [0u8; 16];
    counts[0] = 1;
    jpeg.extend(segment(0xC4, &[&[0x00][..], &counts, &[0]].concat()));
    let symbols: Vec<u8> = (0..16).map(|run| run << 4 | 6).chain([0x00, 0xF0]).collect();
    counts = [0; 16];
    counts[4] = 18;
    jpeg.extend(segment(0xC4, &[&[0x10][..], &counts, &symbols].concat()));
    jpeg.extend(segment(0xDA, &[1, 1, 0, 0, 63, 0]));
    // Bits, first to last.
    let mut bits: Vec<u8> = Vec::new();
    let mut put =
        |value: usize, n: usize| bits.extend((0..n).rev().map(|i| (value >> i & 1) as u8));
    for block in &blocks {
        put(0, 1);
        let mut k = 1;
        for &position in block {
            let mut run = position - k;
            while run > 15 {
                put(17, 5);
                run -= 16;
            }
            // The code is the symbol's place; then 6 bits of value: 40.
            put(run, 5);
            put(40, 6);
            k = position + 1;
        }
        put(16, 5);
    }
    for byte in bits.chunks(8) {
        // Padded with ones, and an 0xFF stuffed.
        let byte = (0..8).fold(0u8, |v, i| v << 1 | byte.get(i).copied().unwrap_or(1));
        jpeg.push(byte);
        if byte == 0xFF {
            jpeg.push(0);
        }
    }
    jpeg.extend_from_slice(&[0xFF, 0xD9]);
    equals_djpeg("equal coefficients", &jpeg);
}
