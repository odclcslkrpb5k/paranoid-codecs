//! Conformance with `stb_image` (tools/reference/stb.c): files in red, green and blue, of 8 and 16 bits, with alpha
//! and without, packed and not, by it and by us. (It reads no other colours.)
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod common;

use common::{File, PLAIN, noise};
use paranoid_psd::{Limits, decode};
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

/// Pixels of four, whatever they have.
fn four(samples: &[u8], channels: usize) -> Vec<[u8; 4]> {
    let one = |pixel: &[u8]| [pixel[0], pixel[1], pixel[2], pixel.get(3).copied().unwrap_or(255)];
    samples.chunks(channels).map(one).collect()
}

#[test]
fn files_in_colour_are_as_stb_image_has_them() {
    let mut compared = 0;
    for (seed, size) in (1u32..).zip([(1u32, 1u32), (7, 3), (130, 5), (300, 40)]) {
        for (depth, channels, packed) in [
            (8, 3, false),
            (8, 3, true),
            (8, 4, false),
            (8, 4, true),
            (16, 3, false),
            (16, 4, false),
            (8, 5, true),
        ] {
            let len = usize::try_from(size.0 * size.1).unwrap() * usize::from(depth / 8u16);
            let channels = (0..channels).map(|i| noise(len, seed * 10 + i)).collect::<Vec<_>>();
            // (It takes any fourth channel for alpha; we when the file says it is.)
            let file = File { size, depth, packed, layers: -1, channels, ..PLAIN };
            let data = file.bytes();
            let ours = decode(&data, Limits::default()).unwrap();
            assert!(ours.complete);
            let (head, theirs) = stb(&data);
            assert_eq!(head, format!("{} {} 4", size.0, size.1));
            let ours = four(ours.raster.samples(), ours.raster.channels().count());
            for (i, (a, b)) in ours.iter().zip(four(&theirs, 4)).enumerate() {
                assert!(a[3].abs_diff(b[3]) <= 1, "{depth} bits, pixel {i}: {a:?} {b:?}");
                let alpha = i32::from(b[3]);
                // Colours are mixed with white by alpha, and it takes that back with what is left over cut off;
                // what would be less than nothing it begins again from the top. (Of 16 bits it knows eight, of alpha too.)
                let most = if depth == 16 && alpha > 0 { 2 * 255 / alpha + 2 } else { 1 };
                for v in 0..3 {
                    let stored = i32::from(file.channels[v][i * usize::from(depth / 8)]);
                    let far = (i32::from(a[v]) - i32::from(b[v])).abs();
                    let known = alpha > 0 && stored + alpha > 258;
                    assert!(!known || far <= most, "{depth} bits, pixel {i}: {a:?} {b:?}");
                }
            }
            compared += 1;
        }
    }
    assert_eq!(compared, 28);
}
