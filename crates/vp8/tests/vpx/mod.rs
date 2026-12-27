//! Films made by `libvpx`, of what is drawn here, and what `FFmpeg` makes of them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    reason = "a test: made pictures and programs known to be good, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What is drawn: waves with noise here and there, or letters of a sort on flat colours, or all noise; or waves without any, so that
/// blocks and filters are as large as they can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawn {
    Waves,
    Screen,
    Noise,
    Soft,
}

/// One sample, of 8 bits.
fn sample(drawn: Drawn, (x, y): (u32, u32), plane: u32, chance: u32) -> u32 {
    let wave = |v: u32, long: u32| {
        let part = v % long;
        part.min(long - part) * 512 / long
    };
    match drawn {
        Drawn::Noise => chance % 256,
        Drawn::Soft => wave(x + y / 2, 300) / 2 + wave(y * 2 + x, 210) / 4 + 20,
        Drawn::Waves => {
            let rough = if (x / 24 + y / 16).is_multiple_of(5) { chance % 60 } else { chance % 6 };
            (wave(x + y * (plane + 1) / 2, 90 + 20 * plane) / 2 + wave(y, 70) / 4 + rough + 20)
                .min(255)
        }
        Drawn::Screen => {
            let (line, letter) = (y / 10, x / 7 + y / 10 * 3);
            let stroke =
                letter.wrapping_mul(2_654_435_761).wrapping_shr((x % 7) * 3 + y % 10 / 3) & 1;
            let ink = y % 10 < 7 && x % 7 < 5 && line % 6 < 4 && stroke == 1;
            let paper = if x / 48 % 3 == 1 && y / 40 % 2 == 1 {
                90 + 40 * plane
            } else {
                235 - 50 * plane.min(1)
            };
            if ink { 20 + line % 3 * 60 * (plane + 1) / 2 } else { paper }
        }
    }
}

/// A film, and what more the encoder is told.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked {
    pub(crate) drawn: Drawn,
    pub(crate) size: (u32, u32),
    /// How coarse steps are, from 0 to 63.
    pub(crate) coarse: u32,
    /// How many pictures, and by how many samples what is drawn moves from each to the next.
    pub(crate) count: usize,
    pub(crate) by: (u32, u32),
    pub(crate) more: &'static str,
}

/// The samples of a picture, of what is so many further left and up.
fn picture(asked: Asked, (left, up): (u32, u32), out: &mut Vec<u8>) {
    let Asked { drawn, size: (width, height), .. } = asked;
    let mut chance = 0x9E37_79B9u32;
    for plane in 0..3 {
        let half = u32::from(plane > 0);
        for y in 0..height.div_ceil(1 << half) {
            for x in 0..width.div_ceil(1 << half) {
                chance ^= chance << 13;
                chance ^= chance >> 17;
                chance ^= chance << 5;
                let place = ((x << half) + left, (y << half) + up);
                out.push(u8::try_from(sample(drawn, place, plane, chance >> 8)).unwrap());
            }
        }
    }
}

/// What `FFmpeg` makes of what is given to it.
fn ffmpeg(args: &[&str], given: &[u8]) -> Vec<u8> {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let to = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (from, to) = (["in", "out"])
        .map(|own| to.join(format!("vp8-{}-{number}.{own}", std::process::id())))
        .into();
    std::fs::write(&from, given).unwrap();
    let at = args.iter().position(|own| *own == "-i").unwrap() + 1;
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(&args[..at])
        .arg(&from)
        .args(&args[at..])
        .arg(&to)
        .output()
        .unwrap();
    assert!(ended.status.success(), "{args:?}: {}", String::from_utf8_lossy(&ended.stderr));
    let own = std::fs::read(&to).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(&to).unwrap();
    own
}

/// The samples of a film, as `libvpx` makes them.
pub(crate) fn film(asked: Asked) -> Vec<Vec<u8>> {
    let mut pictures = Vec::new();
    for turn in 0..u32::try_from(asked.count).unwrap() {
        picture(asked, (asked.by.0 * turn, asked.by.1 * turn), &mut pictures);
    }
    let (size, coarse) = (format!("{}x{}", asked.size.0, asked.size.1), asked.coarse.to_string());
    let mut args = vec!["-f", "rawvideo", "-pix_fmt", "yuv420p", "-s", &size, "-r", "25", "-i"];
    args.extend(["-c:v", "libvpx", "-threads", "1", "-b:v", "20M", "-crf", &coarse]);
    args.extend(["-qmin", &coarse, "-qmax", &coarse]);
    args.extend(["-g", "1000"]);
    args.extend(asked.more.split_whitespace());
    args.extend(["-f", "ivf"]);
    let samples = split(&ffmpeg(&args, &pictures));
    // (Frames that are not shown are samples too.)
    assert!(samples.len() >= asked.count, "{asked:?}");
    samples
}

/// The samples of an IVF file: 32 bytes, and before each its length and 8 bytes more.
fn split(mut own: &[u8]) -> Vec<Vec<u8>> {
    let mut samples = Vec::new();
    own = &own[32..];
    while let Some((long, rest)) = own.split_first_chunk::<4>() {
        let long = usize::try_from(u32::from_le_bytes(*long)).unwrap();
        samples.push(rest[8..8 + long].to_vec());
        own = &rest[8 + long..];
    }
    samples
}

/// All pictures of a film as `FFmpeg`'s own decoder has them, one after the other.
pub(crate) fn wanted(asked: Asked, samples: &[Vec<u8>]) -> Vec<u8> {
    wanted_by("vp8", asked, samples)
}

/// The same by a decoder of this name.
pub(crate) fn wanted_by(who: &str, asked: Asked, samples: &[Vec<u8>]) -> Vec<u8> {
    let mut file = b"DKIF\0\0\x20\0VP80".to_vec();
    let half = |own: u32| u16::try_from(own).unwrap().to_le_bytes();
    file.extend([half(asked.size.0), half(asked.size.1)].as_flattened());
    file.extend(
        [25u32, 1, u32::try_from(samples.len()).unwrap(), 0].map(u32::to_le_bytes).as_flattened(),
    );
    for (sample, at) in samples.iter().zip(0u64..) {
        file.extend(u32::try_from(sample.len()).unwrap().to_le_bytes());
        file.extend(at.to_le_bytes());
        file.extend(sample);
    }
    let args = [
        "-f",
        "ivf",
        "-c:v",
        who,
        "-i",
        "-fps_mode",
        "passthrough",
        "-pix_fmt",
        "yuv420p",
        "-f",
        "rawvideo",
    ];
    ffmpeg(&args, &file)
}

/// The same of a picture that was decoded here.
pub(crate) fn plain(own: &paranoid_vp8::Picture, to: &mut Vec<u8>) {
    for plane in &own.planes {
        assert_eq!(plane.samples.len(), plane.width * plane.height);
        to.extend(&plane.samples);
    }
}
