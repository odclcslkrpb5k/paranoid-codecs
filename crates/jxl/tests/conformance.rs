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

use enc::Kind;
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
