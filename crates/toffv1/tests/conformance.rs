//! What is written is read as it was, by `paranoid-lossless` and by `FFmpeg`.
#![expect(
    clippy::unwrap_used,
    reason = "a test: a program known to be good, where a failure is a test failure"
)]

use paranoid_lossless as read;
use paranoid_toffv1::{Colours, Encoder, Error, Info, Plane, Samples, Ways};
use std::process::Command;
use std::sync::atomic::AtomicBool;

/// Samples of a plane: an even slope, an edge, noise, and the largest and smallest there are, side by side.
fn plane((width, height): (usize, usize), depth: u32, seed: u32) -> Vec<u16> {
    let most = u16::MAX >> (16 - depth);
    let mut state = seed;
    let one = |own: usize| {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        let noise = u16::try_from(state >> 16).unwrap() & most;
        let (x, y) = (own % width, own / width);
        match (x * 4 / width, y % 24) {
            (0, _) => u16::try_from((x + y) % 200).unwrap(),
            (1, _) => most / 2 + (noise & 3) + if (x + y) % 19 > 8 { most / 4 } else { 0 },
            (2, _) => noise,
            (_, 0..8) => most,
            (_, 8..16) => 0,
            _ => {
                if noise & 1 > 0 {
                    most
                } else {
                    0
                }
            }
        }
    };
    (0..width * height).map(one).collect()
}

const PLAIN: Info =
    Info { width: 97, height: 61, depth: 8, colours: Colours::Grey, has_alpha: false };
const QUARTER: Colours = Colours::Yuv { across: 1, down: 1 };
const HALF: Colours = Colours::Yuv { across: 1, down: 0 };
const FULL: Colours = Colours::Yuv { across: 0, down: 0 };

/// The samples of a picture's planes.
fn made(info: Info, seed: u32) -> Vec<Vec<u16>> {
    (0u32..)
        .zip(0..info.planes())
        .map(|own| plane(info.side(own.1), info.depth, seed + own.0))
        .collect()
}

/// As [`Encoder::picture`], of samples of 16 bits, or of 8 if there are no more.
fn written(encoder: &Encoder, info: Info, all: &[Vec<u16>]) -> Result<Vec<u8>, Error> {
    let bytes: Vec<Vec<u8>> = all
        .iter()
        .map(|own| own.iter().map(|own| own.to_le_bytes()).map(|[low, _]| low).collect())
        .collect();
    let planes: Vec<Plane<'_>> = (0..)
        .zip(all.iter().zip(&bytes))
        .map(|(number, (more, eight))| Plane {
            pitch: info.side(number).0,
            samples: if info.depth == 8 { Samples::Eight(eight) } else { Samples::More(more) },
        })
        .collect();
    encoder.picture(&planes, &AtomicBool::new(false))
}

/// A picture as `paranoid-lossless` reads it.
fn read_back(encoder: &Encoder, info: Info, sample: &[u8]) -> read::Picture {
    let size = (info.width, info.height);
    let limits = read::Limits::default();
    let mut run = read::ffv1::Run::new(limits, size, Some(encoder.description())).unwrap();
    let said = run.push(sample).unwrap();
    assert!(said.begins && said.sound);
    run.picture(0, |_| sample, &AtomicBool::new(false)).unwrap().unwrap()
}

fn samples(own: &read::Samples) -> Vec<u16> {
    match own {
        read::Samples::Eight(own) => own.iter().map(|own| (*own).into()).collect(),
        read::Samples::More(own) => own.clone(),
    }
}

#[test]
fn every_kind_is_read_as_it_was() {
    for colours in [Colours::Grey, QUARTER, HALF, FULL, Colours::Rgb] {
        for depth in [8, 9, 10, 12, 14, 15, 16] {
            for has_alpha in [false, true] {
                for (width, height) in [(97, 61), (1, 1), (2, 7), (64, 3)] {
                    let info = Info { width, height, depth, colours, has_alpha };
                    let slices = if width > 7 { Some((3, 2)) } else { None };
                    // (One kind cannot be cut so: the last line of its colours would be lost.)
                    let is_lost = height == 3 && colours == QUARTER;
                    let encoder = Encoder::new(info, &Ways { slices });
                    assert_eq!(encoder.is_err(), is_lost, "{info:?}");
                    let encoder =
                        encoder.or_else(|_| Encoder::new(info, &Ways::default())).unwrap();
                    let all = made(info, depth);
                    let sample = written(&encoder, info, &all).unwrap();
                    let own = read_back(&encoder, info, &sample);
                    assert!(own.complete, "{info:?}");
                    for (own, want) in own.planes.iter().zip(&all) {
                        let is_same = samples(&own.samples) == *want;
                        assert!(is_same, "{info:?}");
                    }
                    assert_eq!(own.planes.len(), all.len());
                }
            }
        }
    }
}

/// A film of one picture in AVI, whose description follows Windows' (`strf`).
fn avi(encoder: &Encoder, info: Info, sample: &[u8]) -> Vec<u8> {
    let chunk = |name: &[u8; 4], own: &[u8]| {
        let mut to = name.to_vec();
        to.extend(u32::try_from(own.len()).unwrap().to_le_bytes());
        to.extend(own);
        to.resize(to.len().next_multiple_of(2), 0);
        to
    };
    let numbers = |all: &[u32]| all.iter().flat_map(|own| own.to_le_bytes()).collect::<Vec<u8>>();
    let code = u32::from_le_bytes(*b"FFV1");
    let (width, height) = (info.width, info.height);
    let size = u32::try_from(sample.len()).unwrap();
    let head = numbers(&[40_000, 0, 0, 0x10, 1, 0, 1, size, width, height, 0, 0, 0, 0]);
    let mut stream = b"vids".to_vec();
    stream.extend(numbers(&[code, 0, 0, 0, 1, 25, 0, 1, size, u32::MAX, 0, 0, 0]));
    let long = u32::try_from(40 + encoder.description().len()).unwrap();
    let mut format = numbers(&[long, width, height, 24 << 16 | 1, code, 0, 0, 0, 0, 0]);
    format.extend(encoder.description());
    let stream = [b"strl".to_vec(), chunk(b"strh", &stream), chunk(b"strf", &format)].concat();
    let list = [b"hdrl".to_vec(), chunk(b"avih", &head), chunk(b"LIST", &stream)].concat();
    let data = [b"movi".to_vec(), chunk(b"00dc", sample)].concat();
    chunk(b"RIFF", &[b"AVI ".to_vec(), chunk(b"LIST", &list), chunk(b"LIST", &data)].concat())
}

#[test]
fn ffmpeg_reads_it_as_it_was() {
    let cases = [
        ("gray", Colours::Grey, 8, false),
        ("yuv420p", QUARTER, 8, false),
        ("yuva444p", FULL, 8, true),
        ("yuv422p10le", HALF, 10, false),
        ("yuv420p12le", QUARTER, 12, false),
        ("yuv444p16le", FULL, 16, false),
        ("gbrp10le", Colours::Rgb, 10, false),
        ("gbrap12le", Colours::Rgb, 12, true),
        ("gbrp16le", Colours::Rgb, 16, false),
    ];
    for (name, colours, depth, has_alpha) in cases {
        let info = Info { depth, colours, has_alpha, ..PLAIN };
        let encoder = Encoder::new(info, &Ways { slices: Some((2, 3)) }).unwrap();
        let mut all = made(info, 5);
        let film = avi(&encoder, info, &written(&encoder, info, &all).unwrap());
        let at = format!("{}/tf-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
        std::fs::write(&at, film).unwrap();
        let ended = Command::new("ffmpeg")
            .args([
                "-v",
                "warning",
                "-err_detect",
                "explode+crccheck",
                "-nostdin",
                "-i",
                &at,
                "-pix_fmt",
                name,
                "-f",
                "rawvideo",
                "-",
            ])
            .output()
            .unwrap();
        std::fs::remove_file(&at).unwrap();
        let said = String::from_utf8_lossy(&ended.stderr);
        assert!(ended.status.success() && said.is_empty(), "{name}: {said}");
        if colours == Colours::Rgb {
            // (Green, blue and red there.)
            all.rotate_left(1);
            if has_alpha {
                all.swap(2, 3);
            }
        }
        let bytes = if depth == 8 { 1 } else { 2 };
        let want = all.iter().flatten().flat_map(|own| own.to_le_bytes().into_iter().take(bytes));
        assert!(ended.stdout.into_iter().eq(want), "{name}");
    }
}

/// Samples with more beside each line, as they lie in a larger picture, make the same.
#[test]
fn lines_may_be_further_apart() {
    let all = plane((97, 61), 8, 3);
    let bytes: Vec<u8> = all.iter().map(|own| own.to_le_bytes()).map(|[low, _]| low).collect();
    let mut wide = Vec::new();
    for line in bytes.chunks(97) {
        wide.extend(line);
        wide.extend([9; 31]);
    }
    wide.truncate(128 * 60 + 97);
    let encoder = Encoder::new(PLAIN, &Ways::default()).unwrap();
    let go = AtomicBool::new(false);
    let of =
        |samples, pitch| encoder.picture(&[Plane { samples: Samples::Eight(samples), pitch }], &go);
    assert_eq!(of(&wide, 128), of(&bytes, 97));
    // One sample less, or lines nearer than they are long.
    assert_eq!(of(&wide[..wide.len() - 1], 128), Err(Error::BadSamples));
    assert_eq!(of(&bytes, 96), Err(Error::BadSamples));
}

#[test]
fn what_is_no_film_is_refused() {
    let of = |info, slices| Encoder::new(info, &Ways { slices }).err();
    assert_eq!(of(PLAIN, None), None);
    assert_eq!(of(Info { width: 0, ..PLAIN }, None), Some(Error::BadSize));
    assert_eq!(of(Info { height: 65_536, ..PLAIN }, None), Some(Error::BadSize));
    for depth in [7, 17] {
        assert_eq!(of(Info { depth, ..PLAIN }, None), Some(Error::BadKind));
    }
    let colours = Colours::Yuv { across: 5, down: 0 };
    assert_eq!(of(Info { colours, ..PLAIN }, None), Some(Error::BadKind));
    for slices in [(0, 1), (98, 1), (1, 62), (33, 32)] {
        assert_eq!(of(PLAIN, Some(slices)), Some(Error::BadSlices), "{slices:?}");
    }
    let info = Info { depth: 10, ..PLAIN };
    let encoder = Encoder::new(info, &Ways::default()).unwrap();
    let mut all = made(info, 1);
    assert!(written(&encoder, info, &all).is_ok());
    all.push(Vec::new());
    assert_eq!(written(&encoder, PLAIN, &all), Err(Error::BadSamples));
    all.truncate(1);
    // A sample of more bits than there are; samples of 8 bits for those of 10.
    *all.iter_mut().flatten().last().unwrap() = 1 << 10;
    assert_eq!(written(&encoder, info, &all), Err(Error::BadSamples));
    assert_eq!(written(&encoder, PLAIN, &made(PLAIN, 1)), Err(Error::BadSamples));
    let encoder = Encoder::new(PLAIN, &Ways::default()).unwrap();
    let samples = [0; 97 * 61];
    let own = Plane { samples: Samples::Eight(&samples), pitch: 97 };
    assert_eq!(encoder.picture(&[own], &AtomicBool::new(true)), Err(Error::Stopped));
}
