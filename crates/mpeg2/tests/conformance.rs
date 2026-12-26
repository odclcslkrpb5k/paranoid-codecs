//! Conformance with `FFmpeg`, to the last bit: films that the tests make by lot, with every tool there is, and some that `FFmpeg`
//! makes itself.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made films and their comparison, where a failure is a test failure"
)]

mod made;

use made::{Asked, film, turns};
use paranoid_mpeg2::{Limits, Picture, Run};
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

fn ffmpeg(asked: &[&str], data: &[u8]) -> Vec<u8> {
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin"])
        .args(asked)
        .args(["-f", "rawvideo", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    // (It may end before it has read all.)
    let writer = std::thread::spawn(move || stdin.write_all(&input).is_ok());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "ffmpeg refuses it");
    output.stdout
}

/// Its pictures, in the order in which they are shown. (With its plain transform, which ours is like, and its plain code.)
fn theirs(data: &[u8]) -> Vec<u8> {
    let plain = ["-cpuflags", "0", "-threads", "1", "-flags", "+bitexact", "-idct", "simple"];
    let rest = ["-f", "mpegvideo", "-i", "-", "-fps_mode", "passthrough"];
    ffmpeg(&[&plain[..], &rest[..]].concat(), data)
}

fn ours(samples: &[Vec<u8>]) -> Vec<Picture> {
    let mut run = Run::new(Limits::default());
    let go = AtomicBool::new(false);
    let mut all = Vec::new();
    for (at, sample) in samples.iter().enumerate() {
        assert!(run.push(sample).unwrap().shows);
        let own = run.picture(at, |at| &samples[at], &go).unwrap().unwrap();
        assert!(own.complete, "{at}");
        all.push(own);
    }
    all
}

fn check(asked: Asked) {
    let samples = film(asked);
    let ours = ours(&samples);
    let theirs = theirs(&samples.concat());
    let turns = turns(asked.kinds);
    let size: usize = ours[0].planes.iter().map(|own| own.samples.len()).sum();
    assert_eq!(theirs.len(), size * ours.len(), "{asked:?}");
    for (at, own) in ours.iter().enumerate() {
        let theirs = &theirs[turns[at] * size..][..size];
        let mut from = 0;
        for (plane, own) in own.planes.iter().enumerate() {
            let theirs = &theirs[from..][..own.samples.len()];
            from += own.samples.len();
            let first = own.samples.iter().zip(theirs).position(|(a, b)| a != b);
            let first = first.map(|at| (at % own.width, at / own.width));
            assert_eq!(first, None, "frame {at} plane {plane} of {asked:?}");
        }
    }
}

/// Seeds of films that are each made in one test.
const SEEDS: std::ops::Range<u64> = 1..13;

#[test]
fn films_of_mpeg_1() {
    for seed in SEEDS {
        let kinds = ["IPBBPBBIBBPB", "IIPPPP"][usize::from(seed % 4 == 0)];
        check(Asked { seed, is_two: false, fields: 0, kinds, ..Asked::default() });
    }
    // (A height that is no whole number of macroblocks, nor a width.)
    check(Asked { is_two: false, fields: 0, size: (90, 50), ..Asked::default() });
}

#[test]
fn films_of_frames() {
    for seed in SEEDS {
        let is_progressive = seed % 2 == 0;
        check(Asked { seed, fields: 0, is_progressive, ..Asked::default() });
    }
    check(Asked { is_progressive: true, fields: 0, size: (82, 40), ..Asked::default() });
}

#[test]
fn films_of_fields() {
    for seed in SEEDS {
        check(Asked { seed, fields: 1 + u32::from(seed % 2 == 0), ..Asked::default() });
    }
    check(Asked { fields: 1, size: (90, 70), ..Asked::default() });
}

#[test]
fn films_of_more_colour() {
    for seed in SEEDS {
        let chroma = 2 + u32::from(seed % 2 == 0);
        check(Asked { seed, chroma, ..Asked::default() });
    }
}

/// Slices of them say apart in which row they are.
#[test]
fn a_very_high_one() {
    check(Asked { size: (32, 2880), kinds: "IPB", ..Asked::default() });
}

/// Where most is left out, up to more than one code can say.
#[test]
fn very_wide_ones() {
    for is_two in [false, true] {
        let fields = u32::from(is_two);
        let size = (1600, 32);
        check(Asked { is_two, fields, size, skips: 1, kinds: "IPBBPB", ..Asked::default() });
    }
}

/// What an encoder makes of a film: long ones, with rounding that adds up.
#[test]
fn films_of_an_encoder() {
    let picture = "testsrc2=s=176x144:r=25:d=2,rotate=t";
    for (codec, rest) in [
        ("mpeg1video", &["-q:v", "3", "-bf", "2", "-g", "50"][..]),
        ("mpeg2video", &["-q:v", "4", "-bf", "2", "-g", "50", "-flags", "+ildct+ilme"][..]),
    ] {
        let from = ["-f", "lavfi", "-i", picture, "-pix_fmt", "yuv420p", "-c:v", codec];
        let data = ffmpeg(&[&from[..], rest].concat(), &[]);
        let samples = made::cut(&data);
        assert_eq!(samples.len(), 50);
        let kinds: String = samples.iter().map(|own| made::kind(own)).collect();
        let (ours, theirs) = (ours(&samples), theirs(&data));
        let size = 176 * 144 * 3 / 2;
        for (own, turn) in ours.iter().zip(turns(&kinds)) {
            let own: Vec<u8> = own.planes.iter().flat_map(|own| own.samples.clone()).collect();
            assert!(own == theirs[turn * size..][..size], "{codec} {turn}");
        }
    }
}
