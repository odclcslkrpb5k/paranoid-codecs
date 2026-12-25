//! Conformance with libheif (its `heif-dec`): files its `heif-enc` makes, with each way colours are stored, grids and alpha.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod enc;

use paranoid_heic::{Limits, Raster, Way, decode_metered, probe};
use std::process::Command;

/// What libheif makes of a file.
fn libheif(data: &[u8]) -> Raster {
    let (from, to) = (enc::place("heic"), enc::place("png"));
    std::fs::write(&from, data).unwrap();
    enc::run(Command::new("heif-dec").args(["--quiet", "-C", "bilinear"]).arg(&from).arg(&to));
    let made = std::fs::read(&to).unwrap();
    std::fs::remove_file(&from).unwrap();
    std::fs::remove_file(&to).unwrap();
    paranoid_png::decode(&made, paranoid_png::Limits::default()).unwrap().raster
}

fn check(name: &str, data: &[u8]) {
    let theirs = libheif(data);
    let info = probe(data, Limits::default()).unwrap();
    let ours = decode_metered(data, Way::Stored, Limits::default(), &mut 0).unwrap();
    assert!(ours.missing.is_nothing(), "{name}");
    let raster = ours.raster;
    assert_eq!(raster.size(), theirs.size(), "{name}");
    assert_eq!(
        (info.width, info.height),
        (raster.size().width(), raster.size().height()),
        "{name}"
    );
    let (own, other) = (raster.channels(), theirs.channels());
    assert_eq!((info.grey, info.alpha), (own.count() < 3, own.alpha()), "{name}");
    assert_eq!(own.alpha(), other.alpha(), "{name}");
    // (At the edges of pictures with fewer colours both ways libheif 1.21.2 is wrong: see the test of edges.)
    let edges = usize::from(name.contains("420"));
    let (wide, high) = (long(info.width), long(info.height));
    let pairs = raster.samples().chunks(own.count()).zip(theirs.samples().chunks(other.count()));
    let mut most = 0;
    for (at, (a, b)) in pairs.enumerate() {
        let (x, y) = (at % wide, at / wide);
        if x < edges || y < edges || x + edges >= wide || y + edges >= high {
            continue;
        }
        let colour = |own: &[u8], i: usize| own[if own.len() < 3 { 0 } else { i }];
        for i in 0..3 {
            most = most.max(colour(a, i).abs_diff(colour(b, i)));
        }
        if own.alpha() {
            most = most.max(a[a.len() - 1].abs_diff(b[b.len() - 1]));
        }
    }
    // (Fewer colours of 8 bits it makes as many as pixels in 8 bits, and rounds twice.)
    let twice = info.depth == 8 && !name.contains("444") && !name.contains("-L");
    assert!(most <= 1 + u8::from(twice), "{name}: {most} from libheif");
}

fn long(v: u32) -> usize {
    usize::try_from(v).unwrap()
}

fn checks(all: &[(u32, (u32, u32), u32, &str)]) {
    std::thread::scope(|scope| {
        for part in all.chunks(all.len().div_ceil(6)) {
            scope.spawn(move || {
                for &(channels, size, depth, more) in part {
                    let name = format!("{channels} {size:?} {depth} {more}");
                    check(&name, &enc::file(channels, size, depth, more));
                }
            });
        }
    });
}

#[test]
fn every_way_colours_are_stored() {
    let mut all = Vec::new();
    for depth in [8, 10, 12] {
        for more in [
            "-p chroma=420 -q 80",
            "-p chroma=422 -q 80",
            "-p chroma=444 -q 80",
            "-p chroma=444 -q 80 --matrix_coefficients 1 --full_range_flag 0",
            "-p chroma=420 -q 80 --matrix_coefficients 9 --colour_primaries 9 --full_range_flag 0",
            "-L",
        ] {
            all.push((3, (150, 100), depth, more));
        }
        all.push((1, (150, 100), depth, "-q 80"));
        all.push((4, (150, 100), depth, "-q 80 -p chroma=444"));
        all.push((2, (150, 100), depth, "-q 80 -p chroma=420"));
    }
    all.push((3, (67, 45), 8, "-p chroma=420 -q 80"));
    all.push((3, (1, 1), 8, "-p chroma=444 -q 80"));
    all.push((3, (3, 2), 8, "-p chroma=444 -q 80"));
    checks(&all);
}

#[test]
fn grids() {
    checks(&[
        (3, (300, 200), 8, "-p chroma=420 -q 80 --cut-tiles 128"),
        (4, (300, 200), 8, "-p chroma=444 -q 80 --cut-tiles 128"),
        (3, (300, 200), 10, "-p chroma=422 -q 80 --cut-tiles 64"),
        (1, (130, 260), 8, "-q 80 --cut-tiles 128"),
    ]);
}

#[test]
fn edges_are_as_they_were_before() {
    // (At the outermost samples `heif-dec` of libheif 1.21.2 is as far as 69 from this picture, and inside 2.)
    let (width, height) = (150u32, 100u32);
    let one = |x: u32, y: u32| {
        [78 + 100 * x / width + 40 * y / height, 90 + 90 * y / height, 200 - 120 * x / width]
    };
    let rows: Vec<Vec<u8>> = (0..height)
        .map(|y| (0..width).flat_map(|x| one(x, y)).map(|v| u8::try_from(v).unwrap()).collect())
        .collect();
    let stored: Vec<u8> = rows.iter().flat_map(|row| [&[0], &row[..]].concat()).collect();
    let samples = rows.concat();
    let data = enc::made(3, (width, height), 8, &stored, "-p chroma=420 -q 95");
    let ours = decode_metered(&data, Way::Stored, Limits::default(), &mut 0).unwrap().raster;
    let far = ours.samples().iter().zip(&samples).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(far <= Some(4), "{far:?}");
}
