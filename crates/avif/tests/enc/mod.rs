//! Files made by libavif's `avifenc`, of pictures drawn here; and boxes, for those it does not make.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: made pictures and a program known to be good, where a failure is a test failure"
)]

use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Pictures as a `y4m` file: waves with some noise, that move. `kind` is what it calls how colours are laid out.
fn pictures(
    kind: &str,
    (width, height): (u32, u32),
    depth: u32,
    full: bool,
    count: u32,
) -> Vec<u8> {
    let planes: &[(u32, u32)] = match kind.get(..3).unwrap() {
        "420" => &[(0, 0), (1, 1), (1, 1)],
        "422" => &[(0, 0), (1, 0), (1, 0)],
        "444" if kind.contains("alpha") => &[(0, 0); 4],
        "444" => &[(0, 0); 3],
        _ => &[(0, 0)],
    };
    let range = if full { "FULL" } else { "LIMITED" };
    let mut out =
        format!("YUV4MPEG2 W{width} H{height} F1:1 Ip A1:1 C{kind} XCOLORRANGE={range}\n")
            .into_bytes();
    let mut chance = 0x9E37_79B9u32;
    for (t, (plane, (x_half, y_half))) in
        (0..count).flat_map(|t| (1u32..).zip(planes).map(move |own| (t, own)))
    {
        if plane == 1 {
            out.extend(b"FRAME\n");
        }
        for y in 0..height.div_ceil(1 << y_half) {
            for x in 0..width.div_ceil(1 << x_half) {
                chance ^= chance << 13;
                chance ^= chance >> 17;
                chance ^= chance << 5;
                let wave = |v: u32, long: u32| (v % long).min(long - v % long) * 200 / long;
                let v = wave((x << x_half) + t * 3 + (y << y_half) * plane / 2, 50 + 23 * plane);
                let v = (v + wave((y << y_half) + t, 70) + chance % 9 + 20).min(255) << (depth - 8);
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

/// A file made with what the encoder is told. (Whether samples are of all levels it takes from the picture.)
pub(crate) fn file(kind: &str, size: (u32, u32), depth: u32, more: &str) -> Vec<u8> {
    film(kind, size, depth, more, 1)
}

/// The same of so many pictures, which are a film.
pub(crate) fn film(kind: &str, size: (u32, u32), depth: u32, more: &str, count: u32) -> Vec<u8> {
    static NUMBER: AtomicUsize = AtomicUsize::new(0);
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let out = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let out = out.join(format!("avif-{}-{number}.avif", std::process::id()));
    let mut command = Command::new("avifenc");
    command.args(["-c", "aom", "-j", "1", "-s", "8", "-q", "70", "--ignore-exif", "--ignore-xmp"]);
    command.args(more.split_whitespace()).arg("--stdin").arg(&out).stdout(Stdio::null());
    let mut child = command.stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    // (When it does not like what it is told it does not read: it then says why.)
    let _written = child.stdin.take().unwrap().write_all(&pictures(
        kind,
        size,
        depth,
        more.contains("-r full"),
        count,
    ));
    let ended = child.wait_with_output().unwrap();
    let why = String::from_utf8_lossy(&ended.stderr);
    assert!(ended.status.success(), "{kind} {size:?} {more}: {why}");
    let data = std::fs::read(&out).unwrap();
    std::fs::remove_file(&out).unwrap();
    data
}
