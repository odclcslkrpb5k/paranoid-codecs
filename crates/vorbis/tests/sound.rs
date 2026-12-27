//! Sound that two programs write, against what `FFmpeg` hears in it.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

mod made;

use made::{file, head, heard, heard_by_libvorbis, packets, sound};
use paranoid_vorbis::{Decoder, Error, Place};

/// How much a sample may be off: an eighth of what the last of 16 bits is worth. (Both round in their own way.)
const OFF: f32 = 4e-6;

/// All of a stream.
fn read(packets: &[Vec<u8>]) -> Vec<f32> {
    let mut decoder = Decoder::new(&head(packets)).unwrap();
    let mut all = Vec::new();
    for own in &packets[3..] {
        let own = decoder.frame(own);
        assert!(!own.is_damaged);
        all.extend_from_slice(own.samples);
    }
    all
}

/// The first sample that is off by more than it may be.
fn wrong(own: &[f32], wanted: &[f32]) -> Option<(usize, f32, f32)> {
    let off = own.iter().zip(wanted).position(|(own, wanted)| (own - wanted).abs() > OFF);
    off.map(|at| (at, own[at], wanted[at]))
}

fn same(channels: usize, rate: u32, more: &str) {
    let file = file(&sound(channels, 60_000), channels, rate, more);
    let wanted = heard(&file);
    let own = read(&packets(&file));
    assert_eq!(wrong(&own, &wanted), None, "{channels} {rate} {more}");
    // (The file says where it ends, amid a block.)
    assert!(wanted.len() > 50_000 && own.len() >= wanted.len(), "{} {}", own.len(), wanted.len());
}

#[test]
fn all_channels() {
    for channels in 1..=8 {
        same(channels, 48_000, "-c:a libvorbis -q:a 3");
    }
}

#[test]
fn all_rates() {
    for rate in [8000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 96_000, 192_000] {
        same(2, rate, "-c:a libvorbis -q:a 5");
        same(1, rate, "-c:a libvorbis -q:a 1");
    }
}

#[test]
fn all_qualities() {
    for quality in -1..=10 {
        same(2, 44_100, &format!("-c:a libvorbis -q:a {quality}"));
    }
}

/// `FFmpeg` hears its own files otherwise than `libvorbis` does: by a twentieth of the loudest at times.
#[test]
fn another_writer() {
    for quality in [1, 3, 8] {
        let more = format!("-c:a vorbis -strict -2 -q:a {quality}");
        let file = file(&sound(2, 60_000), 2, 44_100, &more);
        let wanted = heard_by_libvorbis(&file);
        let own: Vec<f32> = read(&packets(&file)).iter().map(|own| own * 32_767.0).collect();
        let off = own.iter().zip(&wanted).position(|(own, wanted)| (own - wanted).abs() > 1.01);
        assert_eq!(off, None, "{quality}");
        assert!(wanted.len() > 50_000);
    }
}

#[test]
fn any_packet_from_the_one_before_it_on() {
    let file = file(&sound(2, 60_000), 2, 48_000, "-c:a libvorbis -q:a 4");
    let packets = packets(&file);
    let mut decoder = Decoder::of(&packets[0], &packets[2]).unwrap();
    assert_eq!((decoder.rate(), decoder.places()), (48_000, &[Place::Left, Place::Right][..]));
    let all: Vec<Vec<f32>> =
        packets[3..].iter().map(|own| decoder.frame(own).samples.to_vec()).collect();
    assert_eq!(all[0], []);
    let longs: Vec<usize> = packets[3..].iter().map(|own| decoder.length(own).unwrap()).collect();
    assert!(longs.iter().any(|own| *own != longs[0]), "both sizes");
    for at in (1..all.len()).rev() {
        assert_eq!(all[at].len(), longs[at - 1] + longs[at]);
        decoder.reset();
        assert_eq!(decoder.frame(&packets[at + 2]).samples, []);
        assert_eq!(decoder.frame(&packets[at + 3]).samples, all[at]);
    }
}

#[test]
fn what_is_no_packet_is_silent_and_as_long() {
    let file = file(&sound(2, 30_000), 2, 48_000, "-c:a libvorbis -q:a 4");
    let packets = packets(&file);
    let mut decoder = Decoder::new(&head(&packets)).unwrap();
    for own in &packets[3..7] {
        decoder.frame(own);
    }
    let long = decoder.length(&packets[6]).unwrap();
    for own in [&[][..], &packets[0]] {
        assert_eq!(decoder.length(own), None);
        let own = decoder.frame(own);
        assert!(own.is_damaged);
        assert_eq!(own.samples.len(), 2 * long);
    }
    assert!(decoder.frame(&[]).samples.iter().all(|own| *own == 0.0));
}

#[test]
fn heads_as_files_have_them() {
    use Place::{BackLeft, BackRight, Center, Left, Low, Right};
    let packets = packets(&file(&sound(6, 5000), 6, 48_000, "-c:a libvorbis"));
    let mut own = Vec::new();
    for packet in &packets[..3] {
        own.extend_from_slice(&u16::try_from(packet.len()).unwrap().to_be_bytes());
        own.extend_from_slice(packet);
    }
    let places = [Left, Right, Center, Low, BackLeft, BackRight];
    assert_eq!(Decoder::new(&own).unwrap().places(), places);
    assert_eq!(Decoder::new(&head(&packets)).unwrap().places(), places);
    // (All of the head has to be there.)
    for long in [0, 1, 10, 100, own.len() - 1] {
        assert_eq!(Decoder::new(&own[..long]).unwrap_err(), Error::Unknown);
    }
}
