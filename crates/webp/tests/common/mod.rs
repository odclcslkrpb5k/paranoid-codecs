//! libwebp as the reference: compiled from tools/reference/webp.c, and its tools to make files with.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

/// A frame as libwebp has it.
pub(crate) struct Shown {
    /// Its place, size, duration, and whether its place is cleared and whether it is blended.
    pub(crate) said: [u32; 7],
    pub(crate) pixels: Vec<u8>,
}

/// What libwebp makes of a file.
pub(crate) struct Reference {
    /// Width, height, alpha, frames, plays, background.
    pub(crate) said: [u32; 6],
    pub(crate) frames: Vec<Shown>,
}

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/webp.c");
        let out =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("webp-{}", std::process::id()));
        let built = Command::new("cc")
            .args(["-O2", "-Wall", "-Werror", "-o"])
            .arg(&out)
            .args([source, "-lwebpdemux", "-lwebp"])
            .status()
            .unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

fn output_of(command: &mut Command, input: &[u8]) -> Output {
    let command = command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = input.to_vec();
    // (It may stop reading when it has seen enough.)
    let writer = std::thread::spawn(move || stdin.write_all(&input).is_ok());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    output
}

/// What a program makes of `input`; `None` when it fails.
pub(crate) fn run(command: &mut Command, input: &[u8]) -> Option<Vec<u8>> {
    let output = output_of(command, input);
    output.status.success().then_some(output.stdout)
}

fn line<const N: usize>(data: &mut &[u8], name: &str) -> [u32; N] {
    let end = data.iter().position(|&b| b == b'\n').unwrap();
    let text = std::str::from_utf8(&data[..end]).unwrap().strip_prefix(name).unwrap();
    *data = &data[end + 1..];
    let all: Vec<u32> = text.split_whitespace().map(|v| v.parse().unwrap()).collect();
    all.try_into().unwrap()
}

/// libwebp's reading of a file; `None` when it refuses it.
pub(crate) fn libwebp(data: &[u8]) -> Option<Reference> {
    let out = run(&mut Command::new(program()), data)?;
    let mut rest = out.as_slice();
    let said = line::<6>(&mut rest, "webp");
    let mut frames = Vec::new();
    while !rest.is_empty() {
        let said = line::<7>(&mut rest, "frame");
        let len = said[2] as usize * said[3] as usize * 4;
        frames.push(Shown { said, pixels: rest[..len].to_vec() });
        rest = &rest[len..];
    }
    Some(Reference { said, frames })
}
