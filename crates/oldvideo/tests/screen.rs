//! Flash Screen Video: as `FFmpeg` encodes it, and samples made by hand, which it reads the same.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

use paranoid_oldvideo::{Error, Limits, Run, Setup};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

/// What a sample is: whether the film says it is a key picture, and its bytes.
type Sample = (bool, Vec<u8>);

fn place(end: &str) -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}/screen-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id())
}

fn ffmpeg(own: &str) {
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(own.split_whitespace())
        .output()
        .unwrap();
    assert!(ended.status.success(), "{own}: {}", String::from_utf8_lossy(&ended.stderr));
}

/// What `FFmpeg` reads in a film: red, green, blue and how opaque it is.
fn read(film: &str) -> Vec<u8> {
    let to = place("raw");
    ffmpeg(&format!("-i {film} -fps_mode passthrough -f rawvideo -pix_fmt rgba {to}"));
    let own = std::fs::read(&to).unwrap();
    std::fs::remove_file(&to).unwrap();
    std::fs::remove_file(film).unwrap();
    own
}

/// Some pictures as `FFmpeg` encodes them, and as it reads them.
fn made(source: &str, codec: &str) -> (Vec<Sample>, Vec<u8>) {
    let at = place("flv");
    ffmpeg(&format!("-f lavfi -i {source} -c:v {codec} {at}"));
    let film = std::fs::read(&at).unwrap();
    let mut samples = Vec::new();
    let mut rest = &film[13..];
    while let Some((head, after)) = rest.split_first_chunk::<11>() {
        let long = usize::try_from(u32::from_be_bytes([0, head[1], head[2], head[3]])).unwrap();
        if head[0] == 9 {
            samples.push((after[0] >> 4 == 1, after[1..long].to_vec()));
        }
        rest = &after[long + 4..];
    }
    (samples, read(&at))
}

/// Samples of the second version in a film, as `FFmpeg` reads them.
fn theirs(samples: &[Sample]) -> Vec<u8> {
    let mut film = b"FLV\x01\x01\0\0\0\x09\0\0\0\0".to_vec();
    for ((is_key, own), time) in samples.iter().zip(0u8..) {
        let [_, long @ ..] = u32::try_from(own.len() + 1).unwrap().to_be_bytes();
        let kind = if *is_key { 0x16 } else { 0x26 };
        film.extend([&[9][..], &long, &[0, time * 40, 0, 0, 0, 0, 0, kind], own].concat());
        film.extend(u32::try_from(own.len() + 12).unwrap().to_be_bytes());
    }
    let at = place("flv");
    std::fs::write(&at, film).unwrap();
    read(&at)
}

fn run(samples: &[Sample], is_second: bool) -> Run {
    let setup = Setup::of_screen(&samples[0].1, is_second).unwrap();
    let mut run = Run::new(Limits::default(), &setup).unwrap();
    for (is_key, own) in samples {
        assert!(run.push_told(own, Some(*is_key)).unwrap().sound);
    }
    run
}

/// All pictures, the last one first: each is made of those that it needs.
fn pictures(samples: &[Sample], run: &mut Run) -> Vec<u8> {
    let go = AtomicBool::new(false);
    let mut all = Vec::new();
    for at in (0..samples.len()).rev() {
        run.let_go(0);
        let own = run.picture(at, |at| &samples[at].1, &go).unwrap().unwrap();
        assert!(own.complete);
        all.push(own.pixels);
    }
    all.reverse();
    all.concat()
}

#[test]
fn both_versions_as_they_are_encoded() {
    for (source, codec) in [
        ("testsrc2=s=150x70:r=10:d=1", "flashsv -g 4"),
        ("testsrc=s=320x240:r=10:d=1", "flashsv"),
        ("testsrc2=s=160x96:r=10:d=1", "flashsv2 -g 4"),
        ("testsrc=s=320x240:r=10:d=2", "flashsv2 -g 12"),
    ] {
        let (samples, theirs) = made(source, codec);
        assert!(samples.len() >= 10, "{codec}");
        let mut run = run(&samples, codec.starts_with("flashsv2"));
        assert!(run.said(0).begins && !run.said(1).begins, "{codec}");
        assert!(pictures(&samples, &mut run) == theirs, "{source} {codec}");
    }
}

/// Bytes in a stream of zlib that stores them as they are.
fn stored(own: &[u8]) -> Vec<u8> {
    let long = u16::try_from(own.len()).unwrap();
    let mut sums = (1u32, 0u32);
    for byte in own {
        sums.0 = (sums.0 + u32::from(*byte)) % 65_521;
        sums.1 = (sums.1 + sums.0) % 65_521;
    }
    let sum = (sums.1 << 16 | sums.0).to_be_bytes();
    [&[0x78, 1, 1][..], &long.to_le_bytes(), &(!long).to_le_bytes(), own, &sum].concat()
}

/// A sample of the second version, of 32 by 16 pixels in two squares.
fn sample(squares: [Vec<u8>; 2]) -> Vec<u8> {
    let mut all = vec![0, 32, 0, 16, 0];
    for own in squares {
        all.extend(u16::try_from(own.len()).unwrap().to_be_bytes());
        all.extend(own);
    }
    all
}

fn with(form: &[u8], own: &[u8]) -> Vec<u8> {
    [form, own].concat()
}

/// The pixels of a square, each other than the next.
fn square() -> Vec<u8> {
    (0..768u32).map(|own| (own * own * 7 + own / 3).to_le_bytes()[0]).collect()
}

#[test]
fn colours_of_one_byte_or_two() {
    let all: Vec<u8> = (0..128).collect();
    let more: Vec<u8> = (0..128u16).flat_map(|own| (0x8000 | (own * 257)).to_be_bytes()).collect();
    let own = with(&[0x10], &stored(&[all, more].concat()));
    let samples = [(true, sample([own, with(&[0], &stored(&square()))]))];
    assert!(pictures(&samples, &mut run(&samples, true)) == theirs(&samples), "colours");
}

/// Lines alone, and streams that go on: both of the last key picture, and not of the one before.
#[test]
fn what_is_made_of_the_key_picture() {
    // Made by zlib with the 768 bytes of `square` before it, of which it is the same but for ten bytes.
    #[rustfmt::skip]
    const GOES_ON: [u8; 29] = [
        0x63, 0xA0, 0x43, 0xFA, 0x3F, 0xE2, 0x7A, 0x3A, 0x67, 0xFB, 0x79, 0xAE, 0x74, 0xC7, 0xB0, 0xD1, 0xF4, 0x3F, 0x9A, 0xFE, 0x07, 0x57, 0xFA, 0x07, 0x00, 0xFE, 0x78, 0xFD, 0x51,
    ];
    let plain = |own: u8| with(&[0], &stored(&[own; 768]));
    let samples = [
        (true, sample([with(&[0], &stored(&square())), plain(9)])),
        // All of it is there, but it is no key picture.
        (false, sample([plain(77), plain(99)])),
        (false, sample([with(&[4, 3, 5], &stored(&[50; 5 * 48])), Vec::new()])),
        (false, sample([with(&[1], &GOES_ON), with(&[4, 0, 0], &[])])),
        (true, sample([plain(1), plain(2)])),
        (false, sample([with(&[4, 15, 1], &stored(&[50; 48])), Vec::new()])),
    ];
    let mut own = run(&samples, true);
    let begins: Vec<bool> = (0..6).map(|at| own.said(at).begins).collect();
    assert_eq!(begins, [true, true, false, false, true, false]);
    assert_eq!(own.needs(3).unwrap().map(|own| own.frames), Some(4));
    assert!(pictures(&samples, &mut own) == theirs(&samples), "of the key picture");
    // Not told which one is a key picture, all that need none before them are.
    let setup = Setup::of_screen(&samples[0].1, true).unwrap();
    let mut other = Run::new(Limits::default(), &setup).unwrap();
    samples[..3].iter().for_each(|own| assert!(other.push(&own.1).unwrap().sound));
    assert_eq!(other.needs(2).unwrap().map(|own| own.frames), Some(2));
}

#[test]
fn damage_is_told() {
    let go = AtomicBool::new(false);
    let plain = |own: u8| with(&[0], &stored(&[own; 768]));
    let whole = sample([plain(1), plain(2)]);
    let setup = Setup::of_screen(&whole, true).unwrap();
    let new = || Run::new(Limits::default(), &setup).unwrap();
    let mut other = whole.clone();
    other[1] = 48;
    for own in [
        // Cut off, of another size, with lines that a square has not, of another depth, and with a palette.
        whole[..whole.len() - 1].to_vec(),
        other,
        sample([with(&[4, 15, 2], &stored(&[50; 96])), plain(2)]),
        sample([with(&[8], &stored(&[50; 768])), plain(2)]),
        [&whole[..4], &[1], &whole[5..]].concat(),
    ] {
        let mut run = new();
        assert!(run.push(&whole).unwrap().sound);
        let said = run.push(&own).unwrap();
        assert!(!said.sound && !said.begins, "{own:?}");
        assert!(
            !run.picture(1, |at| if at == 0 { &whole } else { &own }, &go)
                .unwrap()
                .unwrap()
                .complete
        );
    }
    // Too few pixels, and a sum that is wrong: only unpacking tells.
    let mut wrong = stored(&[1; 768]);
    *wrong.last_mut().unwrap() ^= 1;
    for own in [with(&[0], &stored(&[1; 767])), with(&[0], &wrong)] {
        let own = sample([own, plain(2)]);
        let mut run = new();
        assert!(run.push(&own).unwrap().sound);
        let picture = run.picture(0, |_| &own, &go).unwrap().unwrap();
        assert!(!picture.complete);
        // The other square is there all the same.
        assert_eq!(picture.pixels[16 * 4..20 * 4], [2, 2, 2, 255].repeat(4));
    }
    // Lines without the picture that they belong to.
    let own = sample([with(&[4, 0, 1], &stored(&[1; 48])), plain(2)]);
    let mut run = new();
    assert!(!run.push(&own).unwrap().sound);
    assert!(!run.picture(0, |_| &own, &go).unwrap().unwrap().complete);
    // Unpacking is paid for.
    let mut run = new();
    run.push(&whole).unwrap();
    run.picture(0, |_| &whole, &go).unwrap();
    run.let_go(0);
    run.set_max_work(run.spent() - 1);
    assert_eq!(run.picture(0, |_| &whole, &go).unwrap_err(), Error::WorkLimit);
}
