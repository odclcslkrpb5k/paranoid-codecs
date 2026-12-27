//! Sound that is made here, `FFmpeg`'s writer of ALAC, and its reader; and the simplest file that both know (Apple's CAF).
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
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
        let name = format!("paranoid-alac-{}-{own}.{end}", std::process::id());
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

/// These samples as a file holds them.
fn plain(samples: &[i32], depth: u32) -> Vec<u8> {
    let long = usize::try_from(depth.div_ceil(8)).unwrap();
    samples.iter().flat_map(|own| own.to_le_bytes().into_iter().take(long)).collect()
}

/// A film's sound: what is said of it, and its frames.
pub(crate) struct Sound {
    pub(crate) head: Vec<u8>,
    pub(crate) frames: Vec<Vec<u8>>,
}

fn number(own: &[u8]) -> usize {
    own.iter().fold(0, |all, own| all << 8 | usize::from(*own))
}

/// These samples, of 16 or 24 bits, written with these options.
pub(crate) fn written(samples: &[i32], channels: usize, depth: u32, more: &str) -> Sound {
    // (Those that Apple's program has: FFmpeg would mix others down.)
    let layouts = ["mono", "stereo", "3.0", "4.0", "5.0", "5.1", "6.1(back)", "7.1(wide)"];
    let layout = layouts[channels - 1];
    let args = ["-f", &format!("s{depth}le"), "-ar", "48000", "-channel_layout", layout];
    let mut all = vec!["-c:a", "alac", "-f", "caf"];
    all.extend(more.split_whitespace());
    let file = ffmpeg(&args, &all, &plain(samples, depth));
    // Parts, each with its name and length.
    let (mut head, mut sizes, mut data) = (Vec::new(), Vec::new(), Vec::new());
    let mut rest = &file[8..];
    while let Some((own, after)) = rest.split_first_chunk::<12>() {
        let long = number(&own[4..]).min(after.len());
        let (part, after) = after.split_at(long);
        match &own[..4] {
            b"kuki" => head = part.to_vec(),
            b"pakt" => {
                let mut own = 0;
                for byte in &part[24..] {
                    own = own << 7 | usize::from(byte & 0x7F);
                    if byte & 0x80 == 0 {
                        sizes.push(own);
                        own = 0;
                    }
                }
                sizes.truncate(number(&part[..8]));
            }
            b"data" => data = part[4..].to_vec(),
            _ => {}
        }
        rest = after;
    }
    let mut data = data.as_slice();
    let frames = sizes.into_iter().map(|long| {
        let (own, after) = data.split_at(long);
        data = after;
        own.to_vec()
    });
    Sound { head, frames: frames.collect() }
}

/// What `FFmpeg` makes of frames that are all of `long` samples.
pub(crate) fn wanted(sound: &Sound, channels: usize, depth: u32, long: u32) -> Vec<i32> {
    let mut file = b"caff\0\x01\0\0".to_vec();
    let mut part = |name: &[u8; 4], own: &[u8]| {
        file.extend(name);
        file.extend(u64::try_from(own.len()).unwrap().to_be_bytes());
        file.extend(own);
    };
    let count = u32::try_from(channels).unwrap();
    let kind = [16, 20, 24, 32].iter().position(|own| *own == depth).unwrap();
    let mut all = 48_000f64.to_be_bytes().to_vec();
    all.extend(b"alac");
    for own in [u32::try_from(kind).unwrap() + 1, 0, long, count, 0] {
        all.extend(own.to_be_bytes());
    }
    part(b"desc", &all);
    part(b"kuki", &sound.head);
    let frames = u64::try_from(sound.frames.len()).unwrap();
    let mut all = frames.to_be_bytes().to_vec();
    all.extend((frames * u64::from(long)).to_be_bytes());
    all.extend([0; 8]);
    for own in &sound.frames {
        for by in (0..4).rev() {
            let own = own.len() >> (7 * by);
            if own > 0 || by == 0 {
                let more = if by > 0 { 0x80 } else { 0 };
                all.push(u8::try_from(own & 0x7F).unwrap() | more);
            }
        }
    }
    part(b"pakt", &all);
    part(b"data", &[&[0; 4], sound.frames.concat().as_slice()].concat());
    ffmpeg(&[], &["-f", "s32le"], &file)
        .as_chunks::<4>()
        .0
        .iter()
        .map(|own| i32::from_le_bytes(*own) >> (32 - depth))
        .collect()
}
