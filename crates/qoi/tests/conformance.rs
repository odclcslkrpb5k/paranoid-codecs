//! Conformance with the format's own encoder and decoder (tools/reference/qoi.c): pictures of every kind
//! it encodes, and runs of bytes that are no picture's, read by it and by us.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

use paranoid_qoi::{Limits, decode, probe};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/qoi.c");
        let out =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("qoi-{}", std::process::id()));
        let built = Command::new("cc").args(["-O2", "-o"]).arg(&out).arg(source).status().unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

fn reference(words: &[&str], input: &[u8]) -> Vec<u8> {
    let mut command = Command::new(program());
    let mut child =
        command.args(words).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "{words:?}");
    output.stdout
}

struct Random(u32);

impl Random {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

/// Ours against the reference's: the header's numbers and every byte.
fn compare(data: &[u8], what: &str) {
    let theirs = reference(&["decode"], data);
    let end = theirs.iter().position(|&b| b == b'\n').unwrap();
    let info = probe(data, Limits::default()).unwrap();
    let channels = if info.alpha { 4 } else { 3 };
    let said = format!("{} {} {channels} {}", info.width, info.height, u8::from(info.linear));
    assert_eq!(said.as_bytes(), &theirs[..end], "{what}");
    let image = decode(data, Limits::default()).unwrap();
    assert!(image.complete, "{what}");
    assert!(image.raster.samples() == &theirs[end + 1..], "{what}: the pixels differ");
}

#[test]
fn pictures_are_read_as_the_reference_reads_them() {
    let mut random = Random(0x9E37_79B9);
    for (width, height) in [(1usize, 1usize), (1, 70), (63, 3), (64, 5), (200, 90)] {
        for channels in [3usize, 4] {
            for kind in 0..5 {
                let mut pixel = [0u8, 0, 0, 255];
                let mut pixels = Vec::new();
                for i in 0..width * height {
                    let r = random.next();
                    match kind {
                        // Noise; small steps; steps of light; few colours, over and over; and long runs.
                        0 => pixel = r.to_le_bytes(),
                        1 => {
                            pixel[i % 3] = pixel[i % 3].wrapping_add((r % 4) as u8).wrapping_sub(2);
                        }
                        2 => {
                            let by = (r % 50) as u8;
                            for v in &mut pixel[..3] {
                                *v = v.wrapping_add(by).wrapping_sub(25);
                            }
                        }
                        3 => pixel = [(r % 5) as u8 * 40, 9, 200, (r % 2) as u8 * 255],
                        _ if r.is_multiple_of(90) => pixel = (r >> 7).to_le_bytes(),
                        _ => {}
                    }
                    pixels.extend(&pixel[..channels]);
                }
                let space = kind % 2;
                let words = [width, height, channels, space].map(|v| v.to_string());
                let words: Vec<&str> =
                    ["encode"].into_iter().chain(words.iter().map(String::as_str)).collect();
                compare(&reference(&words, &pixels), &format!("{words:?}, kind {kind}"));
            }
        }
    }
}

#[test]
fn any_bytes_are_the_same_pixels_to_both() {
    // What no encoder writes: every operation after every other, from colours never seen.
    let mut random = Random(0x2545_F491);
    for i in 0..200u32 {
        let (width, height) = (1 + random.next() % 90, 1 + random.next() % 20);
        let head =
            [&b"qoif"[..], &width.to_be_bytes(), &height.to_be_bytes(), &[3 + (i % 2) as u8, 0]];
        let mut data = head.concat();
        // (Five bytes a pixel are always enough.)
        data.extend((0..width * height * 5).map(|_| (random.next() >> 9) as u8));
        data.extend([0, 0, 0, 0, 0, 0, 0, 1]);
        compare(&data, &format!("bytes {i}"));
    }
}
