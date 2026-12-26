//! Conformance with `dav1d` (tools/reference/dav1d.c), to the last bit: frames made by `aomenc` with every tool it has.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod aom;

use aom::{Asked, Drawn, film, frame};
use paranoid_av1::{Decoder, Limits, Picture, decode};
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
        for v in &plane.samples {
            all.extend(&v.to_le_bytes()[..if format.depth > 8 { 2 } else { 1 }]);
        }
    }
}

fn same(all: &[u8], theirs: &[u8], asked: Asked) {
    let first = all.iter().zip(theirs).position(|(a, b)| a != b);
    assert_eq!((first, all.len()), (None, theirs.len()), "{asked:?}");
}

fn check(asked: Asked) {
    let data = frame(asked);
    let ours = decode(&data, Limits::default()).unwrap();
    assert!(ours.complete, "{asked:?}");
    let mut all = Vec::new();
    written(&ours, &mut all);
    same(&all, &dav1d(&data), asked);
}

/// So many frames, each made of others.
fn check_film(asked: Asked) {
    const COUNT: u32 = 9;
    let film = film(asked, COUNT);
    let mut decoder = Decoder::new(Limits::default());
    let (mut all, mut count) = (Vec::new(), 0);
    for data in &film {
        if let Some(ours) = decoder.picture(data).unwrap() {
            assert!(ours.complete && ours.more.is_none(), "{asked:?}");
            written(&ours, &mut all);
            count += 1;
        }
    }
    assert_eq!(count, COUNT, "{asked:?}");
    same(&all, &dav1d(&film.concat()), asked);
}

/// All of them, some at once.
fn checks(all: &[Asked], check: fn(Asked)) {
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
    checks(&all, check);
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
    // Grain of colours where the last column and row are of one of light; and as much as there is at that light (15).
    for more in ["--film-grain-test=5", "--film-grain-test=15"] {
        for layout in [0, 1, 2] {
            all.push(Asked { size: (131, 77), layout, more, ..PLAIN });
        }
    }
    // An average of 5 by 5 around the last row, where the rows are odd.
    all.push(Asked {
        drawn: Drawn::Noise,
        size: (99, 151),
        depth: 10,
        coarse: 20,
        more: "--enable-restoration=1 --cpu-used=1 --enable-cdef=0",
        ..PLAIN
    });
    checks(&all, check);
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
    // Colours as bright as there are, and next to each other as much of the last plane.
    for (layout, coarse, more) in [
        (0, 10, "--tune-content=screen --cpu-used=1"),
        (2, 10, "--tune-content=screen --cpu-used=1"),
        (2, 0, "--tune-content=screen --cpu-used=1 --enable-intrabc=0"),
    ] {
        all.push(Asked { drawn: Drawn::Colours, size: (160, 160), layout, coarse, more, ..PLAIN });
    }
    checks(&all, check);
}

#[test]
fn squares_in_four_that_end_at_the_edge() {
    let mut all = Vec::new();
    for (layout, size, coarse, more) in
        [(0, (210, 114), 45, "--cpu-used=1"), (3, (178, 114), 25, "--cpu-used=0")]
    {
        all.push(Asked { drawn: Drawn::Screen, size, layout, coarse, more, ..PLAIN });
    }
    all.push(Asked { size: (306, 66), coarse: 45, more: "--cpu-used=1", ..PLAIN });
    checks(&all, check);
}

/// Found by counting what films have: those of [`films`] had none of it.
#[test]
fn films_of_large_and_split_blocks_and_without_loss() {
    let mut all = Vec::new();
    for (size, coarse, more) in [
        // Transforms split twice.
        ((136, 224), 30, "--cpu-used=0 --sb-size=128 --min-partition-size=64"),
        // Blocks that go so far past the edge that whole transforms are there.
        ((224, 224), 20, "--cpu-used=2 --sb-size=128 --min-partition-size=128"),
        // Blocks of 128 by 64 with something left after prediction.
        ((352, 296), 45, "--cpu-used=2 --sb-size=128 --min-partition-size=64"),
        ((114, 98), 0, "--cpu-used=3"),
    ] {
        all.push(Asked { size, coarse, more, ..PLAIN });
    }
    checks(&all, check_film);
}

/// All of the frame turns and grows at once, and segments are as they were in the frame before.
#[test]
fn films_that_a_camera_makes() {
    let mut all = Vec::new();
    for (drawn, size, coarse, more) in [
        (Drawn::Camera, (200, 136), 40, "--cpu-used=2"),
        (Drawn::Camera, (200, 136), 25, "--cpu-used=3 --resize-mode=2 --lag-in-frames=0"),
        (Drawn::Camera, (200, 136), 25, "--cpu-used=1 --resize-mode=1 --resize-denominator=11"),
        // Masks in blocks too large for wedges.
        (Drawn::Camera, (224, 224), 20, "--cpu-used=1 --min-partition-size=64"),
        (Drawn::Screen, (200, 136), 45, "--cpu-used=2 --aq-mode=1"),
        (Drawn::Noise, (200, 136), 45, "--cpu-used=3 --aq-mode=1"),
    ] {
        all.push(Asked { drawn, size, coarse, more, ..PLAIN });
    }
    all.push(Asked {
        drawn: Drawn::Camera,
        layout: 2,
        depth: 10,
        coarse: 40,
        more: "--cpu-used=2",
        ..PLAIN
    });
    checks(&all, check_film);
}

#[test]
fn films() {
    let mut all = Vec::new();
    for (layout, depth) in [(0, 8), (2, 8), (3, 8), (0, 10), (0, 12)] {
        for (drawn, coarse) in [(Drawn::Waves, 12), (Drawn::Waves, 45), (Drawn::Screen, 30)] {
            all.push(Asked { drawn, layout, depth, coarse, more: "--cpu-used=4", ..PLAIN });
        }
    }
    for more in [
        "--cpu-used=1",
        "--cpu-used=3 --lag-in-frames=0",
        "--cpu-used=3 --sb-size=64 --tile-columns=1 --tile-rows=1",
        "--cpu-used=3 --max-partition-size=8",
        "--cpu-used=3 --reduced-reference-set=1",
        "--cpu-used=3 --enable-obmc=0",
        "--cpu-used=3 --enable-warped-motion=0",
        "--cpu-used=3 --enable-global-motion=0",
        "--cpu-used=3 --enable-cdef=0 --enable-restoration=0 --loopfilter-control=0",
        "--cpu-used=3 --error-resilient=1",
        "--cpu-used=3 --sframe-dist=3",
        "--cpu-used=3 --frame-parallel=1",
        "--cpu-used=3 --cdf-update-mode=2",
        "--cpu-used=3 --aq-mode=1 --deltaq-mode=1 --delta-lf-mode=1",
        "--cpu-used=3 --film-grain-test=3",
        "--cpu-used=3 --resize-mode=1 --resize-denominator=11 --resize-kf-denominator=16",
        "--cpu-used=3 --resize-mode=2 --lag-in-frames=0",
        "--cpu-used=3 --superres-mode=2",
    ] {
        all.push(Asked { coarse: 25, more, ..PLAIN });
    }
    // Blocks that lap over more than they may, some of which are of this frame.
    let more = "--rt --cpu-used=5 --aq-mode=3 --lag-in-frames=0";
    all.push(Asked { size: (320, 256), coarse: 45, more, ..PLAIN });
    // Small blocks that move as the frame does; and as large ones as there are of a frame twice as large.
    let more = "--cpu-used=1 --max-partition-size=8";
    all.push(Asked { drawn: Drawn::Screen, size: (136, 104), coarse: 15, more, ..PLAIN });
    let more = "--cpu-used=4 --resize-mode=1 --resize-denominator=16 --resize-kf-denominator=8 --sb-size=128 --min-partition-size=128";
    all.push(Asked { drawn: Drawn::Camera, size: (520, 400), coarse: 40, more, ..PLAIN });
    checks(&all, check_film);
}
