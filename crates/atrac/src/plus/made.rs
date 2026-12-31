//! Frames by lot, against what `FFmpeg` hears in them. All codes are whole, so any bits at all say something: a part of a frame is drawn again until it makes
//! sense, and the reader says where the next one begins.
#![expect(
    clippy::arithmetic_side_effects,
    reason = "a test: files made here and a program known to be good, where a failure is a test failure"
)]

use super::read::{self, Lines};
use super::tones::Tones;
use super::{BANDS, END, SAMPLES, UNITS_OF, gains};
use crate::bits::Bits;
use crate::{Decoder, Format, PLUS};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// Bits by lot.
struct Lot {
    own: u64,
    data: Vec<u8>,
    at: usize,
    /// How many bands each unit had in the last frame. None gets more: `FFmpeg` 8.0.1 then takes for how one begins what an older frame said.
    bands: [usize; 5],
}

impl Lot {
    /// Draws all bits again from the place on.
    fn draw(&mut self) {
        let from = self.at / 8;
        let keep = 0xFFu8.checked_shr(u32::try_from(self.at % 8).unwrap()).unwrap();
        for (number, to) in self.data.iter_mut().enumerate().skip(from) {
            self.own = self
                .own
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let [own, ..] = self.own.to_be_bytes();
            *to = if number == from { *to & !keep | own & keep } else { own };
        }
    }

    fn put(&mut self, own: u16, bits: usize) {
        for bit in (0..bits).rev() {
            let one = 0x80u8 >> (self.at % 8);
            let to = &mut self.data[self.at / 8];
            *to = if own >> bit & 1 != 0 { *to | one } else { *to & !one };
            self.at += 1;
        }
    }

    /// Draws bits until they make sense to a reader, and goes on after what it has read.
    fn stage<T>(&mut self, read: impl Fn(&mut Bits<'_>) -> Option<T>) -> T {
        loop {
            self.draw();
            let mut bits = Bits::new(&self.data);
            bits.pass(self.at);
            // (The end has to have room.)
            if let Some(own) = read(&mut bits).filter(|_| bits.place() + 16 < self.data.len() * 8) {
                self.at = bits.place();
                return own;
            }
        }
    }

    /// A frame of so many channels.
    fn frame(&mut self, size: usize, channels: usize) -> Vec<u8> {
        self.data = vec![0; size];
        self.at = 0;
        self.put(0, 1);
        for (number, own) in UNITS_OF[channels].iter().enumerate() {
            let most = self.bands[number];
            self.put(u16::try_from(*own).unwrap() - 1, 2);
            let room = self.at + (size * 8 - self.at) / 2;
            let lines = self.stage(|bits| {
                let mut lines = [[0f32; SAMPLES]; 2];
                let own = Lines::read(bits, *own, &mut lines)?;
                // (Who takes all there is leaves nothing for the channels after.)
                let is_good = read::bands(own.units) <= most;
                (is_good && (channels < 3 || bits.place() < room)).then_some(own)
            });
            let (bands, used) = (read::bands(lines.units), read::bands(lines.used));
            self.bands[number] = bands;
            self.stage(|bits| {
                // (Which sides are swapped and which are turned; and which slopes each channel has.)
                let all = [used, used, bands, bands];
                for bands in if *own > 1 { &all[..] } else { &all[3..] } {
                    read::flags(bits, *bands);
                }
                Some(())
            });
            let first = self.stage(|bits| gains::read(bits, None));
            if *own > 1 {
                self.stage(|bits| gains::read(bits, Some(&first)));
            }
            self.stage(|bits| Tones::read(bits, *own));
            self.put(0, 1);
        }
        self.put(END, 2);
        std::mem::take(&mut self.data)
    }
}

/// How many files were made.
static FILES: AtomicU32 = AtomicU32::new(0);

/// What `FFmpeg` hears.
fn heard(all: &[u8], size: usize, channels: usize) -> (Vec<f32>, String) {
    let mut file = b"EA3\x01\0\x60\xFF\xFF".to_vec();
    file.resize(32, 0);
    // (`ATRAC3plus`, 44,100 samples a second, so many channels, and eight bytes so often.)
    let number = [0, 1, 2, 3, 4, 0, 5, 6, 7][channels];
    let told = 1u32 << 24 | 1 << 13 | number << 10 | u32::try_from(size / 8 - 1).unwrap();
    file.extend(told.to_be_bytes());
    file.resize(96, 0);
    file.extend(all);
    // (No two tests have the same file.)
    let number = FILES.fetch_add(1, Ordering::Relaxed);
    let name = format!("atrac-{}-{number}.oma", std::process::id());
    let path = std::env::temp_dir().join(name);
    std::fs::write(&path, file).unwrap();
    let to = ["-f", "f32le", "-"];
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(&path)
        .args(to)
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let all = ended.stdout.as_chunks::<4>().0.iter();
    (
        all.map(|own| f32::from_le_bytes(*own)).collect(),
        String::from_utf8_lossy(&ended.stderr).into(),
    )
}

fn same(seed: u64, size: usize, channels: usize, count: usize) {
    let mut lot = Lot { own: seed, data: Vec::new(), at: 0, bands: [BANDS; 5] };
    let all: Vec<u8> = (0..count).flat_map(|_| lot.frame(size, channels)).collect();
    let format = Format { codec: PLUS, channels, size, setup: &[] };
    let mut decoder = Decoder::new(&format).unwrap();
    let own = decoder.frame(&all).unwrap();
    assert!(!own.is_damaged);
    // (What it says is not always that it has refused a frame. If it has, sound is missing.)
    let (judge, said) = heard(&all, size, channels);
    assert_eq!(own.samples.len(), judge.len(), "{said}");
    let long = SAMPLES * channels;
    for (channel, frame) in (0..count).flat_map(|own| (0..channels).map(move |to| (to, own))) {
        let part = |all: &[f32]| -> Vec<f32> {
            all[frame * long..][..long].iter().skip(channel).step_by(channels).copied().collect()
        };
        let (own, judge) = (part(own.samples), part(&judge));
        let power = |own: f32| f64::from(own) * f64::from(own);
        let loud: f64 = judge.iter().map(|own| power(*own)).sum();
        let off: f64 = own.iter().zip(&judge).map(|(a, b)| power(a - b)).sum();
        assert!(off <= loud * 1e-9 + 1e-12, "frame {frame} channel {channel}: {off:e} of {loud:e}");
    }
}

#[test]
fn frames_by_lot_sound_as_they_should() {
    for seed in 0..30 {
        same(seed, 4096, 1, 5);
        same(seed + 1000, 4096, 2, 5);
    }
}

#[test]
fn many_channels_are_where_they_should_be() {
    for channels in [3, 4, 6, 7, 8] {
        same(3, 8192, channels, 2);
    }
}

#[test]
fn who_begins_later_hears_the_same() {
    const SIZE: usize = 2048;
    let format = Format { codec: PLUS, channels: 2, size: SIZE, setup: &[] };
    for seed in 0..60 {
        let mut lot = Lot { own: seed, data: Vec::new(), at: 0, bands: [BANDS; 5] };
        let mut all: Vec<u8> = (0..6).flat_map(|_| lot.frame(SIZE, 2)).collect();
        let mut decoder = Decoder::new(&format).unwrap();
        let whole = decoder.frame(&all).unwrap().samples.to_vec();
        let last = 5 * SAMPLES * 2;
        decoder.reset();
        let later = decoder.frame(&all[(5 - Decoder::LEAD) * SIZE..]).unwrap().samples;
        assert_eq!(whole[last..], later[Decoder::LEAD * SAMPLES * 2..], "{seed}");
        // A frame that begins as none does is silent; what comes before it is not harmed, and what comes later is whole again.
        all[SIZE] |= 0x80;
        decoder.reset();
        let hurt = decoder.frame(&all).unwrap();
        assert!(hurt.is_damaged && hurt.samples.len() == whole.len());
        assert_eq!(hurt.samples[..SAMPLES * 2], whole[..SAMPLES * 2]);
        assert_eq!(hurt.samples[last..], whole[last..], "{seed}");
    }
}
