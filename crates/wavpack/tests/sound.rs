//! Sound as `WavPack`'s own program wrote it, in every way that it has, and as `FFmpeg` does: what comes out is what `FFmpeg` reads, or what went in.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made sound, where a failure is a test failure"
)]

use paranoid_wavpack::{Decoder, Frame, Place, Samples};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Files that `WavPack` 5.9 wrote of waves, noise, and little of either: short, so that every bit of them can be tried. What is in each is in their names.
const WHOLE: [&str; 16] = [
    "bytes",
    "two",
    "many",
    "wide",
    "wide-one",
    "ones",
    "low",
    "same",
    "quiet",
    "loss",
    "loss-one",
    "loss-wide",
    "loss-kbits",
    "six",
    "three",
    "echo",
];
/// Those whose samples are numbers with a point, and those of one bit a sample.
const REAL: [&str; 3] = ["real", "real-short", "real-loss"];
/// (See above.)
const DSD: [&str; 5] = ["dsd-fast", "dsd-high", "dsd-raw", "dsd-one", "dsd-same"];

fn file(name: &str) -> Vec<u8> {
    let at = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fuzz/seeds/wavpack/");
    std::fs::read(format!("{at}{name}")).unwrap()
}

/// What `FFmpeg` makes of a file.
fn ffmpeg(from: &[&str], file: &[u8], to: &[&str]) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end: &str| {
        let name = format!("paranoid-wavpack-{}-{own}.{end}", std::process::id());
        std::env::temp_dir().join(name)
    };
    let (input, output) = (at("in"), at("out"));
    std::fs::write(&input, file).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(from)
        .arg("-i")
        .arg(&input)
        .args(to)
        .arg(&output)
        .output()
        .unwrap();
    let out = std::fs::read(&output);
    let _gone = std::fs::remove_file(&input);
    let _gone = std::fs::remove_file(&output);
    let said = String::from_utf8_lossy(&ended.stderr);
    assert!(ended.status.success() && said.is_empty(), "{said}");
    out.unwrap()
}

/// Its samples as 32 bits each: whole numbers moved up as far as they go, or others.
fn bytes(frame: &Frame<'_>, to: &mut Vec<u8>) {
    match frame.samples {
        Samples::Whole { depth, own } => {
            to.extend(own.iter().flat_map(|own| (own << (32 - depth)).to_le_bytes()));
        }
        Samples::Real(own) => to.extend(own.iter().flat_map(|own| own.to_le_bytes())),
    }
}

/// All of a file, each frame of which has to be right.
fn read(file: &[u8]) -> Vec<u8> {
    let mut decoder = Decoder::new();
    let (mut to, mut at, mut heard) = (Vec::new(), 0, 0);
    // (`FFmpeg` writes a tag after the last.)
    while file[at..].starts_with(b"wvpk") {
        let own = decoder.frame(&file[at..]).unwrap();
        assert!(!own.is_damaged && own.bytes > 0, "at {at} of {}", file.len());
        let long = match own.samples {
            Samples::Whole { own, .. } => own.len(),
            Samples::Real(own) => own.len(),
        };
        if long > 0 {
            assert_eq!(own.first, Some(heard));
            heard += u64::try_from(long / own.places.len()).unwrap();
            // (`FFmpeg` puts this right in the first alone.)
            assert!(own.first > Some(0) || own.all.is_none_or(|all| heard <= all));
        }
        bytes(&own, &mut to);
        at += own.bytes;
    }
    to
}

fn same(name: &str, own: &[u8], wanted: &[u8]) {
    // (Not all at once: that would be long to read.)
    let wrong = own.as_chunks::<4>().0.iter().zip(wanted.as_chunks::<4>().0);
    let wrong = wrong.enumerate().find(|own| own.1.0 != own.1.1);
    assert_eq!((wrong, own.len()), (None, wanted.len()), "{name}");
}

#[test]
fn all_that_its_own_program_writes() {
    for (names, form) in [(&WHOLE[..], "s32le"), (&REAL, "f32le")] {
        for name in names {
            let file = file(name);
            let theirs = ffmpeg(&["-f", "wv"], &file, &["-f", form]);
            same(name, &read(&file), &theirs);
        }
    }
}

#[test]
fn what_is_told_of_it() {
    use Place::{BackLeft, BackRight, Center, Left, Low, Right};
    for (name, places, depth, has_losses) in [
        ("bytes", &[Left, Right][..], 8, false),
        ("low", &[Center], 24, false),
        ("same", &[Left, Right], 16, false),
        ("six", &[Left, Right, Center, Low, BackLeft, BackRight], 16, false),
        ("three", &[Left, Right, Center], 24, true),
        ("loss", &[Left, Right], 16, true),
        ("wide-one", &[Center], 32, false),
    ] {
        let mut decoder = Decoder::new();
        let file = file(name);
        let own = decoder.frame(&file).unwrap();
        assert_eq!((own.places, own.rate, own.has_losses), (places, 48_000, has_losses), "{name}");
        assert!(matches!(own.samples, Samples::Whole { depth: own, .. } if own == depth), "{name}");
        assert!(!own.is_dsd);
    }
}

/// Two channels of so many samples of 16 bits: notes, noise and nothing, one after the other.
fn sound(channels: usize, count: usize) -> Vec<u8> {
    let (mut one, mut two, mut lot) = (1i64 << 29, 0i64, 0x9E37_79B9u32);
    let mut to = Vec::new();
    for at in 0..count {
        one -= (two * 2300) >> 16;
        two += (one * 2300) >> 16;
        for channel in 0..channels {
            lot ^= lot << 13;
            lot ^= lot >> 17;
            lot ^= lot << 5;
            let noise = i64::from(lot.cast_signed());
            let own = match at * 4 / count {
                0 => one + (noise >> 8) + i64::try_from(channel).unwrap() * 999_999,
                1 => noise,
                2 => noise >> 27,
                _ => 0,
            };
            to.extend(i32::try_from(own).unwrap().to_le_bytes());
        }
    }
    to
}

#[test]
fn what_another_program_writes() {
    for (channels, form, more) in [
        (1, "s16p", "-compression_level 0"),
        (2, "s16p", "-compression_level 1"),
        (2, "s32p", "-compression_level 3"),
        (2, "fltp", "-compression_level 1"),
        (1, "u8p", "-compression_level 5"),
        (2, "s16p", "-compression_level 8 -joint_stereo 1"),
        (2, "s32p", "-optimize_mono 1 -joint_stereo 0"),
    ] {
        let from = ["-f", "s32le", "-ar", "44100", "-ac", &channels.to_string()];
        let mut to = vec!["-sample_fmt", form, "-f", "wv"];
        to.extend(more.split(' '));
        let file = ffmpeg(&from, &sound(channels, 30_000), &to);
        let out = if form == "fltp" { "f32le" } else { "s32le" };
        let theirs = ffmpeg(&["-f", "wv"], &file, &["-f", out]);
        assert_eq!(theirs.len(), channels * 120_000);
        same(&format!("{channels} {form} {more}"), &read(&file), &theirs);
    }
}

/// The same waves by two ways to store them, a file whose channels are alike, and how loud waves of half of what there can be are.
#[test]
fn sound_of_one_bit_a_sample() {
    let all = DSD.map(|name| read(&file(name)));
    assert!(all[0].eq(&all[1]));
    let pairs = |own: &[u8]| {
        let own = own.as_chunks::<8>().0.iter().map(|own| {
            let own = own.as_chunks::<4>().0;
            [own[0], own[1]].map(|own| f64::from(i32::from_le_bytes(own)))
        });
        own.collect::<Vec<_>>()
    };
    assert!(pairs(&all[4]).iter().all(|[one, two]| one.to_bits() == two.to_bits()));
    assert!(pairs(&all[0]).iter().any(|[one, two]| one.to_bits() != two.to_bits()));
    // (Not the first, before which there was nothing.)
    let own = pairs(&all[0]);
    let loudest = own[8..].iter().map(|own| own[0].abs()).fold(0.0, f64::max) / 2_147_483_648.0;
    assert!((0.3..0.55).contains(&loudest), "{loudest}");
    for name in DSD {
        let own = file(name);
        let mut decoder = Decoder::new();
        let own = decoder.frame(&own).unwrap();
        assert!(own.is_dsd && own.rate == 352_800 && !own.has_losses);
        assert!(matches!(own.samples, Samples::Whole { depth: 24, .. }));
    }
}

/// As a Matroska has it: without what it says itself.
#[test]
fn heads_that_are_short() {
    for name in WHOLE.into_iter().chain(REAL).chain(DSD) {
        let file = file(name);
        let (mut own, mut theirs) = (Vec::new(), Vec::new());
        let (mut decoder, mut other) = (Decoder::matroska(), Decoder::new());
        let mut at = 0;
        while at < file.len() {
            let whole = other.frame(&file[at..]).unwrap();
            let end = at + whole.bytes;
            bytes(&whole, &mut theirs);
            let mut short = file[at + 20..][..4].to_vec();
            let is_alone = file[at + 25] & 0x18 == 0x18;
            while at < end {
                let size = u32::from_le_bytes(file[at + 4..][..4].try_into().unwrap()) - 24;
                short.extend(&file[at + 24..][..8]);
                if !is_alone {
                    short.extend(size.to_le_bytes());
                }
                let size = usize::try_from(size).unwrap();
                short.extend(&file[at + 32..][..size]);
                at += 32 + size;
            }
            let own_frame = decoder.frame(&short).unwrap();
            assert!(!own_frame.is_damaged && own_frame.bytes == short.len(), "{name}");
            assert_eq!((own_frame.places, own_frame.rate), (whole.places, whole.rate), "{name}");
            assert_eq!((own_frame.first, own_frame.all), (None, None));
            bytes(&own_frame, &mut own);
        }
        assert!(own == theirs, "{name}");
    }
}

/// Every bit of these, and every length: what is wrong is told, and silent.
#[test]
fn damage_is_told() {
    let mut wrong = 0;
    for name in ["dsd-raw", "loss-one", "quiet", "loss-wide", "three", "real-short"] {
        let mut file = file(name);
        let right = read(&file);
        for bit in 0..file.len() * 8 {
            file[bit / 8] ^= 1 << (bit % 8);
            let mut decoder = Decoder::new();
            let own = decoder.frame(&file).unwrap();
            let mut all = Vec::new();
            bytes(&own, &mut all);
            if own.is_damaged {
                wrong += 1;
                assert!(all.iter().all(|own| *own == 0), "{name} {bit}");
            } else {
                assert!(all == right || all.is_empty(), "{name} {bit}");
            }
            file[bit / 8] ^= 1 << (bit % 8);
        }
        for long in 0..file.len() {
            let mut decoder = Decoder::new();
            let own = decoder.frame(&file[..long]).unwrap();
            assert!(own.is_damaged && own.bytes < file.len(), "{name} {long}");
        }
    }
    assert!(wrong > 30_000, "{wrong}");
}

/// The same of what a Matroska has, that has no sum of all bytes: what the samples add up to tells it. (Not of its first twelve bytes, some of which only
/// say how the samples are to be moved up at last.)
#[test]
fn damage_is_told_by_the_samples() {
    for name in ["loss-one", "quiet"] {
        let file = file(name);
        let right = read(&file);
        let mut short = [&file[20..][..4], &file[24..]].concat();
        let mut wrong = 0;
        for bit in 12 * 8..short.len() * 8 {
            short[bit / 8] ^= 1 << (bit % 8);
            let mut decoder = Decoder::matroska();
            let own = decoder.frame(&short).unwrap();
            wrong += usize::from(own.is_damaged);
            let mut all = Vec::new();
            bytes(&own, &mut all);
            assert!(own.is_damaged || all.eq(&right), "{name} {bit}");
            short[bit / 8] ^= 1 << (bit % 8);
        }
        assert!(wrong > short.len() * 4, "{name}: {wrong}");
    }
}

/// One that is missing is as long as the last, and what comes after it is right.
#[test]
fn what_is_missing_is_silent() {
    let file = file("two");
    let mut decoder = Decoder::new();
    let first = decoder.frame(&file).unwrap().bytes;
    let own = decoder.frame(&[]).unwrap();
    assert!(own.is_damaged && own.bytes == 0 && own.places.len() == 2);
    assert!(matches!(own.samples, Samples::Whole { own, .. } if own == [0; 600]));
    let own = decoder.frame(&file[first..]).unwrap();
    assert!(!own.is_damaged && own.first == Some(300));
}
