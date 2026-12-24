//! Conformance with `stb_image` (tools/reference/stb.c): the light of made pictures, to the last bit.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod common;

use common::{Packing, file, light};
use paranoid_hdr::{Limits, decode_light};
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

/// As many bits as there are, or the first pixel that differs.
fn same(name: &str, data: &[u8]) {
    let (head, samples) = stb(data);
    let (found, complete) = decode_light(data, Limits::default()).unwrap();
    let size = found.size();
    assert_eq!(head, format!("{} {} 3", size.width(), size.height()), "{name}");
    assert!(complete, "{name}");
    let ours: Vec<u32> = found.samples().iter().map(|v| v.to_bits()).collect();
    let theirs = samples.chunks(4).map(|v| u32::from_le_bytes(v.try_into().unwrap()));
    let first = ours.iter().copied().zip(theirs).position(|(a, b)| a != b);
    assert_eq!(first, None, "{name}");
}

#[test]
fn light_is_as_stb_image_has_it() {
    for (seed, (width, height)) in (1u32..).zip([(1, 1), (7, 3), (8, 5), (300, 40), (1000, 2)]) {
        let pixels = light(width * height, seed);
        let of = |packing| file(&format!("-Y {height} +X {width}"), width, &pixels, packing);
        same(&format!("{width}x{height}"), &of(Packing::None));
        same(&format!("{width}x{height}, packed"), &of(Packing::New));
        // (It does not read what is packed the old way.)
        let read = |packing| decode_light(&of(packing), Limits::default()).unwrap();
        assert!(read(Packing::Old) == read(Packing::None), "{width}x{height}");
    }
}
