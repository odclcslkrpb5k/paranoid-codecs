//! Sound as `FFmpeg` writes it with differences of four bits, against what it hears in it.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made sound and a program known to be good, where a failure is a test failure"
)]

use paranoid_adpcm::{Decoder, Error};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What `FFmpeg` writes, by its arguments.
fn ffmpeg(args: &str, end: &str) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let to = format!("{}/adpcm-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args.split_whitespace())
        .arg(&to)
        .output()
        .unwrap();
    assert!(ended.status.success(), "{args}: {}", String::from_utf8_lossy(&ended.stderr));
    let out = std::fs::read(&to).unwrap();
    std::fs::remove_file(&to).unwrap();
    out
}

/// What it hears in a file.
fn heard(file: &[u8], end: &str) -> Vec<i16> {
    let path = format!("{}/adpcm-in-{}-{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, file).unwrap();
    let own = ffmpeg(&format!("-i {path} -f s16le"), &format!("{end}.pcm"));
    std::fs::remove_file(&path).unwrap();
    own.as_chunks::<2>().0.iter().map(|own| i16::from_le_bytes(*own)).collect()
}

/// A chunk of a WAV.
fn chunk(file: &[u8], name: [u8; 4]) -> &[u8] {
    let at = file.windows(4).position(|own| *own == name).unwrap() + 4;
    let size = u32::from_le_bytes(*file[at..].first_chunk().unwrap());
    &file[at + 4..][..usize::try_from(size).unwrap()]
}

/// Tones, noise and loud jumps, so that steps go far up and down.
fn source(channels: u32) -> String {
    let one = "0.4*sin(2*PI*t*(200+900*t))+0.7*(random(0)-0.5)*gt(mod(t\\,0.5)\\,0.3)+0.9*gt(mod(t\\,0.21)\\,0.2)";
    let two = "0.8*sin(2*PI*t*(90+20*t))*gt(mod(t\\,0.4)\\,0.1)";
    let all = if channels == 1 { one.to_owned() } else { format!("{one}|{two}") };
    format!("-f lavfi -i aevalsrc=exprs={all}:s=22050:d=2")
}

#[test]
fn microsofts_sounds_as_it_did() {
    for channels in [1, 2] {
        let file = ffmpeg(&format!("{} -c:a adpcm_ms", source(channels)), "wav");
        let mut decoder = Decoder::new(*b"ms\0\x02", channels, chunk(&file, *b"fmt ")).unwrap();
        let own = decoder.frame(chunk(&file, *b"data")).unwrap();
        assert!(!own.is_damaged && own.samples.iter().any(|own| own.unsigned_abs() > 20_000));
        assert_eq!(own.channels, usize::try_from(channels).unwrap());
        assert!(own.samples == heard(&file, &format!("ms{channels}.wav")), "{channels}");
    }
}

/// `FFmpeg` rounds the parts of a step together, and the IMA each by itself, so they differ a little until the next block begins.
#[test]
fn the_imas_sounds_as_it_did() {
    for channels in [1, 2] {
        let file = ffmpeg(&format!("{} -c:a adpcm_ima_wav", source(channels)), "wav");
        let setup = chunk(&file, *b"fmt ");
        let mut decoder = Decoder::new(*b"ms\0\x11", channels, setup).unwrap();
        let every = decoder.block();
        let data = chunk(&file, *b"data");
        let own = decoder.frame(data).unwrap();
        assert!(!own.is_damaged);
        let wanted = heard(&file, &format!("ima{channels}.wav"));
        assert_eq!(own.samples.len(), wanted.len());
        let off = |(one, two): (&i16, &i16)| (i32::from(*one) - i32::from(*two)).abs();
        let most = own.samples.iter().zip(&wanted).map(off).max().unwrap();
        assert!(most < 1000, "{channels}: {most}");
        // Those that begin blocks are stored as they are.
        let long = own.samples.len() / (data.len() / every);
        for at in (0..wanted.len()).step_by(long) {
            assert_eq!(own.samples[at], wanted[at]);
        }
    }
}

#[test]
fn quicktimes_sounds_as_it_did() {
    for channels in [1, 2] {
        let file = ffmpeg(&format!("{} -c:a adpcm_ima_qt", source(channels)), "aifc");
        let at = file.windows(4).position(|own| own == b"SSND").unwrap() + 16;
        let mut decoder = Decoder::new(*b"ima4", channels, &[]).unwrap();
        assert_eq!(decoder.block(), 34 * usize::try_from(channels).unwrap());
        let data = &file[at..];
        let data = &data[..data.len() / decoder.block() * decoder.block()];
        let wanted = heard(&file, &format!("qt{channels}.aifc"));
        let own = decoder.frame(data).unwrap();
        assert!(!own.is_damaged);
        assert!(own.samples == wanted, "{channels}");
        // Packet by packet it is the same, and from the middle nearly so.
        decoder.reset();
        let every = decoder.block();
        let mut all = Vec::new();
        for own in data.chunks(every) {
            all.extend_from_slice(decoder.frame(own).unwrap().samples);
        }
        assert!(all == wanted, "{channels}");
        decoder.reset();
        let own = decoder.frame(&data[every * 100..]).unwrap().samples;
        let wanted = &wanted[own.len().abs_diff(wanted.len())..];
        assert!(own.iter().zip(wanted).all(|(one, two)| one.abs_diff(*two) < 256));
    }
}

/// A Flash film with these packets of sound, 22,050 samples a second.
fn film(channels: u32, packets: &[Vec<u8>]) -> Vec<u8> {
    let mut all = b"FLV\x01\x04\0\0\0\x09\0\0\0\0".to_vec();
    let first = if channels == 2 { 0x1B } else { 0x1A };
    for (own, time) in packets.iter().zip(0u8..) {
        let size = u32::try_from(own.len() + 1).unwrap().to_be_bytes();
        all.extend([8, size[1], size[2], size[3], 0, time, 0, 0, 0, 0, 0, first]);
        all.extend(own);
        all.extend((u32::try_from(own.len()).unwrap() + 12).to_be_bytes());
    }
    all
}

/// The packets of such a film.
fn packets(film: &[u8]) -> Vec<Vec<u8>> {
    let mut all = Vec::new();
    let mut rest = &film[13..];
    while let Some((head, own)) = rest.split_first_chunk::<11>() {
        let size = u32::from_be_bytes([0, head[1], head[2], head[3]]).try_into().unwrap();
        if head[0] == 8 {
            all.push(own[1..size].to_vec());
        }
        rest = &own[size + 4..];
    }
    all
}

#[test]
fn flashs_sounds_as_it_did() {
    for channels in [1, 2] {
        let read = |file: &[u8], what: &str| {
            let mut decoder = Decoder::new(*b"SWFA", channels, &[]).unwrap();
            let mut all = Vec::new();
            for own in packets(file) {
                let own = decoder.frame(&own).unwrap();
                assert!(!own.is_damaged, "{what}");
                all.extend_from_slice(own.samples);
            }
            assert!(
                all.len() > 8000 && all == heard(file, &format!("{what}{channels}.flv")),
                "{what}"
            );
        };
        read(&ffmpeg(&format!("{} -c:a adpcm_swf", source(channels)), "flv"), "made");
        // Any bytes are sound, and their first two bits say how many each difference has. (Long ones have more than one part.)
        for bits in 0..4u8 {
            let mut lot = 0x1234_5678_9ABC_DEF1u64 + u64::from(bits);
            let mut own = |long: usize| {
                let mut own: Vec<u8> = (0..long)
                    .map(|_| {
                        lot ^= lot << 13;
                        lot ^= lot >> 7;
                        lot ^= lot << 17;
                        lot.to_be_bytes()[0]
                    })
                    .collect();
                own[0] = own[0] & 0x3F | bits << 6;
                own
            };
            read(&film(channels, &[own(6000), own(3001), own(700)]), &format!("lot{bits}"));
        }
    }
    // One that ends within the first sample of the other channel.
    let mut decoder = Decoder::new(*b"SWFA", 2, &[]).unwrap();
    assert!(decoder.frame(&[0; 4]).unwrap().is_damaged);
    assert_eq!(decoder.frame(&[0x80, 0, 0, 0, 0, 0]).unwrap().samples, [0, 0]);
}

#[test]
fn what_cannot_be_is_refused_or_said() {
    let head = |block: u16, bits: u8| {
        let mut own = vec![0; 12];
        own.extend_from_slice(&block.to_le_bytes());
        own.extend_from_slice(&[bits, 0]);
        own
    };
    for (codec, channels, setup) in [
        (*b"mp4a", 2, head(512, 4)),
        (*b"ms\0\x02", 3, head(512, 4)),
        (*b"ms\0\x02", 0, head(512, 4)),
        (*b"ms\0\x02", 2, head(13, 4)),
        (*b"ms\0\x11", 2, head(512, 3)),
        (*b"ms\0\x11", 9, head(512, 4)),
        (*b"ms\0\x11", 2, head(7, 4)),
        (*b"ms\0\x11", 2, Vec::new()),
    ] {
        assert_eq!(Decoder::new(codec, channels, &setup).err(), Some(Error::Unknown), "{codec:?}");
    }
    // Without its pairs they are the usual ones, and no other.
    let mut decoder = Decoder::new(*b"ms\0\x02", 1, &head(8, 4)).unwrap();
    let own = decoder.frame(&[1, 16, 0, 100, 0, 50, 0, 0]).unwrap();
    assert_eq!((own.samples, own.is_damaged), (&[50, 100, 150, 200][..], false));
    assert!(decoder.frame(&[7, 16, 0, 100, 0, 50, 0, 0]).unwrap().is_damaged);
    // A block that is cut off sounds as far as it goes.
    assert!(decoder.frame(&[1, 16, 0]).unwrap().is_damaged);
    let mut decoder = Decoder::new(*b"ms\0\x11", 1, &head(12, 4)).unwrap();
    let own = decoder.frame(&[9, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert_eq!((own.samples.len(), own.samples[0], own.is_damaged), (9, 9, true));
    assert!(decoder.frame(&[9, 0, 89, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap().is_damaged);
    let own = decoder.frame(&[9, 0, 88, 0, 0, 0, 0, 0, 0, 0, 0, 0]).unwrap();
    assert!(!own.is_damaged && own.samples[1] == 9 + (32767 >> 3));
}
