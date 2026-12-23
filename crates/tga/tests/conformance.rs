//! Conformance with `stb_image` (tools/reference/stb.c): files of every kind, depth and origin it reads, packed and
//! not, by it and by us.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod common;

use common::{File, noise};
use paranoid_tga::{Limits, decode};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/stb.c");
        let out =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("stb-{}", std::process::id()));
        let built = Command::new("cc")
            .args(["-O2", "-o"])
            .arg(&out)
            .args([source, "-lm"])
            .status()
            .unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

fn stb(data: &[u8]) -> (String, Vec<u8>) {
    let mut command = Command::new(program());
    let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "stb_image refuses it");
    let end = output.stdout.iter().position(|&b| b == b'\n').unwrap();
    (String::from_utf8(output.stdout[..end].to_vec()).unwrap(), output.stdout[end + 1..].to_vec())
}

#[test]
fn files_of_every_kind_are_as_stb_image_has_them() {
    let mut seed = 0;
    let mut compared = 0;
    for size in [(1u16, 1u16), (7, 3), (130, 5), (300, 40)] {
        let count = usize::from(size.0) * usize::from(size.1);
        for (kind, bits, entry) in [
            (1, 8, 16),
            (1, 8, 24),
            (1, 8, 32),
            (2, 16, 0),
            (2, 24, 0),
            (2, 32, 0),
            (3, 8, 0),
            (3, 16, 0),
        ] {
            for packed in [0, 8] {
                for how in [0, 0x20] {
                    seed += 1;
                    let per = usize::from(bits / 8u8);
                    // Noise, with a stretch in the middle that is all the same.
                    let mut pixels = noise(count * per, seed);
                    let pixel = pixels[..per].to_vec();
                    for slot in pixels.chunks_mut(per).skip(count / 3).take(count / 3) {
                        slot.copy_from_slice(&pixel);
                    }
                    let palette = (entry > 0)
                        .then(|| (0, entry, noise(256 * usize::from(entry / 8), seed + 99)));
                    let file = File { kind: kind | packed, size, bits, how, palette, pixels };
                    let data = file.bytes();
                    let what =
                        format!("{size:?}, kind {kind}, {bits} bits, {entry}, {packed}, {how}");
                    let (said, theirs) = stb(&data);
                    let image = decode(&data, Limits::default()).unwrap();
                    let channels = image.raster.channels().count();
                    assert!(image.complete, "{what}");
                    assert_eq!(said, format!("{} {} {channels}", size.0, size.1), "{what}");
                    // (Five bits are eight to the nearest here, and cut off there.)
                    let near = u8::from(bits == 16 && kind == 2 || entry == 16);
                    let ours = image.raster.samples();
                    let good = ours.iter().zip(&theirs).all(|(a, b)| a.abs_diff(*b) <= near);
                    assert!(good && ours.len() == theirs.len(), "{what}: the samples differ");
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, 128);
}
