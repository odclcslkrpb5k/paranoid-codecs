//! Conformance with `libde265` (tools/reference/hevc.c), to the last bit: pictures made by `x265` with every tool it has.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod x265;

use paranoid_hevc::{Limits, Picture, decode, units};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use x265::{Asked, Drawn, stream, wide};

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/hevc.c");
        let out =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("de265-{}", std::process::id()));
        let built = Command::new("cc")
            .args(["-O1", "-o"])
            .arg(&out)
            .args([source, "-lde265"])
            .status()
            .unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

fn de265(data: &[u8]) -> Vec<u8> {
    let mut child = Command::new(program())
        .arg("3")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(
        output.status.success(),
        "libde265 refuses it: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

/// A picture as the program writes it.
fn written(ours: &Picture, all: &mut Vec<u8>) {
    let format = ours.format;
    let layout = match (format.grey, format.halved) {
        (true, _) => 0,
        (_, (true, true)) => 1,
        (_, (true, false)) => 2,
        _ => 3,
    };
    all.extend(format!("{} {} {} {layout}\n", ours.width, ours.height, format.depth).as_bytes());
    for plane in &ours.planes {
        for v in wide(plane) {
            all.extend(&v.to_le_bytes()[..if format.depth > 8 { 2 } else { 1 }]);
        }
    }
}

fn same(all: &[u8], theirs: &[u8], asked: Asked) {
    let first = all.iter().zip(theirs).position(|(a, b)| a != b);
    assert_eq!((first, all.len()), (None, theirs.len()), "{asked:?}");
}

fn check(asked: Asked) {
    let data = stream(asked);
    let units: Vec<&[u8]> = units(&data).collect();
    let ours = decode(&units, Limits::default()).unwrap();
    assert!(ours.complete, "{asked:?}");
    let mut all = Vec::new();
    written(&ours, &mut all);
    same(&all, &de265(&data), asked);
}

/// All of them, some at once.
fn checks(all: &[Asked], check: fn(Asked)) {
    let wrong = std::sync::atomic::AtomicUsize::new(0);
    let wrong_ones = &wrong;
    std::thread::scope(|scope| {
        for part in all.chunks(all.len().div_ceil(6)) {
            scope.spawn(move || {
                for &asked in part {
                    if std::panic::catch_unwind(|| check(asked)).is_err() {
                        wrong_ones.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    }
                }
            });
        }
    });
    assert_eq!(wrong.into_inner(), 0, "of {}", all.len());
}

const PLAIN: Asked =
    Asked { drawn: Drawn::Waves, size: (200, 136), layout: 0, depth: 8, coarse: 30, more: "" };

#[test]
fn every_layout_and_depth() {
    let mut all = Vec::new();
    for layout in 0..4 {
        for depth in [8, 10, 12] {
            for (drawn, size, coarse) in [
                (Drawn::Waves, (134, 78), 20),
                (Drawn::Screen, (160, 96), 40),
                (Drawn::Noise, (66, 70), 5),
                (Drawn::Waves, (72, 68), 0),
            ] {
                all.push(Asked { drawn, size, layout, depth, coarse, ..PLAIN });
            }
        }
    }
    checks(&all, check);
}

#[test]
fn every_tool() {
    let mut all = Vec::new();
    for more in [
        "--ctu 16",
        "--ctu 32 --min-cu-size 16",
        "--ctu 64 --min-cu-size 32",
        "--max-tu-size 4 --tu-intra-depth 1",
        "--max-tu-size 8",
        "--tu-intra-depth 4 --rd 6 --preset veryslow",
        "--wpp",
        "--wpp --slices 3",
        "--wpp --slices 2",
        "--tskip",
        "--tskip --preset slower",
        "--cu-lossless --rd 6 --preset slower",
        "--lossless",
        "--no-signhide",
        "--no-strong-intra-smoothing",
        "--constrained-intra",
        "--aq-mode 3 --aq-strength 2 --qg-size 8",
        "--aq-mode 1 --aq-strength 3 --qg-size 16",
        "--cbqpoffs 6 --crqpoffs -9",
        "--scaling-list default",
        "--no-deblock --no-sao",
        "--no-deblock",
        "--no-sao",
        "--deblock 3:-2 --sao-non-deblock",
        "--deblock -6:6 --aq-mode 2",
    ] {
        for (layout, depth, coarse) in [(0, 8, 30), (2, 10, 22), (1, 12, 37), (3, 8, 12)] {
            for drawn in [Drawn::Waves, Drawn::Screen] {
                all.push(Asked { drawn, layout, depth, coarse, more, ..PLAIN });
            }
        }
    }
    checks(&all, check);
}
