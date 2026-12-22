//! Running out of memory anywhere in a decode is an error, never an abort: decodes run in a child
//! process under an address-space cap, raised step by step from too little to enough. (Until
//! 2026-12-21 the output buffer and the ICC profile were allocated infallibly, and a file of
//! 1.8 KB aborted a capped process.)
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: a child process under a cap, told what to do by its environment, where a failure is a test failure"
)]

use paranoid_jpeg::{Channels, Error, Limits, Raster, Scale, Size, Transform, decode};
use std::process::Command;

/// The child's exit statuses: it finished, or was told there was no memory. (An abort is a
/// signal, a panic 101.)
const DONE: i32 = 10;
const NO_MEMORY: i32 = 11;
/// The side of the images decoded: 1024 x 1024 x 3 samples, 3 MiB for the planes and as much for the
/// output, against steps of 256 KiB.
const SIDE: u16 = 1024;
/// How much the cap grows from one run to the next, in KiB.
const STEP_KIB: usize = 256;

fn segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let len = u16::try_from(payload.len() + 2).unwrap().to_be_bytes();
    [&[0xFF, marker], &len[..], payload].concat()
}

/// A small file naming a large image: three components, a scan with no data, and an ICC profile
/// of `icc` full chunks.
fn small_file(sof: u8, icc: u8) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    for i in 1..=icc {
        out.extend(segment(0xE2, &[b"ICC_PROFILE\0", &[i, icc][..], &vec![0; 65_000]].concat()));
    }
    // Quantisation table 1, every entry 1.
    out.extend(segment(0xDB, &[1; 65]));
    let side = SIDE.to_be_bytes();
    let frame = [&[8][..], &side, &side, &[3, 1, 0x11, 1, 2, 0x11, 1, 3, 0x11, 1]].concat();
    out.extend(segment(sof, &frame));
    // One code, "0", for symbol 0: DC table 0 and AC table 0.
    let mut counts = [0u8; 16];
    counts[0] = 1;
    out.extend(segment(0xC4, &[&[0x00][..], &counts, &[0]].concat()));
    out.extend(segment(0xC4, &[&[0x10][..], &counts, &[0]].concat()));
    let last = if sof == 0xC2 { 0 } else { 63 };
    out.extend(segment(0xDA, &[3, 1, 0, 2, 0, 3, 0, 0, last, 0]));
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// What the child does. `idle` only builds the inputs: the least a child needs.
const JOBS: [&str; 6] =
    ["sequential", "progressive", "icc", "threads", "threads-progressive", "halve"];

/// The child: does nothing unless the test below started it.
#[test]
#[ignore = "run by memory_running_out_is_an_error_not_an_abort, in a process of its own"]
fn child() {
    let Ok(job) = std::env::var("CODECS_MEMORY_JOB") else { return };
    let (job, idle) = job.strip_suffix("-idle").map_or((job.as_str(), false), |j| (j, true));
    let jpeg = match job {
        "progressive" | "threads-progressive" => small_file(0xC2, 0),
        "icc" => small_file(0xC0, 60),
        _ => small_file(0xC0, 0),
    };
    let raster = (job == "halve").then(|| {
        let size = Size::new(2048, 2048).unwrap();
        Raster::new(size, Channels::RGBA, vec![0; 4 << 22]).unwrap()
    });
    if idle {
        std::process::exit(DONE);
    }
    let limits = Limits::default();
    let result = match (job, raster) {
        (_, Some(raster)) => paranoid_pixels::halve(&raster).map(drop).ok_or(Error::OutOfMemory),
        #[cfg(feature = "threads")]
        ("threads" | "threads-progressive", _) => {
            let four = std::num::NonZeroUsize::new(4).unwrap();
            paranoid_jpeg::decode_metered_threads(
                &jpeg,
                Scale::Full,
                Transform::Auto,
                false,
                limits,
                &mut 0,
                four,
            )
            .map(|image| {
                // The first run to succeed has no room for threads: what it did on this one must
                // be right too.
                let sum = |image: &paranoid_jpeg::Image| {
                    let samples = image.raster.samples().iter();
                    samples.fold(0u64, |sum, &s| sum.wrapping_mul(31).wrapping_add(u64::from(s)))
                };
                let theirs = sum(&image);
                drop(image);
                let alone = decode(&jpeg, Scale::Full, Transform::Auto, false, limits).unwrap();
                assert_eq!(theirs, sum(&alone));
            })
        }
        _ => decode(&jpeg, Scale::Full, Transform::Auto, false, limits).map(drop),
    };
    std::process::exit(match result {
        Ok(()) => DONE,
        Err(Error::OutOfMemory) => NO_MEMORY,
        Err(_) => 1,
    });
}

/// The child's exit status under a cap of `kib`; `None` when a signal ended it.
fn run(job: &str, kib: usize) -> Option<i32> {
    let script = format!("ulimit -c 0 -v {kib} && exec \"$0\" \"$@\"");
    let child = Command::new("bash")
        .args(["-c", &script])
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "child", "--ignored", "--test-threads=1"])
        .env("CODECS_MEMORY_JOB", job)
        .output()
        .unwrap();
    child.status.code()
}

#[test]
fn memory_running_out_is_an_error_not_an_abort() {
    for job in JOBS {
        let idle = format!("{job}-idle");
        // The least the child itself needs, then every step until the decode has enough.
        let mut kib = STEP_KIB;
        while run(&idle, kib) != Some(DONE) {
            kib += STEP_KIB;
            assert!(kib < 1 << 20, "{job}: the child never starts");
        }
        let mut refused = 0;
        loop {
            // A little over the least: the child's own small allocations are not the decoder's.
            let status = run(job, kib + STEP_KIB);
            if status == Some(DONE) {
                break;
            }
            assert_eq!(status, Some(NO_MEMORY), "{job} under {kib} KiB");
            refused += 1;
            kib += STEP_KIB;
            assert!(kib < 1 << 20, "{job}: never enough");
        }
        // The planes, coefficients, output, profile or half-size copy: 3 MiB or more each.
        assert!(refused >= 10, "{job}: memory ran out in only {refused} runs");
    }
}
