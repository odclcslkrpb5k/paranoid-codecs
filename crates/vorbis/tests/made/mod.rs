//! Sound that is made here, `FFmpeg`'s two writers of Vorbis, and its reader.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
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

/// So many samples of each channel, as 32 bits: those of all channels for a time, and then the next. Notes, with strokes and silence.
pub(crate) fn sound(channels: usize, count: usize) -> Vec<u8> {
    let mut lot = Lot(0x9E37_79B9);
    let mut all = Vec::new();
    // Waves that need no table: two numbers that turn round each other.
    let mut waves = [(1i64 << 28, 0i64), (1 << 27, 0), (1 << 26, 0)];
    for at in 0..count {
        for ((a, b), by) in waves.iter_mut().zip([900, 2300, 17_100]) {
            *a -= (*b * by) >> 16;
            *b += (*a * by) >> 16;
        }
        let shared: i64 = waves.iter().map(|own| own.0).sum();
        // (A stroke needs short blocks.)
        let loud = 5 - i64::try_from(at % 6000 / 1000).unwrap();
        for channel in 0..channels {
            let noise = (i64::from(lot.next()) - (1 << 28)) >> 1;
            let own = shared * (9 - i64::try_from(channel).unwrap()) / 9 + noise * loud / 5;
            let own = if at % 20_000 > 17_000 { 0 } else { own };
            all.extend_from_slice(&i32::try_from(own).unwrap().to_le_bytes());
        }
    }
    all
}

/// Bytes that a program makes of others.
pub(crate) fn ffmpeg(args: &str, more: &str, input: &[u8]) -> Vec<u8> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let at = |end: &str| {
        let name = format!("paranoid-vorbis-{}-{own}.{end}", std::process::id());
        std::env::temp_dir().join(name)
    };
    let (from, to) = (at("in"), at("out"));
    std::fs::write(&from, input).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
        .args(args.split_whitespace())
        .arg("-i")
        .arg(&from)
        .args(more.split_whitespace())
        .arg(&to)
        .output()
        .unwrap();
    let out = std::fs::read(&to);
    let _gone = std::fs::remove_file(&from);
    let _gone = std::fs::remove_file(&to);
    assert!(ended.status.success(), "{}", String::from_utf8_lossy(&ended.stderr));
    out.unwrap()
}

/// An Ogg of these samples, written with these options.
pub(crate) fn file(samples: &[u8], channels: usize, rate: u32, more: &str) -> Vec<u8> {
    ffmpeg(&format!("-f s32le -ar {rate} -ac {channels}"), &format!("{more} -f ogg"), samples)
}

/// What `FFmpeg` hears in it.
pub(crate) fn heard(file: &[u8]) -> Vec<f32> {
    let own = ffmpeg("-c:a vorbis", "-c:a pcm_f32le -f f32le", file);
    own.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}

/// What `libvorbis` hears in it, as 16 bits, of which what is beyond is cut off.
pub(crate) fn heard_by_libvorbis(file: &[u8]) -> Vec<f32> {
    let own = ffmpeg("-flags2 +skip_manual -c:a libvorbis", "-c:a pcm_s16le -f s16le", file);
    own.as_chunks::<2>().0.iter().map(|own| f32::from(i16::from_le_bytes(*own))).collect()
}

/// The packets of an Ogg with one stream (RFC 3533, 6).
pub(crate) fn packets(file: &[u8]) -> Vec<Vec<u8>> {
    let mut all = vec![Vec::new()];
    let mut rest = file;
    while let Some(own) = rest.strip_prefix(b"OggS") {
        let count = usize::from(*own.get(22).unwrap());
        let (longs, mut bytes) = own.get(23..).unwrap().split_at(count);
        // (A file that was cut off ends amid a page.)
        if bytes.len() < longs.iter().map(|own| usize::from(*own)).sum() {
            break;
        }
        for long in longs {
            let (own, after) = bytes.split_at(usize::from(*long));
            all.last_mut().unwrap().extend_from_slice(own);
            if *long < 255 {
                all.push(Vec::new());
            }
            bytes = after;
        }
        rest = bytes;
    }
    all.pop();
    all
}

/// The first three packets as Matroska has them.
pub(crate) fn head(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut all = vec![2];
    for own in &packets[..2] {
        all.extend(std::iter::repeat_n(255, own.len() / 255));
        all.push(u8::try_from(own.len() % 255).unwrap());
    }
    all.extend(packets[..3].iter().flatten());
    all
}
