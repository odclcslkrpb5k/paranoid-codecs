//! Conformance with bcdec (tools/reference/bcdec.c): squares without order, packed in every way there is.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made squares and their comparison, where a failure is a test failure"
)]

mod common;

use common::{Said, file, noise};
use paranoid_dds::{Limits, decode, decode_light};
use paranoid_pixels::from_half;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/bcdec.c");
        let name = format!("bcdec-{}", std::process::id());
        let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let built = Command::new("cc").args(["-O1", "-o"]).arg(&out).arg(source).status().unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

fn bcdec(kind: &str, data: &[u8]) -> Vec<u8> {
    let mut command = Command::new(program());
    let mut child = command.arg(kind).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success());
    output.stdout
}

const ACROSS: usize = 64;
const SQUARES: usize = 64 * 256;

/// Pixels in rows to squares, each of which has its 16 one after the other.
fn squares<T: Copy>(samples: &[T], each: usize) -> Vec<T> {
    let line = ACROSS * 4 * each;
    let mut out = Vec::new();
    for square in 0..SQUARES {
        let (x, y) = (square % ACROSS, square / ACROSS);
        for row in 0..4 {
            let start = (y * 4 + row) * line + x * 4 * each;
            out.extend_from_slice(&samples[start..start + 4 * each]);
        }
    }
    out
}

/// By number, or by name where there is one.
fn made(number: u32, data: &[u8]) -> Vec<u8> {
    let said = match number {
        71 => Said::Named(*b"DXT1"),
        83 => Said::Named(*b"ATI2"),
        _ => Said::Numbered(number, 0),
    };
    file(said, (256, 1024), 1, data)
}

fn check(kind: &str, number: u32, each: usize, data: &[u8], to: usize) {
    let image = decode(&made(number, data), Limits::default()).unwrap();
    assert!(image.complete);
    let ours = squares(image.raster.samples(), each);
    let theirs = bcdec(kind, data);
    for (i, (ours, theirs)) in ours.chunks(each).zip(theirs.chunks(to)).enumerate() {
        for (part, (&a, &b)) in ours.iter().zip(theirs).enumerate() {
            // (Its alpha of BC3 is rounded down, ours to the nearest.)
            let most = u8::from(kind == "3" && part == 3);
            assert!(a.abs_diff(b) <= most, "BC{kind}, square {}: {ours:?} {theirs:?}", i / 16);
        }
    }
}

#[test]
fn squares_to_be_seen() {
    check("1", 71, 4, &noise(SQUARES * 8, 1), 4);
    check("2", 74, 4, &noise(SQUARES * 16, 2), 4);
    check("3", 77, 4, &noise(SQUARES * 16, 3), 4);
    check("4", 80, 3, &noise(SQUARES * 8, 4), 1);
    check("5", 83, 3, &noise(SQUARES * 16, 5), 2);
    // Of BC7 each of its ways, and none of them, as often as another.
    let mut data = noise(SQUARES * 16, 7);
    for (i, square) in data.chunks_mut(16).enumerate() {
        let way = i % 9;
        square[0] = if way == 8 { 0 } else { square[0] >> way << way | 1 << way };
        if way < 8 {
            square[0] &= !((1 << way) - 1);
        }
    }
    check("7", 98, 4, &data, 4);
}

#[test]
fn what_is_not_packed_is_as_it_is() {
    let data = noise(256 * 1024 * 4, 8);
    let said = Said::Bits(0x41, 32, [0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000]);
    let image = decode(&file(said, (256, 1024), 1, &data), Limits::default()).unwrap();
    assert!(image.complete && image.raster.samples() == data);
}

#[test]
fn squares_with_a_sign() {
    // From -127 to 127, to 0 to 255.
    let shown = |v: u8| {
        let v = f64::from(v.cast_signed()) + 127.0;
        (v * 255.0 / 254.0 + 0.5).floor()
    };
    for (kind, number, size, parts) in [("4s", 81, 8, 1), ("5s", 84, 16, 2)] {
        let data = noise(SQUARES * size, 9);
        let image = decode(&made(number, &data), Limits::default()).unwrap();
        let ours = squares(image.raster.samples(), 3);
        for (ours, theirs) in ours.chunks(3).zip(bcdec(kind, &data).chunks(parts)) {
            for (&a, &b) in ours.iter().zip(theirs) {
                assert!((f64::from(a) - shown(b)).abs() < 0.1, "BC{kind}: {ours:?} {theirs:?}");
            }
        }
    }
}

#[test]
fn squares_of_light() {
    for (kind, number) in [("6", 95), ("6s", 96)] {
        let mut data = noise(SQUARES * 16, 6);
        for (i, square) in (0u8..32).cycle().zip(data.chunks_mut(16)) {
            square[0] = square[0] & 0xE0 | i;
        }
        let (light, complete) = decode_light(&made(number, &data), 0, Limits::default()).unwrap();
        assert!(complete);
        let ours = squares(light.samples(), 3);
        let theirs = bcdec(kind, &data);
        for (i, (&a, two)) in ours.iter().zip(theirs.as_chunks::<2>().0).enumerate() {
            // (No number is no light.)
            let b = from_half(u16::from_le_bytes(*two));
            let same = a.to_bits() == b.to_bits()
                || b.is_nan() && a.abs() < 1e-9
                || a.abs() + b.abs() < 1e-9;
            assert!(same, "BC{kind}, square {}, way {}: {a} {b}", i / 48, i / 48 % 32);
        }
    }
}
