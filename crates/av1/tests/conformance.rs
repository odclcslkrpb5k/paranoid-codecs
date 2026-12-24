//! Conformance with `dav1d` (tools/reference/dav1d.c), to the last bit: frames made by `aomenc` with every tool it has for
//! frames that need no other.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod aom;

use aom::{Asked, Drawn, frame};
use paranoid_av1::{Limits, decode};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/dav1d.c");
        let out =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dav1d-{}", std::process::id()));
        let built = Command::new("cc")
            .args(["-O1", "-o"])
            .arg(&out)
            .args([source, "-ldav1d"])
            .status()
            .unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

fn dav1d(data: &[u8]) -> Vec<u8> {
    let mut child = Command::new(program())
        .arg("15")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let output = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(output.status.success(), "dav1d refuses it");
    output.stdout
}

fn check(asked: Asked) {
    let data = frame(asked);
    let ours = decode(&data, Limits::default()).unwrap();
    assert!(ours.complete, "{asked:?}");
    let format = ours.format;
    let layout = match (format.grey, format.halved) {
        (true, _) => 0,
        (_, (true, true)) => 1,
        (_, (true, false)) => 2,
        _ => 3,
    };
    let mut all =
        format!("{} {} {} {layout}\n", ours.width, ours.height, format.depth).into_bytes();
    for plane in &ours.planes {
        for v in &plane.samples {
            all.extend(&v.to_le_bytes()[..if format.depth > 8 { 2 } else { 1 }]);
        }
    }
    let theirs = dav1d(&data);
    let first = all.iter().zip(&theirs).position(|(a, b)| a != b);
    assert_eq!((first, all.len()), (None, theirs.len()), "{asked:?}");
}

/// All of them, some at once.
fn checks(all: &[Asked]) {
    std::thread::scope(|scope| {
        for part in all.chunks(all.len().div_ceil(6)) {
            scope.spawn(|| part.iter().for_each(|&asked| check(asked)));
        }
    });
}

const PLAIN: Asked =
    Asked { drawn: Drawn::Waves, size: (200, 136), layout: 0, depth: 8, coarse: 30, more: "" };

#[test]
fn every_layout_and_depth() {
    let mut all = Vec::new();
    for layout in 0..4 {
        for depth in [8, 10, 12] {
            for (drawn, size, coarse) in [
                (Drawn::Waves, (131, 77), 20),
                (Drawn::Screen, (160, 96), 40),
                (Drawn::Noise, (66, 70), 5),
                (Drawn::Waves, (70, 33), 0),
                (Drawn::Waves, (1, 1), 30),
            ] {
                all.push(Asked { drawn, size, layout, depth, coarse, ..PLAIN });
            }
        }
    }
    checks(&all);
}

#[test]
fn every_tool() {
    let mut all = Vec::new();
    for more in [
        "--sb-size=64",
        "--sb-size=128",
        "--tile-columns=1 --tile-rows=1 --sb-size=64",
        "--enable-qm=1 --qm-min=0 --qm-max=8",
        "--enable-qm=1 --qm-min=8 --qm-max=15",
        "--aq-mode=1",
        "--aq-mode=2",
        "--deltaq-mode=3",
        "--deltaq-mode=2 --delta-lf-mode=1",
        "--reduced-tx-type-set=1",
        "--cdf-update-mode=0",
        "--sharpness=3",
        "--sharpness=7",
        "--max-partition-size=8",
        "--min-partition-size=32",
        "--enable-cdef=0",
        "--enable-restoration=0",
        "--enable-restoration=1 --cpu-used=3",
        "--enable-filter-intra=0 --enable-intra-edge-filter=0",
        "--film-grain-test=1",
        "--film-grain-test=5",
        "--film-grain-test=10",
        "--film-grain-test=16",
        "--superres-mode=1 --superres-denominator=9 --superres-kf-denominator=9",
        "--superres-mode=1 --superres-denominator=13 --superres-kf-denominator=13 --enable-restoration=1",
        "--superres-mode=1 --superres-denominator=16 --superres-kf-denominator=16 --film-grain-test=5",
    ] {
        for (layout, depth, coarse) in [(0, 8, 35), (2, 10, 20), (1, 12, 50), (3, 10, 10)] {
            // (avifenc, which makes those of 12 bits with more colours, does not stretch.)
            let layout = if more.contains("superres") && depth == 12 { 0 } else { layout };
            all.push(Asked { layout, depth, coarse, more, ..PLAIN });
        }
    }
    checks(&all);
}

#[test]
fn copied_blocks_and_palettes() {
    let mut all = Vec::new();
    for layout in 0..3 {
        for (depth, coarse, more) in [
            (8, 10, "--tune-content=screen"),
            (10, 30, "--tune-content=screen --cpu-used=3"),
            (8, 0, "--tune-content=screen --cpu-used=3"),
            (8, 25, "--tune-content=screen --sb-size=64 --tile-columns=1 --cpu-used=4"),
            (12, 45, "--tune-content=screen --enable-intrabc=0"),
        ] {
            all.push(Asked { drawn: Drawn::Screen, size: (420, 260), layout, depth, coarse, more });
        }
    }
    checks(&all);
}
