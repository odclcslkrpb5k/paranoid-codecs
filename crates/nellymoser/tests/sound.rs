//! Sound of Nellymoser's, against what `FFmpeg` hears in it.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: made sound and a program known to be good, where a failure is a test failure"
)]

use paranoid_nellymoser::{BLOCK, Decoder, SAMPLES};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What `FFmpeg` writes, by its arguments.
fn ffmpeg(args: &str, end: &str) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let to = format!("{}/nelly-{}-{own}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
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

/// What it hears in these packets, put into a Flash film of 22,050 samples a second.
fn heard(packets: &[u8], name: &str) -> Vec<f32> {
    let mut film = b"FLV\x01\x04\0\0\0\x09\0\0\0\0".to_vec();
    for own in packets.chunks(BLOCK) {
        film.extend([8, 0, 0, 65, 0, 0, 0, 0, 0, 0, 0, 0x6A]);
        film.extend(own);
        film.extend([0, 0, 0, 76]);
    }
    let path = format!("{}/nelly-in-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, film).unwrap();
    let own = ffmpeg(&format!("-i {path} -f f32le"), &format!("{name}.pcm"));
    std::fs::remove_file(&path).unwrap();
    own.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}

fn ours(packets: &[u8]) -> Vec<f32> {
    let mut decoder = Decoder::new().unwrap();
    let own = decoder.frame(packets).unwrap();
    assert!(!own.is_damaged);
    own.samples.to_vec()
}

/// How much louder the sound is than what two hear differently in it, in decibels.
fn apart(own: &[f32], other: &[f32]) -> f64 {
    assert_eq!(own.len(), other.len());
    let sum = |all: &mut dyn Iterator<Item = f64>| all.map(|own| own * own).sum::<f64>();
    let loud = sum(&mut other.iter().map(|own| f64::from(*own)));
    let off = sum(&mut own.iter().zip(other).map(|(a, b)| f64::from(*a) - f64::from(*b)));
    10.0 * (loud / off.max(1e-30)).log10()
}

fn lot(seed: u32) -> impl FnMut() -> u8 {
    let mut own = seed;
    move || {
        own = own.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        own.to_be_bytes()[0]
    }
}

/// The first 73 lines are as loud as each other, and the other 51 are half as loud or less: then those have two bits, and these one. So no line
/// is noise, and all is as it is told.
#[test]
fn all_that_is_told_sounds_the_same() {
    let mut lot = lot(7);
    let mut all = Vec::new();
    for _ in 0..200 {
        let mut own = [0u8; BLOCK];
        own.fill_with(&mut lot);
        // (How much louder each band is than the one before, in 5 bits after the first 6: 17 is next to nothing, and 10 a bit less.)
        for band in 0..22 {
            let next = if band == 18 { 10 } else { 17 };
            for bit in 0..5 {
                let at = 6 + band * 5 + bit;
                let is_set = next >> bit & 1 == 1;
                own[at / 8] = own[at / 8] & !(1 << (at % 8)) | u8::from(is_set) << (at % 8);
            }
        }
        all.extend(own);
    }
    let apart = apart(&ours(&all), &heard(&all, "flat"));
    assert!(apart > 110.0, "{apart}");
}

#[test]
fn what_is_encoded_sounds_as_it_did() {
    let source = "-f lavfi -i aevalsrc=exprs=0.4*sin(2*PI*t*(200+900*t))+0.3*sin(2*PI*3000*t)*lt(mod(t\\,0.4)\\,0.2):s=22050:d=2";
    let film = ffmpeg(&format!("{source} -c:a nellymoser -flvflags no_metadata"), "flv");
    let mut packets = Vec::new();
    let mut rest = &film[13..];
    while let Some((head, own)) = rest.split_first_chunk::<11>() {
        let size = u32::from_be_bytes([0, head[1], head[2], head[3]]).try_into().unwrap();
        packets.extend_from_slice(&own[1..size]);
        rest = &own[size + 4..];
    }
    let (own, theirs) = (ours(&packets), heard(&packets, "tone"));
    // (All but the noise, which each makes for itself.)
    let apart = apart(&own, &theirs);
    assert!(own.len() > 44_000 && apart > 20.0, "{apart}");
}

#[test]
fn packets_can_be_cut_and_joined() {
    let mut lot = lot(3);
    let all: Vec<u8> = (0..BLOCK * 20).map(|_| lot()).collect();
    let whole = ours(&all);
    assert_eq!(whole.len(), 20 * SAMPLES);
    let mut decoder = Decoder::new().unwrap();
    // A reset is as new.
    decoder.frame(&all[..BLOCK * 3]).unwrap();
    decoder.reset();
    let mut parts = Vec::new();
    for own in all.chunks(BLOCK * 7) {
        parts.extend_from_slice(decoder.frame(own).unwrap().samples);
    }
    assert_eq!(parts, whole);
    let own = decoder.frame(&all[..=BLOCK]).unwrap();
    assert!(own.is_damaged && own.samples.len() == SAMPLES);
}
