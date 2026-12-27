//! Sound that is made here, and `FFmpeg`'s writer of FLAC.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: made sound and a program known to be good, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Numbers by chance, always the same.
pub(crate) struct Lot(pub(crate) u32);

impl Lot {
    pub(crate) fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 >> 3
    }
}

/// What is heard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Heard {
    /// Notes with some noise, channels alike.
    Notes,
    /// The same of which only the higher bits are used.
    Rough,
    /// All there can be, from the least to the most.
    Noise,
    Nothing,
}

/// So many samples of each channel, of so many bits: those of all channels for a time, and then the next.
pub(crate) fn sound(heard: Heard, channels: usize, depth: u32, count: usize) -> Vec<i32> {
    let mut lot = Lot(0x9E37_79B9);
    let mut all = Vec::new();
    // Waves that need no table: two numbers that turn round each other.
    let mut waves = [(1i64 << 28, 0i64), (1 << 27, 0), (1 << 26, 0)];
    for _ in 0..count {
        for ((a, b), by) in waves.iter_mut().zip([900, 2300, 7100]) {
            *a -= (*b * by) >> 16;
            *b += (*a * by) >> 16;
        }
        let shared: i64 = waves.iter().map(|own| own.0).sum();
        for channel in 0..channels {
            let own = i64::from(lot.next()) - (1 << 28);
            let own = match heard {
                Heard::Notes | Heard::Rough => {
                    shared * (9 - i64::try_from(channel).unwrap()) / 9 + (own >> 9)
                }
                Heard::Noise => own << 2,
                Heard::Nothing => 0,
            };
            // (Waves above have 30 bits and a sign.)
            let own = own.clamp(-(1 << 30), (1 << 30) - 1);
            let own = if depth == 32 { own << 1 } else { own >> (31 - depth) };
            let own = if heard == Heard::Rough { own >> 3 << 3 } else { own };
            all.push(i32::try_from(own).unwrap());
        }
    }
    all
}

/// Bytes that a program makes of others.
fn ffmpeg(args: &[&str], more: &[&str], input: &[u8]) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end: &str| {
        let name = format!("paranoid-flac-{}-{own}.{end}", std::process::id());
        std::env::temp_dir().join(name)
    };
    let (from, to) = (at("in"), at("out"));
    std::fs::write(&from, input).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args)
        .arg("-i")
        .arg(&from)
        .args(more)
        .arg(&to)
        .output()
        .unwrap();
    let out = std::fs::read(&to);
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    assert!(ended.status.success(), "{}", String::from_utf8_lossy(&ended.stderr));
    out.unwrap()
}

/// A file of these samples, written with these options. Of 16, 24 or 32 bits.
pub(crate) fn file(samples: &[i32], channels: usize, depth: u32, more: &str) -> Vec<u8> {
    let long = usize::try_from(depth.div_ceil(8)).unwrap();
    let bytes: Vec<u8> =
        samples.iter().flat_map(|own| own.to_le_bytes().into_iter().take(long)).collect();
    let channels = channels.to_string();
    let args = ["-f", &format!("s{depth}le"), "-ar", "48000", "-ac", &channels];
    let mut all = vec!["-c:a", "flac", "-strict", "-2", "-f", "flac"];
    all.extend(more.split_whitespace());
    ffmpeg(&args, &all, &bytes)
}

/// Where the frames of a file begin (RFC 9639, 8.1).
pub(crate) fn frames(file: &[u8]) -> usize {
    let mut at = 4;
    loop {
        let [kind, a, b, c] = *file.get(at..).and_then(<[u8]>::first_chunk::<4>).unwrap();
        at += 4 + usize::try_from(u32::from_be_bytes([0, a, b, c])).unwrap();
        if kind & 0x80 > 0 {
            return at;
        }
    }
}
