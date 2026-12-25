//! Conformance with libavif (tools/reference/avif.c): files `avifenc` makes, with each way colours are stored, grids,
//! alpha, and what is to be done with a picture.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod enc;

use paranoid_avif::{Frames, Limits, Raster, Way, count, decode_metered, probe};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/avif.c");
        let out =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("avif-ref-{}", std::process::id()));
        let built = Command::new("cc")
            .args(["-O1", "-o"])
            .arg(&out)
            .args([source, "-lavif"])
            .status()
            .unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

/// What libavif makes of a file: the numbers it says, and red, green, blue and alpha.
fn libavif(name: &str, data: &[u8]) -> (Vec<i64>, Vec<u8>) {
    line(run(name, data, &[]))
}

/// The numbers on a line, and what comes after it.
fn line(mut all: Vec<u8>) -> (Vec<i64>, Vec<u8>) {
    let end = all.iter().position(|&v| v == b'\n').unwrap();
    let rest = all.split_off(end + 1);
    let head = String::from_utf8(all).unwrap();
    (head.split_whitespace().map(|v| v.parse().unwrap()).collect(), rest)
}

fn run(name: &str, data: &[u8], more: &[&str]) -> Vec<u8> {
    let mut child = Command::new(program())
        .args(more)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(out.status.success(), "{name}: libavif refuses it");
    out.stdout
}

/// What is to be seen of a picture, as the standard has it said: cut, then turned, then mirrored.
fn put(head: &[i64], samples: &[u8]) -> ((usize, usize), Vec<[u8; 4]>) {
    let long = |v: i64| usize::try_from(v).unwrap();
    let (wide, high) = (long(head[0]), long(head[1]));
    let mut rows: Vec<Vec<[u8; 4]>> =
        samples.chunks(wide * 4).map(|row| row.as_chunks().0.to_vec()).collect();
    assert_eq!(rows.len(), high);
    if head[8] > 0 {
        // (Here the middle is moved by whole numbers and halves, and no less than nothing.)
        let (w, h) = (long(head[7] / head[8]), long(head[9] / head[10]));
        let from = |whole: usize, own: usize, far: i64, by: i64| {
            (long(i64::try_from(whole - own).unwrap() * by + 2 * far)) / (2 * long(by))
        };
        let (x, y) = (from(wide, w, head[11], head[12]), from(high, h, head[13], head[14]));
        rows = rows[y..y + h].iter().map(|row| row[x..x + w].to_vec()).collect();
    }
    for _ in 0..head[5] {
        let wide = rows[0].len();
        rows = (0..wide).rev().map(|x| rows.iter().map(|row| row[x]).collect()).collect();
    }
    match head[6] {
        0 => rows.reverse(),
        1 => rows.iter_mut().for_each(|row| row.reverse()),
        _ => {}
    }
    ((rows[0].len(), rows.len()), rows.concat())
}

fn check(name: &str, data: &[u8]) {
    let (head, samples) = libavif(name, data);
    let (size, theirs) = put(&head, &samples);
    let info = probe(data, Limits::default()).unwrap();
    let ours = decode_metered(data, Way::Stored, Limits::default(), &mut 0).unwrap();
    assert!(ours.missing.is_nothing(), "{name}");
    let raster = ours.raster;
    let long = |v: u32| usize::try_from(v).unwrap();
    assert_eq!((long(raster.size().width()), long(raster.size().height())), size, "{name}");
    assert_eq!((long(info.width), long(info.height)), size, "{name}");
    let own = (info.depth.into(), info.grey.into(), info.alpha.into());
    assert_eq!(own, (head[2], head[3], head[4]), "{name}");
    let colours = info.colours;
    let own: [i64; 4] = [
        colours.primaries.into(),
        colours.transfer.into(),
        colours.matrix.into(),
        colours.full.into(),
    ];
    assert_eq!(own, head[15..19], "{name}");
    let channels = raster.channels();
    assert_eq!((channels.count() < 3, channels.alpha()), (info.grey, info.alpha), "{name}");
    compare(name, &raster, &theirs);
}

/// They are the same but for 1 of 255.
fn compare(name: &str, raster: &Raster, theirs: &[[u8; 4]]) {
    let channels = raster.channels();
    let grey = channels.count() < 3;
    let (mut most, mixed) = (0, name.contains("--premultiply"));
    for (ours, theirs) in raster.samples().chunks(channels.count()).zip(theirs) {
        let colours = if grey { 1 } else { 3 };
        for (a, b) in ours[..colours].iter().zip(theirs) {
            // (libavif takes alpha out of bytes, where what was rounded grows.)
            let room = if mixed { 255u8.div_ceil(theirs[3].max(1)) } else { 0 };
            most = most.max(a.abs_diff(*b).saturating_sub(room));
        }
        if channels.alpha() {
            most = most.max(ours[colours].abs_diff(theirs[3]));
        }
    }
    assert!(most <= 1, "{name}: {most} from libavif");
}

fn checks(all: &[(&str, (u32, u32), u32, &str)]) {
    std::thread::scope(|scope| {
        for part in all.chunks(all.len().div_ceil(6)) {
            scope.spawn(move || {
                for &(kind, size, depth, more) in part {
                    check(&format!("{kind} {size:?} {more}"), &enc::file(kind, size, depth, more));
                }
            });
        }
    });
}

#[test]
fn every_way_colours_are_stored() {
    let mut all = Vec::new();
    for (kind, depth) in [
        ("420jpeg", 8),
        ("420p10", 10),
        ("420p12", 12),
        ("422", 8),
        ("422p10", 10),
        ("422p12", 12),
        ("444", 8),
        ("444p10", 10),
        ("444p12", 12),
        ("mono", 8),
    ] {
        for more in [
            "--cicp 1/13/1 -r limited",
            "--cicp 9/16/9 -r full",
            "--cicp 1/13/6 -r limited",
            "--cicp 12/13/12 -r full",
        ] {
            all.push((kind, (67, 45), depth, more));
        }
    }
    all.push(("444", (67, 45), 8, "--cicp 1/13/0 -r full"));
    all.push(("444p10", (67, 45), 10, "--cicp 1/13/0 -r limited"));
    all.push(("444", (67, 45), 8, "--cicp 1/13/8 -r full"));
    all.push(("420jpeg", (67, 45), 8, "--cicp 4/4/4 -r limited"));
    all.push(("422p10", (67, 45), 10, "--cicp 7/7/7 -r limited"));
    all.push(("420jpeg", (1, 1), 8, "--cicp 1/13/6 -r full"));
    all.push(("420jpeg", (2, 5), 8, "--cicp 1/13/6 -r full"));
    checks(&all);
}

#[test]
fn alpha_and_grids() {
    checks(&[
        ("444alpha", (80, 50), 8, "--cicp 1/13/6 -r full"),
        ("444alpha", (80, 50), 8, "--cicp 1/13/6 -r limited --qalpha 100"),
        ("444alpha", (80, 50), 8, "--cicp 1/13/1 -r full --premultiply --qalpha 100"),
        ("420jpeg", (130, 128), 8, "--cicp 1/13/6 -r full --grid 2x2"),
        ("422p10", (200, 150), 10, "--cicp 1/13/6 -r limited --grid 3x2"),
        ("444alpha", (192, 128), 8, "--cicp 1/13/6 -r full --grid 3x2"),
        ("mono", (128, 192), 8, "--cicp 1/13/6 -r full --grid 1x3"),
        ("444", (131, 67), 8, "--cicp 1/13/0 -r full --grid 2x1"),
    ]);
}

#[test]
fn pictures_are_cut_turned_and_mirrored() {
    let mut all = Vec::new();
    for more in [
        "--irot 1",
        "--irot 2",
        "--irot 3",
        "--imir 0",
        "--imir 1",
        "--irot 1 --imir 0",
        "--irot 3 --imir 1",
        "--clap 40,1,20,1,0,1,0,1",
        "--clap 40,1,20,1,5,1,3,1",
        "--clap 41,1,21,1,1,2,1,2 --irot 1 --imir 1",
        "--irot 1 --imir 1 --grid 1x1",
    ] {
        all.push(("444", (66, 40), 8, more));
        all.push(("444alpha", (66, 40), 8, more));
        all.push(("mono", (66, 40), 8, more));
    }
    checks(&all);
}

#[test]
fn layers() {
    checks(&[
        ("420jpeg", (150, 100), 8, "--cicp 1/13/6 -r full --progressive"),
        ("444p10", (150, 100), 10, "--cicp 1/13/6 -r limited --progressive"),
        ("mono", (90, 70), 8, "--cicp 1/13/6 -r full --progressive"),
        ("444alpha", (150, 100), 8, "--cicp 1/13/6 -r full --progressive"),
    ]);
}

#[test]
fn films() {
    const COUNT: u32 = 7;
    for (kind, depth, more) in [
        ("420jpeg", 8, "--cicp 1/13/6 -r full --fps 25"),
        ("420p10", 10, "--cicp 9/13/9 -r limited --timescale 1000 --duration 70 -k 3"),
        ("422", 8, "--cicp 1/13/1 -r limited --repetition-count 3"),
        ("444p12", 12, "--cicp 1/13/6 -r full --repetition-count 0"),
        ("mono", 8, "--cicp 1/13/6 -r full --repetition-count infinite"),
        ("444alpha", 8, "--cicp 1/13/6 -r full --fps 7"),
        ("444alpha", 8, "--cicp 1/13/6 -r full --premultiply --qalpha 100"),
    ] {
        let name = format!("film {kind} {more}");
        let data = enc::film(kind, (150, 100), depth, more, COUNT);
        let (head, mut rest) = line(run(&name, &data, &["film"]));
        assert_eq!(head[0], i64::from(COUNT), "{name}");
        assert_eq!(count(&data, Limits::default()), Ok(COUNT), "{name}");
        // (libavif says how often it plays again; less than nothing is for ever, or that nothing is said.)
        let plays = u32::try_from(head[1] + 1).unwrap_or(0);
        assert_eq!(probe(&data, Limits::default()).unwrap().plays, Some(plays), "{name}");
        let mut frames = Frames::new(&data, Way::Stored, Limits::default()).unwrap();
        for _ in 0..COUNT {
            let own = frames.next_frame().unwrap().unwrap();
            assert!(own.image.missing.is_nothing(), "{name}");
            let (head, mut samples) = line(rest);
            assert_eq!(i64::from(own.duration), head[0], "{name}");
            let raster = own.image.raster;
            let size = (raster.size().width().into(), raster.size().height().into());
            assert_eq!(size, (head[1], head[2]), "{name}");
            rest = samples.split_off(150 * 100 * 4);
            compare(&name, &raster, samples.as_chunks().0);
        }
        assert!(rest.is_empty() && frames.next_frame() == Ok(None), "{name}");
    }
}
