//! Pictures made by `x265`, of what is drawn here.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    reason = "a test: made pictures and a program known to be good, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// What is drawn: waves with noise here and there, or letters of a sort on flat colours, or all noise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drawn {
    Waves,
    Screen,
    Noise,
}

/// How samples are laid out, as `y4m` files name it: columns and rows of colours are half or not, or there are none.
pub(crate) const LAYOUTS: [(&str, Option<(u32, u32)>); 4] =
    [("mono", None), ("420jpeg", Some((1, 1))), ("422", Some((1, 0))), ("444", Some((0, 0)))];

/// One sample, of 8 bits.
fn sample(drawn: Drawn, (x, y): (u32, u32), plane: u32, chance: u32) -> u32 {
    let wave = |v: u32, long: u32| {
        let part = v % long;
        part.min(long - part) * 512 / long
    };
    match drawn {
        Drawn::Noise => chance % 256,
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

/// A picture as a `y4m` file, of what is so many samples further left and up.
fn picture(asked: Asked, (left, up): (u32, u32)) -> Vec<u8> {
    let Asked { drawn, size: (width, height), layout, depth, .. } = asked;
    let layout = LAYOUTS[layout];
    let more = if depth > 8 { format!("p{depth}") } else { String::new() };
    let name = layout.0.trim_end_matches(if depth > 8 { "jpeg" } else { "-" });
    let mut out =
        format!("YUV4MPEG2 W{width} H{height} F1:1 Ip A1:1 C{name}{more}\nFRAME\n").into_bytes();
    let mut chance = 0x9E37_79B9u32;
    for plane in 0..if layout.1.is_some() { 3 } else { 1 } {
        let (x_half, y_half) = if plane > 0 { layout.1.unwrap() } else { (0, 0) };
        for y in 0..height.div_ceil(1 << y_half) {
            for x in 0..width.div_ceil(1 << x_half) {
                chance ^= chance << 13;
                chance ^= chance >> 17;
                chance ^= chance << 5;
                let v =
                    sample(drawn, ((x << x_half) + left, (y << y_half) + up), plane, chance >> 8);
                let v = v << (depth - 8)
                    | if drawn == Drawn::Screen { 0 } else { chance >> 24 >> (16 - depth) };
                if depth > 8 {
                    out.extend(u16::try_from(v).unwrap().to_le_bytes());
                } else {
                    out.push(u8::try_from(v).unwrap());
                }
            }
        }
    }
    out
}

/// A picture, and what more the encoder is told.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked {
    pub(crate) drawn: Drawn,
    pub(crate) size: (u32, u32),
    /// Which of [`LAYOUTS`].
    pub(crate) layout: usize,
    pub(crate) depth: u32,
    /// How coarse steps are, from 0 to 51.
    pub(crate) coarse: u32,
    pub(crate) more: &'static str,
}

/// The stream of one picture.
pub(crate) fn stream(asked: Asked) -> Vec<u8> {
    film(asked, 1)
}

/// The stream of so many, all of the same picture; those after the first are made of it.
pub(crate) fn film(asked: Asked, count: usize) -> Vec<u8> {
    made(asked, count, (0, 0))
}

/// The same, but what is drawn moves by so many samples from each picture to the next.
pub(crate) fn moving(asked: Asked, count: usize, by: (u32, u32)) -> Vec<u8> {
    made(asked, count, by)
}

fn made(asked: Asked, count: usize, by: (u32, u32)) -> Vec<u8> {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let out = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("hevc-{}-{number}.265", std::process::id()));
    let mut command = Command::new("x265");
    command.args(["--y4m", "--input", "-", "--log-level", "error", "--no-progress"]);
    command.args(["--pools", "1", "--frame-threads", "1", "--no-info", "--ipratio", "1"]);
    command.args(["--output-depth", &asked.depth.to_string(), "--qp", &asked.coarse.to_string()]);
    command.args(["--frames", &count.to_string(), "--keyint", &count.to_string()]);
    command.args(asked.more.split_whitespace()).arg("-o").arg(&out);
    let mut pictures = picture(asked, (0, 0));
    for turn in 1..u32::try_from(count).unwrap() {
        let next = picture(asked, (by.0 * turn, by.1 * turn));
        let frame = next.windows(6).position(|own| own == b"FRAME\n").unwrap();
        pictures.extend(&next[frame..]);
    }
    let mut child = command.stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // (When it does not like what it is told it does not read: it then says why.)
    let _written = child.stdin.take().unwrap().write_all(&pictures);
    let ended = child.wait_with_output().unwrap();
    assert!(ended.status.success(), "{asked:?}: {}", String::from_utf8_lossy(&ended.stderr));
    let data = std::fs::read(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    data
}

/// The samples of a plane, of however many bits they are.
pub(crate) fn wide(own: &paranoid_hevc::Layer) -> Vec<u16> {
    match &own.samples {
        paranoid_hevc::Samples::Narrow(own) => own.iter().map(|own| u16::from(*own)).collect(),
        paranoid_hevc::Samples::Wide(own) => own.clone(),
    }
}
