//! Files made by libjxl's `cjxl`, of pictures drawn here.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: made pictures and a program known to be good, where a failure is a test failure"
)]

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What a picture is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Grey,
    GreyAlpha,
    Rgb,
    Rgba,
    /// Of 16 bits.
    Deep,
    /// Of few colours.
    Few,
    /// Floats.
    Float,
    /// A JPEG file, with what `cjpeg` is told.
    Jpeg(&'static str),
}

/// Waves, with some noise, and an edge: samples in turn, 0 to 255.
fn drawn(channels: u32, (width, height): (u32, u32)) -> Vec<u32> {
    let mut chance = 0x9E37_79B9u32;
    let wave = |v: u32, long: u32| (v % long).min(long - v % long) * 200 / long;
    let mut out = Vec::new();
    for y in 0..height {
        for x in 0..width {
            for channel in 1..=channels {
                chance ^= chance << 13;
                chance ^= chance >> 17;
                chance ^= chance << 5;
                let v = wave(x + y * channel / 2, 50 + 23 * channel) + wave(y, 70) + chance % 9;
                out.push(if x > y + 20 { v + 20 } else { v / 2 + 90 }.min(255));
            }
        }
    }
    out
}

/// A picture as a file `cjxl` or `cjpeg` reads.
fn picture(kind: Kind, size: (u32, u32)) -> Vec<u8> {
    let (channels, most, name) = match kind {
        Kind::Grey => (1, 255, "GRAYSCALE"),
        Kind::GreyAlpha => (2, 255, "GRAYSCALE_ALPHA"),
        Kind::Rgba => (4, 255, "RGB_ALPHA"),
        Kind::Deep => (3, 65_535, "RGB"),
        Kind::Rgb | Kind::Few | Kind::Float | Kind::Jpeg(_) => (3, 255, "RGB"),
    };
    let samples = drawn(channels, size);
    let (width, height) = size;
    let short = |v: u32| u16::try_from(v).unwrap();
    let byte = |v: u32| u8::try_from(v).unwrap();
    if kind == Kind::Float {
        let mut out = format!("PF\n{width} {height}\n-1.0\n").into_bytes();
        out.extend(samples.iter().flat_map(|v| (f32::from(short(*v)) / 200.0).to_le_bytes()));
        return out;
    }
    if let Kind::Jpeg(_) = kind {
        let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
        out.extend(samples.into_iter().map(byte));
        return out;
    }
    let head = format!("P7\nWIDTH {width}\nHEIGHT {height}\nDEPTH {channels}\nMAXVAL {most}\n");
    let mut out = format!("{head}TUPLTYPE {name}\nENDHDR\n").into_bytes();
    for v in samples {
        if kind == Kind::Deep {
            // (Its last bits are of no byte.)
            out.extend((short(v) * 256 + short(v % 251)).to_be_bytes());
        } else {
            out.push(byte(if kind == Kind::Few { v / 90 * 90 } else { v }));
        }
    }
    out
}

fn run(command: &mut Command) {
    let out = command.output().unwrap();
    assert!(out.status.success(), "{command:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// A file made with what the encoder is told.
pub(crate) fn file(kind: Kind, size: (u32, u32), more: &str) -> Vec<u8> {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let at = |end: &str| {
        let name = format!("jxl-{}-{number}.{end}", std::process::id());
        std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
    };
    let mut from = at(if kind == Kind::Float { "pfm" } else { "pam" });
    std::fs::write(&from, picture(kind, size)).unwrap();
    if let Kind::Jpeg(told) = kind {
        let (drawn, jpeg) = (from, at("jpg"));
        let told = told.split_whitespace();
        run(Command::new("cjpeg").args(told).arg("-outfile").arg(&jpeg).arg(&drawn));
        std::fs::remove_file(drawn).unwrap();
        from = jpeg;
    }
    let data = made(&from, more);
    std::fs::remove_file(from).unwrap();
    data
}

/// What `cjxl` makes of a file.
pub(crate) fn made(from: &Path, more: &str) -> Vec<u8> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let made = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("jxl-made-{}-{count}.jxl", std::process::id()));
    let told = ["--quiet", "--num_threads=0", "--allow_expert_options"];
    run(Command::new("cjxl").arg(from).arg(&made).args(told).args(more.split_whitespace()));
    let data = std::fs::read(&made).unwrap();
    std::fs::remove_file(made).unwrap();
    data
}
