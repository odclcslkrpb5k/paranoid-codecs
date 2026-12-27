//! Films made by lot, read by two decoders.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::print_stdout,
    reason = "a test: made films, where a failure is a test failure"
)]

use crate::make::tell;
use crate::picture::made::{Asked, film, turns};
use crate::{Limits, Picture, Run, Samples};
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

fn bytes(own: &Picture) -> Vec<u8> {
    let each = own.planes.iter().flat_map(|own| match &own.samples {
        Samples::Narrow(own) => own.clone(),
        Samples::Wide(own) => own.iter().flat_map(|own| own.to_le_bytes()).collect(),
    });
    each.collect()
}

/// The pictures of `FFmpeg`, in the order in which they are shown, by its plain code.
fn theirs(data: &[u8]) -> Vec<u8> {
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-cpuflags", "0", "-threads", "1", "-flags", "+bitexact"])
        .args(["-f", "h264", "-i", "-", "-fps_mode", "passthrough", "-f", "rawvideo", "-"])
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

/// A film and its pictures; the next one that may be, if this may not.
fn allowed(mut asked: Asked) -> (Asked, Vec<Vec<u8>>, Vec<Vec<u8>>) {
    loop {
        let samples = film(asked);
        let _ = tell::was_over();
        let ours: Vec<_> = ours(&samples).iter().map(bytes).collect();
        if !tell::was_over() {
            return (asked, samples, ours);
        }
        asked.seed += 10_000;
    }
}

fn check(asked: Asked) {
    let (asked, samples, ours) = allowed(asked);
    let theirs = theirs(&samples.concat());
    let size = ours[0].len();
    // (It adds two colours that are the same everywhere to what is grey.)
    let step = if asked.chroma == 0 { size / 2 * 3 } else { size };
    assert_eq!(theirs.len(), step * ours.len(), "{asked:?}");
    for ((at, own), turn) in ours.iter().enumerate().zip(turns(asked.kinds)) {
        let theirs = &theirs[turn * step..][..size];
        let first = own.iter().zip(theirs).position(|(a, b)| a != b);
        assert_eq!(first, None, "frame {at} of {asked:?}");
    }
}

/// Seeds of films that are each made in one test.
const SEEDS: std::ops::Range<u64> = 1..13;

#[test]
fn films_of_frames() {
    for seed in SEEDS {
        check(Asked {
            seed,
            is_arithmetic: seed.is_multiple_of(2),
            is_high: seed % 3 > 0,
            ..Asked::default()
        });
    }
}

#[test]
fn films_of_fields() {
    for seed in SEEDS {
        check(Asked {
            seed,
            has_fields: true,
            is_arithmetic: seed.is_multiple_of(2),
            ..Asked::default()
        });
    }
}

#[test]
fn films_of_more_colour() {
    for seed in SEEDS {
        let chroma = [0, 2, 3][usize::try_from(seed % 3).unwrap()];
        let has_fields = seed % 4 == 1;
        check(Asked {
            seed,
            chroma,
            has_fields,
            is_arithmetic: seed.is_multiple_of(2),
            ..Asked::default()
        });
    }
}

#[test]
fn films_of_more_bits() {
    for seed in SEEDS {
        let depth = [9, 10, 14][usize::try_from(seed % 3).unwrap()];
        let chroma = 1 + u32::try_from(seed % 2).unwrap();
        let chroma = if depth == 14 { 3 } else { chroma };
        check(Asked { seed, chroma, depth, is_arithmetic: seed % 4 < 2, ..Asked::default() });
    }
}

/// One of any kind.
fn any(seed: u64) -> Asked {
    let one_of = |by: u64, all: u64| usize::try_from(seed / by % all).unwrap();
    let is_lossless = seed % 7 == 3;
    let depth = if is_lossless { 8 } else { [8, 8, 8, 10, 9, 14][one_of(8, 6)] };
    let chroma = if depth == 14 { 3 } else { [1, 1, 2, 3, 0][one_of(4, 5)] };
    Asked {
        seed,
        // (What is stored without loss often comes to more than a sample can be: fewer pictures, fewer films in vain.)
        kinds: if is_lossless { "KPB" } else { ["KPBbPBIBP", "KBPPK", "KPPbBIbBP"][one_of(3, 3)] },
        chroma,
        depth,
        is_lossless,
        is_arithmetic: seed.is_multiple_of(2),
        has_fields: one_of(2, 3) == 1,
        is_high: one_of(5, 4) > 0,
        ..Asked::default()
    }
}

/// Writes films, and what this decoder makes of them in the order in which they are shown, for others to read:
/// `FILMS=folder,from,to cargo test --release --lib write_films -- --ignored`.
#[test]
#[ignore = "it writes files, for tools that are not here"]
fn write_films() {
    let asked = std::env::var("FILMS").unwrap();
    let [folder, from, to] = asked.split(',').collect::<Vec<_>>().try_into().unwrap();
    for seed in from.parse().unwrap()..to.parse().unwrap() {
        let (asked, samples, ours) = allowed(any(seed));
        let turns = turns(asked.kinds);
        let mut shown = vec![Vec::new(); ours.len()];
        for (own, turn) in ours.into_iter().zip(turns) {
            shown[turn] = own;
            if asked.chroma == 0 {
                // (Others add two colours that are the same everywhere.)
                let half = shown[turn].len() / 2;
                let grey = (1u16 << (asked.depth - 1)).to_le_bytes();
                let grey = if asked.depth > 8 { grey.to_vec() } else { vec![grey[0]] };
                shown[turn].extend(grey.iter().cycle().take(half));
            }
        }
        std::fs::write(format!("{folder}/{seed}.264"), samples.concat()).unwrap();
        std::fs::write(format!("{folder}/{seed}.yuv"), shown.concat()).unwrap();
        println!("{asked:?}");
    }
}
