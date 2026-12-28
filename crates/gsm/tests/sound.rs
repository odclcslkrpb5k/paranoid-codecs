//! Noise and tones as `FFmpeg`'s libgsm encodes them, compared sample for sample with what it reads itself; and frames of random bits.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: made sound, where a failure is a test failure"
)]

use paranoid_gsm::{Decoder, Error};
use std::process::Command;

fn run(name: &str, how: &str, input: &[u8]) -> Vec<u8> {
    let at =
        |end| format!("{}/gsm-{}-{name}.{end}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let (from, to) = (at("in"), at("out"));
    std::fs::write(&from, input).unwrap();
    let how = how.replace("INPUT", &from);
    let ended = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-y"])
        .args(how.split_whitespace())
        .arg(&to)
        .output()
        .unwrap();
    assert!(ended.status.success(), "{how}: {}", String::from_utf8_lossy(&ended.stderr));
    let own = std::fs::read(&to).unwrap();
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    own
}

fn sound(name: &str, how: &str, data: &[u8]) -> Vec<i16> {
    let own = run(name, &format!("{how} -i INPUT -f s16le"), data);
    own.as_chunks::<2>().0.iter().map(|own| i16::from_le_bytes(*own)).collect()
}

const SOURCE: &str = "-f lavfi -i aevalsrc='0.4*sin(2*PI*(200+300*t)*t)+0.2*random(0)':s=8000:d=3";

/// Bytes drawn by lot.
fn drawn(long: usize) -> Vec<u8> {
    let mut own = 0x9E37_79B9_7F4A_7C15u64;
    (0..long)
        .map(|_| {
            own ^= own << 13;
            own ^= own >> 7;
            own ^= own << 17;
            own.to_be_bytes()[0]
        })
        .collect()
}

#[test]
fn frames_of_their_own() {
    let made = run("a", &format!("{SOURCE} -c:a libgsm -f gsm"), &[]);
    let mut lots = drawn(33 * 400);
    for own in lots.as_chunks_mut::<33>().0 {
        own[0] = own[0] & 15 | 0xD0;
    }
    for (name, data) in [("b", made), ("c", lots)] {
        let mut decoder = Decoder::new(*b"agsm").unwrap();
        let own = decoder.frame(&data).unwrap();
        assert!(!own.is_damaged);
        assert_eq!(own.samples, sound(name, "-f gsm -c:a libgsm", &data), "{name}");
    }
}

#[test]
fn as_microsoft_packs_them() {
    let made = run("d", &format!("{SOURCE} -c:a libgsm_ms -f wav"), &[]);
    let start = made.windows(4).position(|own| own == b"data").unwrap() + 8;
    let mut lots = made.clone();
    let long = lots.len() - start;
    lots[start..].clone_from_slice(&drawn(long));
    for (name, data) in [("e", made), ("f", lots)] {
        let mut decoder = Decoder::new(*b"ms\0\x31").unwrap();
        let own = decoder.frame(&data[start..]).unwrap();
        let theirs = sound(name, "-c:a libgsm_ms", &data);
        assert!(theirs.len() > 20_000);
        assert_eq!(own.samples[..theirs.len()], theirs, "{name}");
    }
}

#[test]
fn what_is_not_whole() {
    assert_eq!(Decoder::new(*b"mp4a").unwrap_err(), Error::Unknown);
    let mut decoder = Decoder::new(*b"agsm").unwrap();
    let data = [&[0xD0; 33][..], &[0; 33], &[0xD1; 40]].concat();
    let own = decoder.frame(&data).unwrap();
    assert_eq!((own.samples.len(), own.is_damaged), (320, true));
    let first = own.samples.to_vec();
    decoder.reset();
    assert_eq!(decoder.frame(&data).unwrap().samples, first);
    assert_eq!(decoder.frame(&[]).unwrap().samples, []);
}
