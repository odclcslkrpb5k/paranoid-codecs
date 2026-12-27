//! Conformance with libheif (its `heif-dec`): files its `heif-enc` makes, with each way colours are stored, grids and alpha.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod enc;

use paranoid_heic::{Frames, Info, Limits, Raster, Way, count, decode_metered, probe};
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

/// What libheif makes of a film.
fn libheif_film(data: &[u8], count: u32) -> Vec<Raster> {
    let folder = enc::place("shown");
    std::fs::create_dir(&folder).unwrap();
    let from = folder.join("film.heic");
    std::fs::write(&from, data).unwrap();
    let mut command = Command::new("heif-dec");
    command.args(["-S", "--ignore-editlist", "--quiet", "-C", "bilinear"]);
    enc::run(command.arg(&from).arg(folder.join("p.png")));
    let one = |i| {
        let made = std::fs::read(folder.join(format!("p-{i}.png"))).unwrap();
        paranoid_png::decode(&made, paranoid_png::Limits::default()).unwrap().raster
    };
    let all = (1..=count).map(one).collect();
    assert!(!folder.join(format!("p-{}.png", count + 1)).exists());
    std::fs::remove_dir_all(&folder).unwrap();
    all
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
    compare(name, info, &raster, &theirs);
}

fn compare(name: &str, info: Info, raster: &Raster, theirs: &Raster) {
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

/// How far the light of two pictures is apart at the most, and their alpha: of a film `heif-dec` takes the nearest colour whatever it is
/// told, where ours are between the colours stored, so that only what those are made with can be compared. Where a colour is at its end
/// it was cut off there, and nothing is known of the light.
fn apart(own: &Raster, other: &Raster) -> u8 {
    let (count, others) = (own.channels().count(), other.channels().count());
    let light = |own: &[u8]| -> Option<u32> {
        let own = own.first_chunk::<3>()?;
        let is_cut = own.iter().any(|own| [0, 255].contains(own));
        // (BT.601's shares of 1000, by which the encoder is told to make them.)
        let [red, green, blue] = own.map(u32::from);
        (!is_cut).then_some((299 * red + 587 * green + 114 * blue + 500) / 1000)
    };
    let (mut most, mut seen) = (0, 0);
    let pairs = own.samples().chunks(count).zip(other.samples().chunks(others));
    for (a, b) in pairs {
        if let (Some(a), Some(b)) = (light(a), light(b)) {
            most = most.max(u8::try_from(a.abs_diff(b)).unwrap());
            seen += 1;
        }
        if count == 4 {
            most = most.max(a[3].abs_diff(b[3]));
        }
    }
    assert!(seen * 2 > own.samples().len() / count, "too few are compared: {seen}");
    most
}

/// Films as they are shown: pictures come in another order than they are stored in.
#[test]
fn films() {
    const COUNT: u32 = 9;
    std::thread::scope(|scope| {
        for (channels, depth, time, more) in [
            (3, 8, 40, "--fps 25 --gop-structure unrestricted -p chroma=420"),
            (3, 10, 40, "--fps 25 --gop-structure low-delay -p chroma=420"),
            (3, 8, 100, "--fps 10 --gop-structure intra-only -p chroma=444"),
            (3, 12, 70, "--timebase 1000 --duration 70 --gop-structure unrestricted -p chroma=444"),
            (1, 8, 40, "--fps 25 --gop-structure unrestricted"),
            (4, 8, 40, "--fps 25 --gop-structure unrestricted -p chroma=420"),
            (3, 8, 40, "--fps 25 --repetitions 3 --max-keyframe-distance 4 -p chroma=420"),
        ] {
            scope.spawn(move || {
                let name = format!("film {channels} {depth} {more}");
                let data = enc::film(channels, (150, 100), depth, COUNT, more);
                let theirs = libheif_film(&data, COUNT);
                assert_eq!(count(&data, Limits::default()), Ok(COUNT), "{name}");
                let info = probe(&data, Limits::default()).unwrap();
                // (One that is to play once does not say so: such films play for ever, as in browsers.)
                let plays = if more.contains("repetitions") { 3 } else { 0 };
                assert_eq!(info.plays, Some(plays), "{name}");
                assert_eq!(info.film_size, Some((150, 100)), "{name}");
                let mut frames = Frames::new(&data, Way::Stored, Limits::default()).unwrap();
                for (at, theirs) in theirs.iter().enumerate() {
                    let own = frames.next_frame().unwrap().unwrap();
                    assert!(own.image.missing.is_nothing(), "{name} {at}");
                    assert_eq!(own.duration, time, "{name} {at}");
                    let (name, own) = (format!("{name} {at}"), own.image.raster);
                    assert_eq!(own.size(), theirs.size(), "{name}");
                    assert_eq!(own.channels().alpha(), channels == 4, "{name}");
                    if more.contains("420") {
                        let far = apart(&own, theirs);
                        assert!(far <= 2, "{name}: {far} from libheif");
                    } else {
                        compare(&name, info, &own, theirs);
                    }
                }
                assert_eq!(frames.next_frame(), Ok(None), "{name}");
            });
        }
    });
}
