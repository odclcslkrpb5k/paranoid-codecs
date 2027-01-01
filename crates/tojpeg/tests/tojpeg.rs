//! What is written is read again, by our own reader and by libjpeg's `djpeg`.
#![expect(clippy::unwrap_used, clippy::arithmetic_side_effects, reason = "tests panic")]

use paranoid_jpeg::{Limits, Scale, Transform};
use paranoid_mjpeg as film;
use paranoid_tojpeg::{Colours, Error, Facts, Picture, Plane, Planes, Ways, encode, encode_planes};
use std::io::Write as _;
use std::process::{Command, Stdio};
use std::sync::atomic::AtomicBool;

/// Numbers by lot (xorshift64).
struct Lot(u64);

impl Lot {
    fn next(&mut self, below: u32) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        u32::try_from((self.0 >> 9) % u64::from(below.max(1))).unwrap()
    }
}

fn byte(own: u32) -> u8 {
    u8::try_from(own.min(255)).unwrap()
}

/// Slopes with edges in them, and a little that is by lot.
fn drawn(lot: &mut Lot, width: u32, height: u32, channels: u8) -> Vec<u8> {
    let steps = [0; 3].map(|_| (lot.next(4), lot.next(4), lot.next(100)));
    let edge = lot.next(width) + lot.next(height);
    let mut own = Vec::new();
    for y in 0..height {
        for x in 0..width {
            for (a, b, c) in steps.iter().take(channels.into()) {
                let more = if x + y > edge { 70 } else { 0 };
                own.push(byte(((a * x + b * y) / 3 + c + more + lot.next(4)) % 400));
            }
        }
    }
    own
}

/// What `djpeg` makes of a file. It is not to warn of anything.
fn read_by_another(file: &[u8]) -> Vec<u8> {
    let mut own = Command::new("djpeg")
        .args(["-strict", "-pnm"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    own.stdin.take().unwrap().write_all(file).unwrap();
    let own = own.wait_with_output().unwrap();
    let said = String::from_utf8_lossy(&own.stderr);
    assert!(own.status.success() && said.is_empty(), "{said}");
    own.stdout
}

fn read(file: &[u8]) -> Vec<u8> {
    let own = paranoid_jpeg::decode(file, Scale::Full, Transform::Auto, false, Limits::default())
        .unwrap();
    assert!(own.complete);
    own.raster.into_samples()
}

/// The sum of the squares of how far samples are from each other, for each.
fn far(one: &[u8], two: &[u8]) -> f64 {
    assert_eq!(one.len(), two.len());
    let sum: u64 = one.iter().zip(two).map(|(a, b)| u64::from(a.abs_diff(*b)).pow(2)).sum();
    f64::from(u32::try_from(sum).unwrap()) / f64::from(u32::try_from(one.len()).unwrap())
}

const ALL: [Colours; 3] = [Colours::Full, Colours::HalfAcross, Colours::Half];

/// Pictures of all sizes, in all ways. The same picture comes of both kinds of file.
#[test]
fn what_is_written_is_read() {
    let mut lot = Lot(3);
    for turn in 0..240u32 {
        let (width, height) = (1 + lot.next(70), 1 + lot.next(50));
        let channels = if turn % 4 == 0 { 1 } else { 3 };
        let samples = drawn(&mut lot, width, height, channels);
        let picture = Picture { width, height, channels, samples: &samples };
        let quality = byte([100, 90, 50, 10, 1][usize::try_from(turn % 5).unwrap()]);
        let colours = ALL[usize::try_from(turn % 3).unwrap()];
        let files = [false, true].map(|is_progressive| {
            let ways = Ways { quality, colours, is_progressive };
            encode(&picture, &ways, &Facts::default()).unwrap()
        });
        let [one, two] = files.each_ref().map(|own| read(own));
        assert!(one == two, "{turn}");
        // (So near they are at the best quality with all colours, or of grey.)
        if quality == 100 && (channels == 1 || colours == Colours::Full) {
            assert!(far(&one, &samples) < 1.0, "{turn} {}", far(&one, &samples));
        }
        if turn % 8 < 2 {
            let [one, two] = files.each_ref().map(|own| read_by_another(own));
            assert!(one == two && one.len() > samples.len(), "{turn}");
        }
    }
}

/// What a block has more than the picture is like its edge, and not dark, which would be seen as waves beside it.
#[test]
fn edges_do_not_ring() {
    for (channels, colours) in [(1u8, Colours::Full), (3, Colours::Full), (3, Colours::Half)] {
        let samples = vec![200; 19 * 11 * usize::from(channels)];
        let picture = Picture { width: 19, height: 11, channels, samples: &samples };
        let ways = Ways { quality: 30, colours, is_progressive: false };
        let own = read(&encode(&picture, &ways, &Facts::default()).unwrap());
        assert!(own.iter().all(|one| one.abs_diff(200) < 4), "{channels} {own:?}");
    }
}

/// As near to the picture as what `cjpeg` makes with the same tables, and hardly larger: of six such files five are smaller.
#[test]
fn as_good_as_others() {
    let mut lot = Lot(8);
    let (width, height) = (320, 200);
    for (channels, kind) in [(1u8, "P5"), (3, "P6")] {
        let samples = drawn(&mut lot, width, height, channels);
        let picture = Picture { width, height, channels, samples: &samples };
        let plain = [format!("{kind} {width} {height} 255\n").as_bytes(), &samples].concat();
        for (quality, is_progressive) in [(50, false), (85, true), (95, false)] {
            let path = format!("{}/plain-{}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
            std::fs::write(&path, &plain).unwrap();
            let kind = if is_progressive { "-progressive" } else { "-optimize" };
            let mut other = Command::new("cjpeg");
            other.args(["-quality", &quality.to_string(), kind]);
            if channels == 3 {
                other.args(["-sample", "2x2"]);
            }
            let other = other.arg(&path).output().unwrap().stdout;
            std::fs::remove_file(&path).unwrap();
            let ways = Ways { quality, colours: Colours::Half, is_progressive };
            let own = encode(&picture, &ways, &Facts::default()).unwrap();
            let (own_far, other_far) = (far(&read(&own), &samples), far(&read(&other), &samples));
            assert!(own_far <= other_far * 1.02, "{quality} {own_far} {other_far}");
            assert!(
                own.len() <= other.len() + other.len() * 3 / 100,
                "{} {}",
                own.len(),
                other.len()
            );
        }
    }
}

/// Runs of blocks with nothing in them longer than can be told at once, and blocks whose last bits are all there is.
#[test]
fn long_runs_of_nothing() {
    let (width, height) = (8 * 300, 8 * 120);
    let mut samples = vec![90u8; 2400 * 960];
    // (Something at the end, after 36,000 blocks less one.)
    *samples.last_mut().unwrap() = 255;
    let picture = Picture { width, height, channels: 1, samples: &samples };
    let ways = Ways { quality: 100, ..Ways::default() };
    let file = encode(&picture, &ways, &Facts::default()).unwrap();
    assert!(far(&read(&file), &samples) < 0.01);
    assert!(read_by_another(&file).len() > samples.len());
    // Small waves everywhere, which are finer and finer in each pass.
    let mut lot = Lot(4);
    let samples: Vec<u8> = (0..400 * 400).map(|_| byte(120 + lot.next(13))).collect();
    let picture = Picture { width: 400, height: 400, channels: 1, samples: &samples };
    let file = encode(&picture, &ways, &Facts::default()).unwrap();
    assert!(far(&read(&file), &samples) < 1.0);
}

/// All that can be told of a picture is found again.
#[test]
fn what_is_told() {
    let samples = [9; 12];
    let picture = Picture { width: 2, height: 2, channels: 3, samples: &samples };
    let icc: Vec<u8> = (0..150_000u32).map(|own| byte(own % 251)).collect();
    let facts = Facts {
        icc: Some(&icc),
        exif: Some(b"II*\0\x08\0\0\0\0\0\0\0\0\0"),
        xmp: Some("<x:xmpmeta/>"),
        density: Some((300, 299)),
    };
    let file = encode(&picture, &Ways::default(), &facts).unwrap();
    let info = paranoid_jpeg::probe(&file, Limits::default()).unwrap();
    assert_eq!((info.width, info.height, info.progressive, info.jfif), (2, 2, true, true));
    assert_eq!(info.icc.as_deref(), facts.icc);
    assert_eq!(info.exif.as_deref(), facts.exif);
    assert_eq!(info.xmp.as_deref(), Some(&b"<x:xmpmeta/>"[..]));
    assert_eq!(info.density.map(|own| (own.x, own.y, own.unit)), Some((300, 299, 1)));
    assert_eq!(read_by_another(&file).len(), 11 + 12);
    for (facts, is_right) in [
        (Facts { exif: Some(&icc[..65_527]), ..Facts::default() }, true),
        (Facts { exif: Some(&icc[..65_528]), ..Facts::default() }, false),
        (Facts { density: Some((0, 1)), ..Facts::default() }, false),
    ] {
        let own = encode(&picture, &Ways::default(), &facts);
        assert_eq!(own.err(), if is_right { None } else { Some(Error::BadFacts) });
    }
}

#[test]
fn what_there_is_not() {
    let try_one = |width: u32, height: u32, channels: u8, count: usize| {
        let samples = vec![0; count];
        let picture = Picture { width, height, channels, samples: &samples };
        encode(&picture, &Ways::default(), &Facts::default()).err()
    };
    assert_eq!(try_one(65_535, 1, 1, 65_535), None);
    assert_eq!(try_one(65_536, 1, 1, 65_536), Some(Error::BadSize));
    assert_eq!(try_one(0, 1, 1, 0), Some(Error::BadSize));
    assert_eq!(try_one(1, 0, 1, 0), Some(Error::BadSize));
    for (channels, count) in [(3, 11), (3, 13), (1, 3), (0, 0), (2, 8), (4, 16)] {
        assert_eq!(try_one(2, 2, channels, count), Some(Error::BadSamples), "{channels} {count}");
    }
    // (Qualities that there are not are the nearest ones.)
    let picture = Picture { width: 2, height: 2, channels: 1, samples: &[1, 90, 200, 7] };
    let own = |quality| {
        encode(&picture, &Ways { quality, ..Ways::default() }, &Facts::default()).unwrap()
    };
    assert!(own(0) == own(1) && own(255) == own(100));
}

/// Planes of a film are in its picture again, as `paranoid-mjpeg` reads that, whatever lies beside their lines.
#[test]
fn planes_of_a_film_stay_as_they_are() {
    let mut lot = Lot(5);
    let best = Ways { quality: 100, is_progressive: false, ..Ways::default() };
    for turn in 0..120u32 {
        let (width, height) = (1 + lot.next(70), 1 + lot.next(50));
        for colours in ALL {
            let small = match colours {
                Colours::Full => (width, height),
                Colours::HalfAcross => (width.div_ceil(2), height),
                Colours::Half => (width.div_ceil(2), height.div_ceil(2)),
            };
            let sides = [(width, height), small, small].map(|own| (own, lot.next(9)));
            let made = sides.map(|((wide, high), more)| drawn(&mut lot, wide + more, high, 1));
            let size = |own: u32| usize::try_from(own).unwrap();
            let pitch = sides.map(|((wide, _), more)| size(wide + more));
            let planes: Vec<Plane<'_>> =
                made.iter().zip(pitch).map(|(samples, pitch)| Plane { samples, pitch }).collect();
            let is_full = turn % 2 == 0;
            let own = Planes { width, height, planes: &planes, colours, is_full };
            let file = encode_planes(&own, &best, &Facts::default()).unwrap();
            let decoder = film::Decoder::new(film::Limits::default()).in_film(width, height);
            let back = decoder.picture(&file, &AtomicBool::new(false)).unwrap();
            assert!(back.complete && back.info.is_full == is_full);
            assert_eq!(back.planes.len(), 3);
            for (back, (made, ((wide, high), more))) in
                back.planes.iter().zip(made.iter().zip(sides))
            {
                assert_eq!((back.width(), back.height()), (size(wide), size(high)));
                for (y, line) in made.chunks(size(wide + more)).enumerate() {
                    let line = line.iter().take(size(wide));
                    let most =
                        back.line(y).iter().zip(line).map(|own| own.0.abs_diff(*own.1)).max();
                    assert!(most.unwrap() <= 3, "{width} {height} {colours:?} {y} {most:?}");
                }
            }
            let _picture = read_by_another(&file);
        }
    }
}

/// Of a grey picture both ways make the same. What does not fit is refused.
#[test]
fn planes_are_no_other_than_pictures() {
    let mut lot = Lot(6);
    let samples = drawn(&mut lot, 43, 29, 1);
    let one = Plane { samples: &samples, pitch: 43 };
    let of = |planes: &[Plane<'_>], height| {
        let own = Planes { width: 43, height, planes, colours: Colours::Half, is_full: true };
        encode_planes(&own, &Ways::default(), &Facts::default())
    };
    let picture = Picture { width: 43, height: 29, channels: 1, samples: &samples };
    assert_eq!(of(&[one], 29), encode(&picture, &Ways::default(), &Facts::default()));
    assert_eq!(of(&[one], 30), Err(Error::BadSamples));
    assert_eq!(of(&[one; 2], 29), Err(Error::BadSamples));
    assert_eq!(of(&[Plane { pitch: 42, ..one }], 29), Err(Error::BadSamples));
    assert_eq!(of(&[one], 0), Err(Error::BadSize));
}
