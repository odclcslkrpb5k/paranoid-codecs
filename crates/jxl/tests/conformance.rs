//! Conformance with libjxl (tools/reference/jxl.c): the files of JPEG XL's own conformance suite (/opt/jxl-tests in the
//! build image), and files `cjxl` makes, with each way of storing a picture it has.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod enc;
#[path = "enc/hand.rs"]
mod hand;

use enc::Kind;
use hand::{Frame, Head, Taken, distances, file_after, file_of, halves, number, numbers, sides};
use paranoid_jxl::{
    Frames, Image, Limits, Way, count, decode_light, decode_metered, probe, profile,
};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering};

fn program() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let source = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tools/reference/jxl.c");
        let out =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("jxl-ref-{}", std::process::id()));
        let mut cc = Command::new("cc");
        let built = cc.args(["-O1", "-o"]).arg(&out).args([source, "-ljxl"]).status().unwrap();
        assert!(built.success(), "the reference does not compile");
        out
    })
}

/// What libjxl makes of a file: the numbers it says, the profile, and for each pixel red, green, blue, alpha and black.
struct Theirs {
    said: Vec<i64>,
    profile: Vec<u8>,
    pixels: Vec<[f32; 5]>,
}

fn libjxl(name: &str, data: &[u8], light: bool) -> Theirs {
    let (said, profile, samples) = run(name, data, light.then_some("light"));
    let pixels = pixels(&samples);
    Theirs { said, profile, pixels }
}

/// Of each, red, green, blue, alpha and black.
fn pixels(samples: &[u8]) -> Vec<[f32; 5]> {
    let floats: Vec<f32> = samples.as_chunks().0.iter().map(|v| f32::from_ne_bytes(*v)).collect();
    floats.as_chunks().0.to_vec()
}

/// The numbers it says, the profile and all that comes after.
fn run(name: &str, data: &[u8], how: Option<&str>) -> (Vec<i64>, Vec<u8>, Vec<u8>) {
    let mut command = Command::new(program());
    command.args(how).stdin(Stdio::piped()).stdout(Stdio::piped());
    let mut child = command.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let input = data.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input).unwrap());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(out.status.success(), "{name}: libjxl refuses it");
    let end = out.stdout.iter().position(|&v| v == b'\n').unwrap();
    let (head, rest) = out.stdout.split_at(end);
    let said: Vec<i64> =
        str::from_utf8(head).unwrap().split_whitespace().map(|v| v.parse().unwrap()).collect();
    let (profile, samples) = rest[1..].split_at(said[7].try_into().unwrap());
    (said, profile.to_vec(), samples.to_vec())
}

/// Compares what is stored, as bytes, and all that is said of it.
fn check(name: &str, data: &[u8]) {
    let limits = Limits::default();
    let Theirs { said, profile: icc, pixels } = libjxl(name, data, false);
    let info = probe(data, limits).unwrap();
    let ours = decode_metered(data, Way::Stored, None, limits, &mut 0).unwrap();
    assert!(ours.missing.is_nothing(), "{name}: {:?}", ours.missing);
    let (size, channels) = (ours.raster.size(), ours.raster.channels());
    assert_eq!((size.width(), size.height()), (info.width, info.height), "{name}");
    assert_eq!((channels.count() < 3, channels.alpha()), (info.grey, info.alpha), "{name}");
    let own: [i64; 6] = [
        info.width.into(),
        info.height.into(),
        if info.grey { 1 } else { 3 },
        info.alpha.into(),
        info.depth.into(),
        info.plays.map_or(-1, i64::from),
    ];
    assert_eq!(own, said[..6], "{name}");
    if let Some(own) = profile(data, limits).unwrap() {
        assert!(own == icc, "{name}: another profile");
    }
    alike(name, &ours, &pixels);
}

/// Whether the bytes of a picture are what libjxl has.
fn alike(name: &str, ours: &Image, pixels: &[[f32; 5]]) {
    let channels = ours.raster.channels();
    let colours = if channels.count() < 3 { 1 } else { 3 };
    let byte = |v: f32| v.clamp(0.0, 1.0) * 255.0;
    let (mut most, mut off) = (0f32, 0u32);
    for (own, theirs) in ours.raster.samples().chunks(channels.count()).zip(pixels) {
        let [.., alpha, black] = *theirs;
        // (Where nothing is seen the colour does not matter.)
        let seen = alpha > 0.0;
        let mut apart = 0f32;
        for (a, b) in own[..colours].iter().zip(theirs).filter(|_| seen) {
            apart = apart.max((f32::from(*a) - byte(b * black)).abs());
        }
        if channels.alpha() {
            apart = apart.max((f32::from(own[colours]) - byte(alpha)).abs());
        }
        most = most.max(apart);
        off += u32::from(apart > 0.75);
    }
    // (Half of a step is rounding, and a quarter what floats may be off. One pixel in 50,000 may be further off: libjxl
    // takes the least light for none in some curves, and the last bit of a float says which it is.)
    let all = u32::try_from(pixels.len()).unwrap();
    assert!(off <= all / 50_000, "{name}: {off} of {all} pixels, at most {most} off");
}

/// Does each, six at a time.
fn each<T: Sync>(all: &[T], one: impl Fn(&T) + Sync) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..6 {
            scope.spawn(|| {
                while let Some(own) = all.get(next.fetch_add(1, Ordering::Relaxed)) {
                    one(own);
                }
            });
        }
    });
}

fn checks(all: &[(Kind, &str)]) {
    each(all, |&(kind, more)| {
        check(&format!("{kind:?} {more}"), &enc::file(kind, (300, 70), more));
    });
}

/// Pictures of more than one row of groups, which are made some rows at a time: each has a part of the one before above it.
#[test]
fn pictures_made_some_rows_at_a_time() {
    let rows = |down: u32, all: &[(Kind, &str)]| {
        each(all, |&(kind, more)| {
            check(&format!("{kind:?} {more}, {down}"), &enc::file(kind, (90, down), more));
        });
    };
    let mut all = vec![
        (Kind::Rgb, "-d 1"),
        (Kind::Rgb, "-d 6 --epf=3 -e 7"),
        (Kind::Rgb, "-d 2 --epf=0 --gaborish=1"),
        (Kind::Grey, "-d 2"),
        (Kind::Jpeg("-sample 1x1 -quality 60"), ""),
        (Kind::Jpeg("-sample 2x2 -quality 60"), ""),
        (Kind::Jpeg("-sample 1x2 -quality 60"), ""),
    ];
    rows(700, &all);
    // One row, or one block, more than a group.
    rows(257, &all);
    rows(265, &all);
    // (And with nothing after the second.)
    all.truncate(2);
    rows(512, &all);
}

#[test]
fn files_of_the_conformance_suite() {
    let entries = std::fs::read_dir("/opt/jxl-tests").unwrap();
    let mut all: Vec<PathBuf> = entries
        .map(|entry| entry.unwrap().path().join("input.jxl"))
        .filter(|path| path.exists())
        .collect();
    // (Files for two levels of decoders are the same in both.)
    all.retain(|path| !path.parent().unwrap().to_string_lossy().ends_with("_5"));
    assert!(all.len() >= 27, "only {} files", all.len());
    // (The largest first, so that no thread is left with one of them at the end.)
    all.sort_by_key(|path| std::cmp::Reverse(path.metadata().unwrap().len()));
    each(&all, |path| check(&path.to_string_lossy(), &std::fs::read(path).unwrap()));
}

/// Compares every picture of a file that moves, and for how long each is shown; and says how many there are.
fn moves(name: &str, data: &[u8]) -> usize {
    let (said, _icc, theirs) = run(name, data, Some("all"));
    let limits = Limits::default();
    let one = 4 + usize::try_from(said[0] * said[1] * 20).unwrap();
    let mut frames = Frames::new(data, Way::Stored, limits).unwrap();
    for (i, their) in theirs.chunks(one).enumerate() {
        let name = format!("{name}, picture {i}");
        let own = frames.next_frame().unwrap().unwrap();
        assert!(own.image.missing.is_nothing(), "{name}: {:?}", own.image.missing);
        let (time, samples) = their.split_first_chunk().unwrap();
        let time = f64::from(f32::from_ne_bytes(*time));
        assert!((f64::from(own.duration) - time).abs() < 0.51, "{name}: {} {time}", own.duration);
        alike(&name, &own.image, &pixels(samples));
    }
    assert!(frames.next_frame().unwrap().is_none(), "{name}: more than libjxl has");
    let all = theirs.len() / one;
    assert_eq!(usize::try_from(count(data, limits).unwrap()).unwrap(), all, "{name}");
    all
}

#[test]
fn every_picture_of_files_that_move() {
    let suite = |name: &str| std::fs::read(format!("/opt/jxl-tests/{name}/input.jxl")).unwrap();
    let mut all: Vec<(String, Vec<u8>)> = ["icos4d", "newtons_cradle", "spline"]
        .map(|name| (name.to_owned(), suite(&format!("animation_{name}"))))
        .into();
    let gif = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/gif/animated.gif");
    for more in ["-d 0", "-d 1", "-d 2 --container=1", "-d 1 --progressive_dc=1"] {
        all.push((format!("a gif {more}"), enc::made(Path::new(gif), more)));
    }
    each(&all, |(name, data)| assert!(moves(name, data) > 1, "{name} is still"));
}

#[test]
fn every_lossy_way() {
    let mut all = Vec::new();
    for more in [
        "-d 0.1",
        "-d 1",
        "-d 3",
        "-d 12",
        "-d 25",
        "-d 1 -e 1",
        "-d 1 -e 3",
        "-d 2 -e 5",
        "-d 2 -e 9",
        "-d 4 --epf=0",
        "-d 4 --epf=1",
        "-d 4 --epf=2",
        "-d 4 --epf=3",
        "-d 2 --gaborish=0",
        "-d 2 --resampling=2",
        "-d 2 --resampling=4",
        "-d 2 --resampling=8",
        "-d 1 -p",
        "-d 1 --progressive_dc=1",
        "-d 1 --progressive_dc=2",
        "-d 1 --progressive_ac",
        "-d 1 --qprogressive_ac",
        "-d 1 --group_order=1",
        "-d 3 --photon_noise_iso=6400",
        "-d 2 --photon_noise_iso=3200 --resampling=2",
        "-d 4 -e 9 --dots=1 --patches=1",
        "-d 1 -m 1",
        "-d 5 -m 1 -R 1",
        "-d 1 --faster_decoding=4",
        "-d 1 --container=1",
    ] {
        all.push((Kind::Rgb, more));
    }
    // (Sides that are squeezed until they are no more than 8, and those that need not be.)
    // (What is stored alone: as light these are not taken as libjxl does.)
    each(&["RGB_D65_202_Rel_HLG", "RGB_D65_SRG_Rel_709", "RGB_D65_202_Rel_709"], |space| {
        check(space, &enc::file(Kind::Deep, SMALL, &format!("-d 1 -x color_space={space}")));
    });
    check("grey light", &enc::file(Kind::Grey, SMALL, "-d 1 -x color_space=Gra_D65_Rel_Lin"));
    each(&[(8, 8), (9, 8), (8, 9), (5, 8), (16, 16), (17, 9), (1, 40)], |&size| {
        check(&format!("squeezed {size:?}"), &enc::file(Kind::Rgb, size, "-d 1 -m 1 -R 1"));
    });
    for more in [
        "-d 1",
        "-d 1 -a 3",
        "-d 3 --ec_resampling=2",
        "-d 3 --ec_resampling=8",
        "-d 1 --premultiply=1",
        "-d 1 --progressive_dc=1",
        "-d 1 --progressive_dc=2",
    ] {
        all.push((Kind::Rgba, more));
    }
    for kind in [Kind::Grey, Kind::GreyAlpha, Kind::Deep, Kind::Float] {
        all.push((kind, "-d 1"));
    }
    for told in [
        "-sample 1x1",
        "-sample 2x1",
        "-sample 1x2",
        "-sample 2x2",
        "-grayscale",
        "-progressive -quality 95",
    ] {
        all.push((Kind::Jpeg(told), "-j 1"));
    }
    all.push((Kind::Jpeg("-sample 1x1"), "-j 1 --jpeg_reconstruction_cfl=0"));
    checks(&all);
}

#[test]
fn every_lossless_way() {
    let mut told: Vec<String> = Vec::new();
    told.extend((1..=9).map(|effort| format!("-d 0 -e {effort}")));
    told.extend((0..=15).map(|predictor| format!("-d 0 -e 4 -P {predictor}")));
    told.extend((0..=41).step_by(3).map(|colours| format!("-d 0 -e 3 -C {colours}")));
    told.extend((0..=3).map(|group| format!("-d 0 -e 2 -g {group}")));
    told.extend([
        "-d 0 -R 1".to_owned(),
        "-d 0 -E 3 -e 7".to_owned(),
        "-d 0 --faster_decoding=4".to_owned(),
        "-d 0 --modular_lossy_palette --modular_palette_colors=0".to_owned(),
    ]);
    let mut all: Vec<(Kind, &str)> = told.iter().map(|more| (Kind::Rgb, more.as_str())).collect();
    for kind in [Kind::Grey, Kind::GreyAlpha, Kind::Rgba, Kind::Deep, Kind::Few, Kind::Float] {
        all.push((kind, "-d 0"));
    }
    all.push((Kind::Deep, "-d 0 --override_bitdepth=10"));
    checks(&all);
}

/// Light in every curve and with every red, green and blue, against libjxl's own.
#[test]
fn colours_are_light() {
    each(
        &[
            "RGB_D65_SRG_Rel_SRG",
            "RGB_D65_SRG_Rel_Lin",
            "RGB_D65_DCI_Rel_SRG",
            "RGB_D65_202_Rel_PeQ",
            "RGB_DCI_DCI_Rel_DCI",
            "RGB_EER_SRG_Rel_g0.4545455",
            "RGB_0.32;0.34_0.65;0.32;0.28;0.61;0.15;0.07_Rel_SRG",
        ],
        |space| {
            let data = enc::file(Kind::Deep, (300, 70), &format!("-d 1 -x color_space={space}"));
            check(space, &data);
            let theirs = libjxl(space, &data, true);
            let (light, missing) = decode_light(&data, Limits::default()).unwrap();
            assert!(missing.is_nothing());
            // (Theirs is a part of the brightest, ours of the white of a page, where that is said.)
            let bright = probe(&data, Limits::default()).unwrap().bright;
            let much = if bright { 10_000.0 / 203.0 } else { 1.0 };
            let (mut most, mut far) = (0f32, 0u32);
            for (own, theirs) in light.samples().chunks(3).zip(&theirs.pixels) {
                for (a, b) in own.iter().zip(theirs) {
                    let b = (b * much).max(0.0);
                    let off = (a.max(0.0) - b).abs() / b.max(0.05);
                    most = most.max(off);
                    far += u32::from(off > 0.01);
                }
            }
            // (A few colours are beyond even BT.2020's: stored, they have less than none of one light, which is none here;
            // libjxl makes light of what they were before.)
            assert!(far <= 10 && most < 0.05, "{space}: {far} samples, at most {most}");
        },
    );
}

/// Tables of steps of a file's own, in every way they may be said. `cjxl` writes none: they are put into a file of its, in the
/// place of the bit that says all are the usual ones. That is where it changes nothing to say so of each table by itself.
#[test]
fn steps_that_are_not_the_usual_ones() {
    let near = distances([
        &[40.0, 0.5, -0.5, -1.0, -2.0, 0.25],
        &[9.0, 0.0, -0.25, -0.5, -0.5, -1.0],
        &[8.0, -2.0, 0.5, -1.0, 0.0, -2.0],
    ]);
    let four =
        distances([&[34.0, -0.25, 1.0, -2.0], &[6.0, 0.0, 0.0, -0.5], &[2.0, -1.0, 0.5, 0.0]]);
    let one = distances([&[30.0], &[5.0], &[2.0]]);
    let ways: Vec<(&str, usize, u32, Vec<bool>)> = vec![
        ("the same", 0, 1, halves(&[4.0, 50.0, 60.0, 1.0, 16.0, 13.0, 0.25, 2.5, 3.0])),
        ("halves", 0, 2, {
            halves(&[
                60.0, 40.0, 20.0, 10.0, 7.0, 5.0, 15.0, 10.0, 6.0, 3.0, 2.0, 1.0, 4.0, 3.0, 2.0,
                1.5, 1.0, 0.5,
            ])
        }),
        ("fours", 0, 3, [halves(&[1.0, 2.0, 0.5, 3.0, 4.0, 1.5]), four.clone()].concat()),
        ("flat", 0, 4, [halves(&[1.0, 2.0, 0.5]), near.clone()].concat()),
        ("corners", 0, 5, {
            let of = [48.0, 48.0, 4.0, 5.0, 6.0, 8.0, 0.5, -0.5, -0.25];
            let all = [of, of.map(|v| v / 4.0), of.map(|v| if v > 1.0 { v / 8.0 } else { v })];
            // (Those of the last are no weights but steps between them, and the first of them is.)
            [halves(&all.concat()), near.clone(), four.clone()].concat()
        }),
        ("by distance", 0, 6, near.clone()),
        ("of one weight", 0, 6, one),
        ("of 16 by 16", 4, 6, near.clone()),
        ("of 8 by 16", 6, 6, four),
    ];
    let file = enc::file(Kind::Rgb, (120, 72), "-d 1 -e 7");
    let taken = Taken::of(&file);
    let whole = decode_metered(&file, Way::Stored, None, Limits::default(), &mut 0).unwrap();
    // The bit that says so, and for each of 17 tables which way it is said, 0 to 7: the usual one is 0.
    let said = |which: usize, way: u32, own: &[bool]| {
        let mut all = vec![false];
        for table in 0..17 {
            if table == which {
                all.extend(number(way, 3));
                all.extend(own);
            } else {
                all.extend(number(0, 3));
            }
        }
        all
    };
    let places = std::sync::Mutex::new(Vec::new());
    let set: Vec<usize> = (0..taken.bits.len()).filter(|&at| taken.bits[at]).collect();
    each(&set, |&at| {
        let made = |way, own: &[bool]| {
            let other = taken.with(at, &said(0, way, own));
            decode_metered(&other, Way::Stored, None, Limits::default(), &mut 0)
        };
        // (Near the end of the bits another may change nothing, either; and then nor does this.)
        if made(0, &[]).is_ok_and(|own| own == whole)
            && made(6, &near).is_ok_and(|own| own.missing.is_nothing() && own != whole)
        {
            places.lock().unwrap().push(at);
        }
    });
    let places = places.into_inner().unwrap();
    assert_eq!(places.len(), 1, "{places:?}");
    each(&ways, |(name, which, way, own)| {
        let other = taken.with(places[0], &said(*which, *way, own));
        let found = decode_metered(&other, Way::Stored, None, Limits::default(), &mut 0).unwrap();
        assert!(found.raster != whole.raster, "{name}: nothing is of it");
        check(name, &other);
    });
}

/// The size of the pictures below: all of one group.
const SMALL: (u32, u32) = (120, 72);

fn taken(kind: Kind, more: &str) -> Taken {
    Taken::of(&enc::file(kind, SMALL, more))
}

/// Samples of numbers that a filter has, each not as usual.
fn rising(first: f32, by: f32, count: u8) -> Vec<bool> {
    halves(&(0..count).map(|i| first + by * f32::from(i)).collect::<Vec<_>>())
}

#[test]
fn filters_with_numbers_of_their_own() {
    let lossy = taken(Kind::Rgb, "-d 3 -e 3");
    let modular = taken(Kind::Rgb, "-d 3 -m 1 -e 3");
    let (yes, no) = (vec![true], vec![false]);
    let bread = [yes.clone(), yes.clone(), halves(&[0.25, 0.0625, 0.125, 0.25, -0.0625, 0.03125])];
    let sharp = [yes.clone(), rising(0.125, 0.125, 8)].concat();
    // (Two after the scales are read and not used.)
    let scale = [yes.clone(), halves(&[20.0, 9.0, 2.5]), number(0x1234_5678, 32)].concat();
    let sigma = halves(&[0.75, 0.5, 4.0, 0.375]);
    let bread = bread.concat();
    let mut all = Vec::new();
    for passes in 0..4 {
        for (name, own) in [
            ("usual", [no.clone(), no.clone(), no.clone()]),
            ("sharp", [sharp.clone(), no.clone(), no.clone()]),
            ("scales", [no.clone(), scale.clone(), no.clone()]),
            ("strength", [no.clone(), no.clone(), [yes.clone(), sigma.clone()].concat()]),
            ("all", [sharp.clone(), scale.clone(), [yes.clone(), sigma.clone()].concat()]),
        ] {
            let own = if passes == 0 { Vec::new() } else { own.concat() };
            let filter = [no.clone(), bread.clone(), number(passes, 2), own, number(0, 2)].concat();
            all.push((
                format!("{name}, {passes} passes"),
                Frame { filter, ..Frame::only(0) },
                &lossy,
            ));
        }
        // Where there are no blocks there is no sharpness of each, and one strength for all.
        let least = halves(&[0.5, 4.0, 0.375]);
        let own = if passes == 0 {
            Vec::new()
        } else {
            [scale.clone(), yes.clone(), least, halves(&[1.5])].concat()
        };
        let filter = [no.clone(), no.clone(), number(passes, 2), own, number(0, 2)].concat();
        let frame = Frame { filter, modular: true, ..Frame::only(0) };
        all.push((format!("modular, {passes} passes"), frame, &modular));
    }
    each(&all, |(name, frame, own)| {
        check(name, &file_of(&Head::of(SMALL), &[(frame.clone(), *own)]));
    });
}

/// Frames that begin beside the picture, or do not fill it, over one before.
#[test]
fn frames_in_other_places() {
    let (rgb, rgba) = (taken(Kind::Rgb, "-d 1 -e 3"), taken(Kind::Rgba, "-d 1 -e 3"));
    let places = [(0, 0), (9, 0), (0, 7), (-9, 0), (0, -7), (13, -5), (-4, 6), (200, 0), (-120, 0)];
    let mut all = Vec::new();
    for size in [SMALL, (150, 90), (100, 60), (150, 60)] {
        for from in places {
            for mode in 0..5 {
                for (own, extras) in [(&rgb, 0usize), (&rgba, 1)] {
                    let mut head = Head::of(size);
                    head.extras = vec![vec![true]; extras];
                    // One is kept without being shown, as large as it is stored; the next goes over it.
                    let mut first = Frame { last: false, save: 1, ..Frame::only(extras) };
                    first.place = Some(((0, 0), SMALL));
                    first.scales = (2, 3);
                    let mut next = Frame::only(extras);
                    next.place = Some((from, SMALL));
                    next.mixes = vec![(mode, mode % 2 == 0, 1); extras + 1];
                    let file = file_of(&head, &[(first, own), (next, own)]);
                    all.push((format!("{size:?} {from:?} {mode} {extras}"), file));
                }
            }
        }
    }
    each(&all, |(name, file)| check(name, file));
}

#[test]
fn heads_that_say_all_there_is() {
    let (rgb, rgba) = (taken(Kind::Rgb, "-d 1 -e 3"), taken(Kind::Rgba, "-d 1 -e 3"));
    let (yes, no) = (vec![true], vec![false]);
    let usual = Head::of(SMALL);
    let mut all: Vec<(String, Vec<u8>)> = Vec::new();
    let mut one = |name: &str, head: &Head, frame: Frame| {
        let own = if head.extras.is_empty() { &rgb } else { &rgba };
        all.push((name.to_owned(), file_of(head, &[(frame, own)])));
    };
    one("usual", &usual, Frame::only(0));
    one("a name", &usual, Frame { name: "a frame", ..Frame::only(0) });
    // Extensions 0 and 2, of 5 and 12 bits: of no meaning so far, and passed.
    let more =
        [number(1, 2), number(4, 4), number(1, 2), number(4, 4), number(1, 2), number(11, 4)];
    let more = [more.concat(), number(0x1_5555, 17)].concat();
    one("extensions", &usual, Frame { extensions: more, ..Frame::only(0) });
    for orientation in 1..=8 {
        let shown = [yes.clone(), sides((60, 36))].concat();
        one("turned", &Head { orientation, shown, ..usual.clone() }, Frame::only(0));
    }
    for bits in [1, 2, 7, 9, 24, 31] {
        let depth = [no.clone(), number(3, 2), number(bits - 1, 6)].concat();
        one(&format!("{bits} bits"), &Head { depth, ..usual.clone() }, Frame::only(0));
    }
    for (bits, exponent) in [(32, 8), (16, 5), (24, 7), (5, 2), (12, 8)] {
        let depth =
            [yes.clone(), number(3, 2), number(bits - 1, 6), number(exponent - 1, 4)].concat();
        let name = format!("floats of {bits} bits, {exponent} of them the exponent");
        one(&name, &Head { depth, ..usual.clone() }, Frame::only(0));
    }
    let tone = [no.clone(), halves(&[1000.0, 0.5]), yes.clone(), halves(&[0.25])].concat();
    one("tone", &Head { tone, ..usual.clone() }, Frame::only(0));
    // Other numbers to come back from XYB with, and to make frames larger.
    let opsin = [11.0, -9.8, -0.2, -3.2, 4.4, -0.2, -3.6, 2.7, 1.9];
    let opsin = [&opsin[..], &[-0.004, -0.0037, -0.0035], &[0.93, 0.87, 0.75, 0.125]].concat();
    let back = [no.clone(), no.clone(), halves(&opsin), number(0, 3)].concat();
    one("opsin", &Head { back, ..usual.clone() }, Frame::only(0));
    for (which, count) in [(1u32, 15u8), (2, 55), (3, 210)] {
        let own = rising(0.0, 0.001, count);
        let back = [no.clone(), yes.clone(), number(1 << (which - 1), 3), own].concat();
        let size = (SMALL.0 << which, SMALL.1 << which);
        // (Two sides of 512 at most.)
        let size = (size.0.min(512), size.1.min(512));
        let place = Some(((0, 0), (SMALL.0 << which, SMALL.1 << which)));
        let head = Head { back, ..Head::of(size) };
        one(
            &format!("larger {which}"),
            &head,
            Frame { upsampling: which, place, ..Frame::only(0) },
        );
    }
    // Kinds of extra channels: how far light goes, a spot of ink, what is chosen, a filter, heat, and one that may be passed.
    for (name, kind, own) in [
        ("depth", vec![(1, 2)], Vec::new()),
        ("spot", vec![(2, 2), (0, 4)], halves(&[1.0, 0.25, 0.5, 0.75])),
        ("chosen", vec![(2, 2), (1, 4)], Vec::new()),
        ("filter", vec![(2, 2), (3, 4)], [number(1, 2), number(2, 2)].concat()),
        ("heat", vec![(2, 2), (4, 4)], Vec::new()),
        ("passed", vec![(2, 2), (14, 4)], Vec::new()),
    ] {
        let kind = kind.into_iter().flat_map(|(v, count)| number(v, count)).collect();
        let named = [number(1, 2), number(3, 4), number(0x65_7961, 24)].concat();
        let extra = [no.clone(), kind, number(0, 3), number(0, 2), named, own].concat();
        one(name, &Head { extras: vec![extra], ..usual.clone() }, Frame::only(1));
    }
    // A spot of ink where one frame is over another: there it goes into the colours as they are stored.
    let spot = [number(2, 2), number(0, 4), number(0, 7), halves(&[1.0, 0.25, 0.5, 0.75])].concat();
    let head = Head { extras: vec![[no, spot].concat()], ..usual };
    let first = Frame { last: false, save: 1, scales: (2, 3), ..Frame::only(1) };
    let next = Frame { mixes: vec![(1, false, 1), (0, false, 1)], ..Frame::only(1) };
    all.push(("spots over".to_owned(), file_of(&head, &[(first, &rgba), (next, &rgba)])));
    each(&all, |(name, file)| check(name, file));
}

/// A preview is passed, whichever way its size is said.
#[test]
fn a_preview_is_not_the_picture() {
    let own = taken(Kind::Rgb, "-d 1 -e 3");
    let small = |size| Taken::of(&enc::file(Kind::Rgb, size, "-d 1 -e 3"));
    let eights =
        [vec![true, true], number(2, 2), number(7, 5), number(0, 3), number(0, 2)].concat();
    let ones = [vec![true, false], number(0, 2), number(29, 6), number(7, 3)].concat();
    let ways = [((128, 64), eights), ((60, 30), ones)];
    each(&ways, |(size, said)| {
        let before = small(*size);
        let head = Head { preview: said.clone(), ..Head::of(SMALL) };
        let file =
            file_after(&head, &[(Frame::only(0), *size, &before)], &[(Frame::only(0), &own)]);
        check(&format!("after {size:?}"), &file);
    });
}

/// Clocks of every kind; and frames that are kept, for no time, or for a while.
#[test]
fn clocks_and_what_is_kept() {
    let own = taken(Kind::Rgb, "-d 1 -e 3");
    let clocks = [
        [number(0, 2), number(0, 2)].concat(),
        [number(1, 2), number(1, 2)].concat(),
        [number(2, 2), number(28, 10), number(2, 2), number(1, 8)].concat(),
        [number(3, 2), number(89_999, 30), number(3, 2), number(1000, 10)].concat(),
    ];
    each(&clocks, |clock| {
        let clock = [vec![true], clock.clone(), number(1, 2), number(3, 3), vec![false]].concat();
        let head = Head { clock, ..Head::of(SMALL) };
        let frame = |ticks, save, scales, mix| {
            let place = Some(((i32::try_from(ticks).unwrap(), 0), SMALL));
            let last = ticks == 11;
            let own = Frame { duration: Some(ticks), save, scales, last, place, ..Frame::only(0) };
            Frame { mixes: vec![mix], ..own }
        };
        let frames = [
            frame(0, 0, (3, 2), (0, false, 0)),
            frame(3, 2, (2, 2), (1, false, 0)),
            frame(7, 0, (4, 3), (0, false, 2)),
            frame(5, 3, (1, 1), (4, true, 2)),
            Frame { kind: 3, ..frame(0, 1, (5, 2), (0, false, 3)) },
            frame(11, 0, (2, 4), (1, false, 1)),
        ];
        let file = file_of(&head, &frames.map(|f| (f, &own)));
        assert!(moves("a clock", &file) > 3);
    });
}

/// Pieces of a frame before, put in every way there is, with alpha that is mixed in and that is not, and with none.
#[test]
fn pieces_put_in_every_way() {
    let (rgb, rgba) = (taken(Kind::Rgb, "-d 1 -e 3"), taken(Kind::Rgba, "-d 1 -e 3"));
    let mut all = Vec::new();
    // No alpha; the usual; and one that is mixed with the colours.
    let mixed = [vec![false], number(0, 2), number(0, 3), number(0, 2), number(0, 2), vec![true]];
    for (extras, own) in [(vec![], &rgb), (vec![vec![true]], &rgba), (vec![mixed.concat()], &rgba)]
    {
        let count = extras.len();
        let head = Head { extras, ..Head::of(SMALL) };
        for mode in 0..8 {
            for other in 0..if count == 0 { 1 } else { 8 } {
                for clamp in 0..2 {
                    let mut way = Vec::new();
                    for mode in [mode, other].into_iter().take(count + 1) {
                        way.push(mode);
                        way.extend((mode > 2).then_some(clamp));
                    }
                    // One piece: of frame 1, from (8, 5), 40 by 30; at two places, the second (17, -3) further.
                    let mut said = vec![1, 1, 8, 5, 39, 29, 1, 20, 24];
                    said.extend(&way);
                    said.extend([34, 5]);
                    said.extend(&way);
                    let first = Frame {
                        last: false,
                        save: 1,
                        before: true,
                        scales: (2, 3),
                        ..Frame::only(count)
                    };
                    let next = Frame { pieces: true, ..Frame::only(count) };
                    let part = own.after(&numbers(10, &said));
                    let name = format!("{count} {} {mode} {other} {clamp}", head.extras.len());
                    all.push((name, file_of(&head, &[(first, own), (next, &part)])));
                }
            }
        }
    }
    each(&all, |(name, file)| check(name, file));
}

/// A filter that is strong, in smaller pictures: each pixel is about the mean of those it stands for.
#[test]
fn strong_filters_in_smaller_pictures() {
    let own = taken(Kind::Rgb, "-d 1 -e 3");
    for (next, across) in [(0.25, 0.0), (0.0, 0.25), (0.25, 0.25), (-0.09, 0.0), (0.0, -0.09)] {
        let bread = halves(&[next, across, next, across, next, across]);
        let filter = [vec![false, true, true], bread, number(0, 2), number(0, 2)].concat();
        let file = file_of(&Head::of(SMALL), &[(Frame { filter, ..Frame::only(0) }, &own)]);
        let whole = decode_metered(&file, Way::Stored, None, Limits::default(), &mut 0).unwrap();
        for by in [2, 4] {
            let wanted = (SMALL.0 / by, SMALL.1 / by);
            let small = decode_metered(&file, Way::Stored, Some(wanted), Limits::default(), &mut 0);
            let small = small.unwrap().raster;
            assert_eq!((small.size().width(), small.size().height()), wanted);
            let (by, wide) = (usize::try_from(by).unwrap(), usize::try_from(SMALL.0).unwrap());
            let mut off = 0.0;
            for (i, v) in small.samples().iter().enumerate() {
                let (x, y, c) = (i / 3 % (wide / by), i / 3 / (wide / by), i % 3);
                let all =
                    (0..by * by).map(|i| ((y * by + i / by) * wide + x * by + i % by) * 3 + c);
                let sum: f64 = all.map(|at| f64::from(whole.raster.samples()[at])).sum();
                off += (sum / f64::from(u32::try_from(by * by).unwrap()) - f64::from(*v)).abs();
            }
            let off = off / f64::from(u32::try_from(small.samples().len()).unwrap());
            assert!(off < 0.45, "{next} {across} {by}: {off:.3}");
        }
    }
}
