//! Files made by libheif's `heif-enc`, of pictures drawn here.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: made pictures and a program known to be good, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A name for a file that no other test has.
pub(crate) fn place(kind: &str) -> PathBuf {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let name = format!("heic-{}-{number}.{kind}", std::process::id());
    std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(name)
}

/// Runs a program that is to succeed.
pub(crate) fn run(command: &mut Command) {
    let ended = command.output().unwrap();
    let why = [ended.stdout, ended.stderr].concat();
    assert!(ended.status.success(), "{command:?}: {}", String::from_utf8_lossy(&why));
}

/// Waves with some noise, as rows of a PNG file, each after a 0: `channels` is 1 to 4, `depth` 8 or 16. They begin so many pixels further
/// to the left.
fn waves(channels: u32, (width, height): (u32, u32), depth: u32, left: u32) -> Vec<u8> {
    let mut rows = Vec::new();
    let mut chance = 0x9E37_79B9u32;
    for y in 0..height {
        rows.push(0);
        for x in 0..width {
            for plane in 1..=channels {
                chance ^= chance << 13;
                chance ^= chance >> 17;
                chance ^= chance << 5;
                let wave = |v: u32, long: u32| (v % long).min(long - v % long) * 200 / long;
                let v = wave(x + left + y * plane / 2, 50 + 23 * plane) + wave(y, 70);
                let v = (v + chance % 9 + 20).min(255);
                rows.push(u8::try_from(v).unwrap());
                if depth > 8 {
                    rows.push(u8::try_from(chance >> 24).unwrap());
                }
            }
        }
    }
    rows
}

/// A PNG file of such rows.
fn png(channels: u32, (width, height): (u32, u32), depth: u32, rows: &[u8]) -> Vec<u8> {
    let kind = [0, 0, 4, 2, 6].into_iter().nth(usize::try_from(channels).unwrap()).unwrap();
    let mut head = [width.to_be_bytes(), height.to_be_bytes()].concat();
    head.extend([u8::try_from(depth).unwrap(), kind, 0, 0, 0]);
    // (Nothing is made smaller: blocks as they are.)
    let mut packed = vec![0x78, 1];
    let blocks = rows.chunks(65_535);
    let count = blocks.len();
    for (i, block) in (1..).zip(blocks) {
        let len = u16::try_from(block.len()).unwrap();
        packed.push(u8::from(i == count));
        packed.extend(len.to_le_bytes());
        packed.extend((!len).to_le_bytes());
        packed.extend(block);
    }
    let (a, b) = rows.iter().fold((1u32, 0u32), |(a, b), &v| {
        let a = (a + u32::from(v)) % 65_521;
        (a, (b + a) % 65_521)
    });
    packed.extend((b << 16 | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    for (kind, data) in [(b"IHDR", head), (b"IDAT", packed), (b"IEND", Vec::new())] {
        out.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
        let own = [&kind[..], &data].concat();
        let sum = own.iter().fold(u32::MAX, |sum, &v| {
            (0..8).fold(sum ^ u32::from(v), |sum, _| (sum >> 1) ^ ((sum & 1) * 0xEDB8_8320))
        });
        out.extend(own);
        out.extend((!sum).to_be_bytes());
    }
    out
}

/// A file made with what the encoder is told.
pub(crate) fn file(channels: u32, size: (u32, u32), depth: u32, more: &str) -> Vec<u8> {
    made(channels, size, depth, &waves(channels, size, if depth > 8 { 16 } else { 8 }, 0), more)
}

/// The same of rows as a PNG file has them, each after a 0.
pub(crate) fn made(
    channels: u32,
    size: (u32, u32),
    depth: u32,
    rows: &[u8],
    more: &str,
) -> Vec<u8> {
    let picture = png(channels, size, if depth > 8 { 16 } else { 8 }, rows);
    let (from, to) = (place("png"), place("heic"));
    std::fs::write(&from, picture).unwrap();
    let mut command = Command::new("heif-enc");
    if depth > 8 {
        command.args(["-b", &depth.to_string()]);
    }
    command.args(more.split_whitespace());
    run(command.arg(&from).arg("-o").arg(&to));
    let data = std::fs::read(&to).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(&to).unwrap();
    data
}

/// A film (`heif-enc -S`) of so many pictures, in which waves move to the left.
pub(crate) fn film(channels: u32, size: (u32, u32), depth: u32, count: u32, more: &str) -> Vec<u8> {
    let folder = place("film");
    std::fs::create_dir(&folder).unwrap();
    let deep = if depth > 8 { 16 } else { 8 };
    // (It takes all whose names have the numbers after that of the one it is told.)
    for i in 1..=count {
        let rows = waves(channels, size, deep, i * 3);
        std::fs::write(folder.join(format!("p{i}.png")), png(channels, size, deep, &rows)).unwrap();
    }
    let to = folder.join("film.heic");
    let mut command = Command::new("heif-enc");
    if depth > 8 {
        command.args(["-b", &depth.to_string()]);
    }
    command.arg("-S").args(more.split_whitespace());
    run(command.arg(folder.join("p1.png")).arg("-o").arg(&to));
    let data = std::fs::read(&to).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    data
}
