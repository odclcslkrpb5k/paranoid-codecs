//! `OpenEXR` itself (tools/reference/openexr.cc).
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: a program known to be good, where a failure is a test failure"
)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/openexr.cc");
        let name = format!("openexr-{}", std::process::id());
        let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
        let flags = Command::new("pkg-config").args(["--cflags", "--libs", "OpenEXR"]).output();
        let flags = String::from_utf8(flags.unwrap().stdout).unwrap();
        let mut command = Command::new("c++");
        command.args(["-O1", "-o"]).arg(&out).arg(source).args(flags.split_whitespace());
        assert!(command.status().unwrap().success(), "the reference does not compile");
        out
    })
}

/// What it gives for what it is asked, with this to read.
pub(crate) fn openexr(ask: &[&str], data: &[u8]) -> Vec<u8> {
    let mut command = Command::new(program());
    let mut child = command.args(ask).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    // (It may not read what it was not asked to.)
    let writer = std::thread::spawn(move || drop(stdin.write_all(&input)));
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "OpenEXR refuses it: {ask:?}");
    output.stdout
}
