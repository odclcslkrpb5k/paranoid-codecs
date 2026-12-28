//! Sound that `FFmpeg` writes, and what it hears in it.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made sound and a program known to be good, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use paranoid_wma::Format;
use std::f64::consts::PI;
use std::process::Command;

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

/// A stream: what its file says of it, and its packets.
pub(crate) struct Stream {
    pub(crate) tag: u16,
    pub(crate) channels: usize,
    pub(crate) rate: u32,
    pub(crate) bytes: u32,
    pub(crate) align: usize,
    pub(crate) extra: Vec<u8>,
    pub(crate) data: Vec<u8>,
}

impl Stream {
    pub(crate) fn format(&self) -> Format<'_> {
        Format {
            tag: self.tag,
            channels: self.channels,
            rate: self.rate,
            bytes: self.bytes,
            align: self.align,
            extra: &self.extra,
        }
    }

    pub(crate) fn packets(&self) -> impl Iterator<Item = &[u8]> {
        self.data.chunks_exact(self.align)
    }

    /// What a WAV file says of it.
    pub(crate) fn head(&self) -> Vec<u8> {
        let short = |own: usize| u16::try_from(own).unwrap().to_le_bytes();
        let mut own = self.tag.to_le_bytes().to_vec();
        own.extend(short(self.channels));
        own.extend(self.rate.to_le_bytes());
        own.extend(self.bytes.to_le_bytes());
        own.extend(short(self.align));
        own.extend(short(16));
        own.extend(short(self.extra.len()));
        own.extend(&self.extra);
        own
    }

    /// As a WAV file.
    pub(crate) fn file(&self) -> Vec<u8> {
        let long = |own: usize| u32::try_from(own).unwrap().to_le_bytes();
        let mut own = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        own.extend(long(18 + self.extra.len()));
        own.extend(self.head());
        own.extend(b"data");
        own.extend(long(self.data.len()));
        own.extend(&self.data);
        own
    }

    pub(crate) fn read(file: &[u8]) -> Self {
        let short = |at: usize| u16::from_le_bytes([file[at], file[at + 1]]);
        let long = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        let mut own = Self {
            tag: 0,
            channels: 0,
            rate: 0,
            bytes: 0,
            align: 0,
            extra: Vec::new(),
            data: Vec::new(),
        };
        let mut at = 12;
        while at + 8 <= file.len() {
            let (from, size) = (at + 8, usize::try_from(long(at + 4)).unwrap());
            match &file[at..at + 4] {
                b"fmt " => {
                    own.tag = short(from);
                    own.channels = short(from + 2).into();
                    own.rate = long(from + 4);
                    own.bytes = long(from + 8);
                    own.align = short(from + 12).into();
                    own.extra = file[from + 18..from + size].to_vec();
                }
                b"data" => own.data = file[from..from + size].to_vec(),
                _ => (),
            }
            at = from + size + size % 2;
        }
        own
    }
}

/// Runs `FFmpeg` with a file for what goes in, and one for what comes out.
pub(crate) fn run(name: &str, from: &[u8], before: &str, after: &str) -> Vec<u8> {
    let dir = std::env::temp_dir().join(format!("paranoid-wma-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (one, two) = (dir.join("in"), dir.join("out"));
    std::fs::write(&one, from).unwrap();
    let done = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-flags", "+bitexact"])
        .args(before.split_whitespace())
        .arg("-i")
        .arg(&one)
        .args(after.split_whitespace())
        .arg(&two)
        .output()
        .unwrap();
    let own = std::fs::read(&two).unwrap_or_default();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(!own.is_empty(), "{after}: {}", String::from_utf8_lossy(&done.stderr));
    own
}

/// Waves that rise, with knocks and some noise in them, and other ones on each side.
pub(crate) fn sound(channels: usize, count: usize, rate: u32) -> Vec<f32> {
    let mut lot = Lot(1);
    let mut all = Vec::new();
    for at in 0..count {
        let time = f64::from(u32::try_from(at).unwrap()) / f64::from(rate);
        for channel in 0..channels {
            let side = f64::from(u32::try_from(channel).unwrap());
            let wave = (2.0 * PI * time * (300.0 + 200.0 * side + 900.0 * time)).sin() * 0.3;
            let knock = if at % 9000 < 300 { 0.4 } else { 0.01 };
            let noise = (f64::from(lot.next()) / 268_435_456.0 - 1.0) * knock;
            all.push(single(wave + noise));
        }
    }
    all
}

#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
fn single(own: f64) -> f32 {
    own as f32
}

/// A stream of `FFmpeg`'s encoder.
pub(crate) fn written(name: &str, version: u8, channels: usize, rate: u32, bits: u32) -> Stream {
    let own = sound(channels, 50_000, rate);
    let own: Vec<u8> = own.iter().flat_map(|own| own.to_le_bytes()).collect();
    let before = format!("-f f32le -ar {rate} -ac {channels}");
    let after = format!("-c:a wmav{version} -b:a {bits} -f wav");
    Stream::read(&run(name, &own, &before, &after))
}

/// What `FFmpeg` hears, with what comes before the first sample.
pub(crate) fn heard(name: &str, stream: &Stream) -> Vec<f32> {
    // (Its reader puts packets together, unless told not to.)
    let before = "-flags2 +skip_manual -max_size 1 -f wav";
    let own = run(name, &stream.file(), before, "-c:a pcm_f32le -f f32le");
    own.as_chunks().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}
