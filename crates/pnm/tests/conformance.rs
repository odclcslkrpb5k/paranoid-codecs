//! Conformance with Netpbm: files of every kind and depth, brought to eight bits by its `pamdepth` and by us;
//! and those its own tools write.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

use paranoid_pnm::{Limits, decode};
use std::io::Write as _;
use std::process::{Command, Stdio};

fn run(program: &str, words: &[&str], input: &[u8]) -> Vec<u8> {
    let mut command = Command::new(program);
    let command = command.args(words).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "{program} {words:?}");
    output.stdout
}

/// What Netpbm makes of a file: its samples of eight bits.
fn netpbm(data: &[u8]) -> Vec<u8> {
    let pam = run("pamtopam", &[], &run("pamdepth", &["255"], data));
    let end = pam.windows(7).position(|line| line == b"ENDHDR\n").unwrap();
    pam.split_at(end + 7).1.to_vec()
}

/// Bytes as good as random.
fn noise(count: usize, seed: u32) -> Vec<u32> {
    let mut v = seed.wrapping_mul(0x9E37_79B9) | 1;
    let next = |_| {
        v ^= v << 13;
        v ^= v >> 17;
        v ^= v << 5;
        v >> 8
    };
    (0..count).map(next).collect()
}

fn compare(data: &[u8], what: &str) {
    let ours = decode(data, Limits::default()).unwrap();
    assert!(ours.complete, "{what}");
    let theirs = netpbm(data);
    assert!(ours.raster.samples() == theirs, "{what}: the samples differ");
}

#[test]
fn files_of_every_depth_are_as_netpbm_has_them() {
    let mut seed = 0;
    for (width, height) in [(1usize, 1usize), (13, 7), (64, 5)] {
        for most in [2u32, 7, 100, 255, 256, 1000, 40_000, 65_535] {
            for depth in [1usize, 2, 3, 4] {
                seed += 1;
                let samples: Vec<u32> =
                    noise(width * height * depth, seed).iter().map(|v| v % (most + 1)).collect();
                let bytes: Vec<u8> = samples
                    .iter()
                    .flat_map(|&v| {
                        let pair = (v as u16).to_be_bytes();
                        if most < 256 { pair[1..].to_vec() } else { pair.to_vec() }
                    })
                    .collect();
                let kind = ["GRAYSCALE", "GRAYSCALE_ALPHA", "RGB", "RGB_ALPHA"][depth - 1];
                let head = format!(
                    "P7\n# a remark\nWIDTH {width}\nHEIGHT {height}\nDEPTH {depth}\nMAXVAL {most}\nTUPLTYPE {kind}\nENDHDR\n"
                );
                let what = format!("{width} by {height}, {depth} of {most}");
                compare(&[head.as_bytes(), &bytes].concat(), &what);
                if depth % 2 == 1 {
                    let (written, binary) = if depth == 1 { ("P2", "P5") } else { ("P3", "P6") };
                    let head =
                        format!("{binary}\n# what it is\n{width} {height} # so large\n{most}\n");
                    compare(&[head.as_bytes(), &bytes].concat(), &what);
                    // (Seventy letters a line at most, as the format asks.)
                    let mut text = format!("{written} {width}\t{height}\n{most}\n");
                    for (i, v) in samples.iter().enumerate() {
                        text += &v.to_string();
                        text.push(if i % 9 == 8 { '\n' } else { ' ' });
                    }
                    compare(text.as_bytes(), &what);
                }
            }
        }
    }
}

#[test]
fn bits_are_as_netpbm_has_them() {
    for (width, height) in [(1usize, 3usize), (7, 4), (8, 4), (9, 5), (31, 2), (100, 9)] {
        let line = width.div_ceil(8);
        let bytes: Vec<u8> = noise(line * height, 7).iter().map(|&v| v as u8).collect();
        let binary = [format!("P4\n{width} {height}\n").as_bytes(), &bytes].concat();
        let what = format!("{width} by {height}");
        compare(&binary, &what);
        // As Netpbm itself writes it out, digit after digit.
        let written = run("pnmtoplainpnm", &[], &binary);
        assert!(written.starts_with(b"P1"));
        compare(&written, &what);
        assert_eq!(decode(&written, Limits::default()), decode(&binary, Limits::default()));
    }
}
