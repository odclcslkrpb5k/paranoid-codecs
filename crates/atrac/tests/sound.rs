//! Sound of ATRAC, on frames by lot, against what `FFmpeg` hears in them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made sound and a program known to be good, where a failure is a test failure"
)]

use paranoid_atrac::{Decoder, Error, Format, ONE, REAL, THREE};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// Numbers by lot, and the bits they are put in.
struct Lot {
    own: u32,
    bits: Vec<bool>,
}

impl Lot {
    fn new(seed: u32) -> Self {
        Self { own: seed, bits: Vec::new() }
    }

    /// Below a number.
    fn below(&mut self, most: u32) -> u32 {
        self.own = self.own.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.own >> 8) % most
    }

    fn put(&mut self, bits: u32, own: u32) {
        self.bits.extend((0..bits).rev().map(|at| own >> at & 1 != 0));
    }

    fn any(&mut self, bits: u32) {
        for _ in 0..bits {
            let own = self.below(2);
            self.put(1, own);
        }
    }

    /// All bits as so many bytes.
    fn done(&mut self, size: usize) -> Vec<u8> {
        assert!(self.bits.len() <= size * 8);
        self.bits.resize(size * 8, false);
        let bits = std::mem::take(&mut self.bits);
        bits.as_chunks::<8>()
            .0
            .iter()
            .map(|own| own.iter().fold(0, |all, own| all << 1 | u8::from(*own)))
            .collect()
    }
}

/// One of a list, by its number.
fn nth(all: &[u32], number: u32) -> u32 {
    all[usize::try_from(number).unwrap()]
}

/// How many files were made.
static FILES: AtomicU32 = AtomicU32::new(0);

/// What `FFmpeg` hears in a file.
fn heard(file: &[u8], name: &str) -> Vec<f32> {
    // (No two tests have the same file.)
    let number = FILES.fetch_add(1, Ordering::Relaxed);
    let own = std::process::id();
    let path = format!("{}/atrac-{own}-{number}-{name}", env!("CARGO_TARGET_TMPDIR"));
    std::fs::write(&path, file).unwrap();
    let kind = if name.ends_with("aea") { "aea" } else { "wav" };
    let args = [
        "-hide_banner",
        "-loglevel",
        "error",
        "-nostdin",
        "-f",
        kind,
        "-i",
        &path,
        "-f",
        "f32le",
        "-",
    ];
    let ended = Command::new("ffmpeg").args(args).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(ended.stderr.is_empty(), "{name}: {}", String::from_utf8_lossy(&ended.stderr));
    ended.stdout.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}

fn ours(format: &Format<'_>, all: &[u8]) -> Vec<f32> {
    let mut decoder = Decoder::new(format).unwrap();
    let own = decoder.frame(all).unwrap();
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

/// Lines of each part of the first ATRAC.
fn parts() -> Vec<u32> {
    let low = [8, 4, 8, 6, 6, 6, 7, 9, 10].into_iter().flat_map(|own| [own; 4]);
    low.chain([12, 20].into_iter().flat_map(|own| [own; 8])).collect()
}

/// A channel's part of a frame of the first ATRAC.
fn one(lot: &mut Lot) -> Vec<u8> {
    for long in [2, 2, 3] {
        let own = if lot.below(2) == 0 { 0 } else { long };
        lot.put(2, own);
    }
    lot.put(2, 0);
    let number = lot.below(8);
    lot.put(3, number);
    lot.put(5, 0);
    let count = nth(&[20, 28, 32, 36, 40, 44, 48, 52], number);
    let mut left = 212 * 8 - 48 - count * 10;
    let mut all = 0;
    let parts = parts();
    for lines in parts.iter().take(usize::try_from(count).unwrap()) {
        let size = lot.below(16);
        let cost = if size == 0 { 0 } else { (size + 1) * lines };
        let size = if cost <= left { size } else { 0 };
        let cost = if size == 0 { 0 } else { cost };
        (left, all) = (left - cost, all + cost);
        lot.put(4, size);
    }
    for _ in 0..count {
        let own = 15 + lot.below(26);
        lot.put(6, own);
    }
    lot.any(all);
    lot.done(212)
}

#[test]
fn the_first_atrac_sounds_as_it_should() {
    let mut lot = Lot::new(1);
    let all: Vec<u8> = (0..2 * 300).flat_map(|_| one(&mut lot)).collect();
    let mut file = vec![0; 2048];
    (file[1], file[264]) = (8, 2);
    file.extend(&all);
    let format = Format { codec: ONE, channels: 2, size: 424, setup: &[] };
    let far = apart(&ours(&format, &all), &heard(&file, "one.aea"));
    assert!(far > 120.0, "{far}");
}

/// Bytes of a channel's part of the frames of ATRAC3 that are made here: five times as many as usual, so that all of them have room.
const SHARE: usize = 960;

/// What says in a WAV whether two channels are stored together.
fn setup(is_together: bool) -> [u8; 14] {
    let own = u8::from(is_together);
    [1, 0, 0, 16, 0, 0, own, 0, own, 0, 5, 0, 0, 0]
}

/// What follows the first bits of a channel's part.
fn three(lot: &mut Lot) {
    let bands = 1 + lot.below(4);
    lot.put(2, bands - 1);
    for _ in 0..bands {
        let count = lot.below(8);
        lot.put(3, count);
        let mut place = 0;
        for left in (0..count).rev() {
            // (Each after the one before it, with room for those that follow.)
            place += lot.below(32 - left - place);
            let level = lot.below(16);
            lot.put(4, level);
            lot.put(5, place);
            place += 1;
        }
    }
    let groups = lot.below(3);
    lot.put(5, groups);
    let way = nth(&[0, 1, 3], lot.below(3));
    if groups > 0 {
        lot.put(2, way);
    }
    for _ in 0..groups {
        let has: Vec<bool> = (0..bands).map(|_| lot.below(2) == 0).collect();
        for own in &has {
            lot.put(1, u32::from(*own));
        }
        let (wide, kind) = (lot.below(8), 2 + lot.below(6));
        lot.put(3, wide);
        lot.put(3, kind);
        // (Codes of 0 need 1 to 3 bits, plain numbers as many as they have: any bits are numbers.)
        let is_plain = if way == 3 { lot.below(2) } else { way };
        if way == 3 {
            lot.put(1, is_plain);
        }
        let bits = if is_plain == 1 { [0, 0, 3, 3, 4, 4, 5, 6] } else { [0, 0, 1, 1, 1, 2, 3, 3] };
        for _ in has.iter().filter(|own| **own).flat_map(|own| [own; 4]) {
            let count = lot.below(2);
            lot.put(3, count);
            for _ in 0..count {
                // (Not over the end, where numbers are left out.)
                let (level, at) = (15 + lot.below(20), lot.below(56));
                lot.put(6, level);
                lot.put(6, at);
                for _ in 0..=wide {
                    let own = if is_plain == 1 { lot.below(1 << nth(&bits, kind)) } else { 0 };
                    lot.put(nth(&bits, kind), own);
                }
            }
        }
    }
    // (`FFmpeg` 8.0.1 leaves out the last band where only its first block is told.)
    let last = loop {
        let own = lot.below(32);
        if ![0, 18, 26, 30].contains(&own) {
            break own;
        }
    };
    lot.put(5, last);
    lot.any(1);
    let mut left = 4800;
    let kinds: Vec<u32> = (0..=last)
        .map(|at| {
            let lines = [8, 16, 32, 32, 64, 128]
                [[8, 16, 24, 26, 30, 32].iter().position(|own| at < *own).unwrap()];
            let kind = lot.below(8);
            let cost = lines * nth(&[0, 3, 3, 4, 5, 6, 7, 8], kind);
            if cost > left {
                return 0;
            }
            left -= cost;
            kind
        })
        .collect();
    for own in &kinds {
        lot.put(3, *own);
    }
    for _ in kinds.iter().filter(|own| **own > 0) {
        let own = 15 + lot.below(20);
        lot.put(6, own);
    }
    lot.any(4800 - left);
}

/// Frames of two channels, stored apart or together, and what `FFmpeg` hears in them.
fn frames(is_together: bool, seed: u32) -> (Vec<u8>, Vec<f32>) {
    let mut lot = Lot::new(seed);
    let mut all = Vec::new();
    for at in 0..200 {
        for number in 0..2 {
            if is_together && number == 1 {
                // (Both sides as loud as they are; ways that stay for a while.)
                lot.put(4, 7);
                // (The third of the four is not known in any file, and `FFmpeg` 8.0.1 is silent on the way to it, but not there.)
                let ways = Lot::new(at / 3).below(81);
                for by in [27, 9, 3, 1] {
                    lot.put(2, nth(&[0, 1, 3], ways / by % 3));
                }
                lot.put(2, 3);
            } else {
                lot.put(6, 0x28);
            }
            three(&mut lot);
            let mut own = lot.done(SHARE);
            if is_together && number == 1 {
                own.reverse();
            }
            all.extend(own);
        }
    }
    let mut file =
        b"RIFF\0\0\0\0WAVEfmt \x20\0\0\0\x70\x02\x02\0\x44\xAC\0\0\0\0\0\0\x80\x07\0\0\x0E\0"
            .to_vec();
    file.extend(setup(is_together));
    file.extend(b"data");
    file.extend(u32::try_from(all.len()).unwrap().to_le_bytes());
    file.extend(&all);
    let heard = heard(&file, if is_together { "together.wav" } else { "apart.wav" });
    (all, heard)
}

fn format(setup: &[u8]) -> Format<'_> {
    Format { codec: THREE, channels: 2, size: 2 * SHARE, setup }
}

#[test]
fn atrac3_sounds_as_it_should() {
    for (is_together, seed) in [(false, 2), (true, 3)] {
        let (all, heard) = frames(is_together, seed);
        let far = apart(&ours(&format(&setup(is_together)), &all), &heard);
        assert!(far > 110.0, "{is_together}: {far}");
    }
}

/// How loud each side is comes two frames later. (`FFmpeg` 8.0.1 takes the wrong numbers where it changes, which later ones do not: so this goes by what
/// is meant.)
#[test]
fn sides_are_as_loud_as_they_are_told() {
    let made = |side: u32| {
        let mut all = Vec::new();
        let mut lot = Lot::new(4);
        for _ in 0..12 {
            // One block of the second band of the first channel, and nothing of the second one.
            for (bits, own) in [(6, 0x28), (2, 0), (3, 0), (5, 0), (5, 20), (1, 1)] {
                lot.put(bits, own);
            }
            lot.bits.extend([false; 63]);
            lot.bits.extend([true; 3]);
            lot.bits.truncate(22 + 63);
            let at = 22 + 19 * 3;
            for to in 22..22 + 63 {
                lot.bits[to] = (at..at + 3).contains(&to);
            }
            lot.put(6, 30);
            for _ in 0..32 {
                lot.put(6, 21);
            }
            all.extend(lot.done(SHARE));
            for (bits, own) in [
                (4, side),
                (8, 0b1010_1010),
                (2, 3),
                (2, 0),
                (3, 0),
                (5, 0),
                (5, 0),
                (1, 1),
                (3, 0),
            ] {
                lot.put(bits, own);
            }
            let mut own = lot.done(SHARE);
            own.reverse();
            all.extend(own);
        }
        let own = ours(&format(&setup(true)), &all);
        // (Once all is as it is told.)
        own.into_iter().skip(2 * 1024 * 6).collect::<Vec<_>>()
    };
    let loud = |own: &[f32], side: usize| {
        own.iter().skip(side).step_by(2).map(|own| own * own).sum::<f32>().sqrt()
    };
    let plain = made(7);
    assert!(loud(&plain, 0) > 0.1 && (loud(&plain, 0) - loud(&plain, 1)).abs() < 1e-4);
    // (3 of 7 for one side, and for the other so much that both have as much power as before; and the other way round.)
    let (one, other) = (3.0 / 7.0, (2.0f32 - 9.0 / 49.0).sqrt());
    for (side, wanted) in [(3, [one, other]), (8 + 3, [other, one])] {
        let own = made(side);
        for (number, by) in wanted.into_iter().enumerate() {
            let own = loud(&own, number) / loud(&plain, number);
            assert!((own - by).abs() < 1e-3, "{side}: {own}, not {by}");
        }
    }
}

#[test]
fn packets_can_be_cut_and_mixed() {
    let (all, _) = frames(true, 5);
    let setup_wave = setup(true);
    let whole = ours(&format(&setup_wave), &all);
    let mut decoder = Decoder::new(&format(&setup_wave)).unwrap();
    for _ in 0..2 {
        let mut parts = Vec::new();
        for own in all.chunks(2 * SHARE) {
            parts.extend_from_slice(decoder.frame(own).unwrap().samples);
        }
        assert_eq!(parts, whole);
        decoder.reset();
    }
    // The same in RealMedia, whose bytes are mixed with four others.
    let mixed: Vec<u8> =
        all.iter().zip([0x53, 0x7F, 0x61, 3].iter().cycle()).map(|(own, by)| own ^ by).collect();
    let real = [0, 0, 0, 4, 8, 0, 8, 0x8E, 0, 0x12];
    assert_eq!(ours(&Format { codec: REAL, ..format(&real) }, &mixed), whole);
    // Who begins later has all of it after two frames.
    let own = ours(&format(&setup_wave), &all[2 * SHARE * 50..]);
    let (skip, far) = (2 * 1024 * (Decoder::LEAD + 1), 2 * 1024 * 50);
    let far = apart(&own[skip..], &whole[far + skip..]);
    assert!(far > 100.0, "{far}");
}

#[test]
fn damage_is_silent_and_does_no_harm() {
    let (mut all, _) = frames(false, 6);
    let whole = ours(&format(&setup(false)), &all);
    // (No channel's part begins like this.)
    all[2 * SHARE * 9] = 0;
    let mut decoder = Decoder::new(&format(&setup(false))).unwrap();
    let mut own = Vec::new();
    for (part, number) in all.chunks(2 * SHARE).zip(0..) {
        let frame = decoder.frame(part).unwrap();
        assert_eq!(frame.is_damaged, number == 9);
        own.extend_from_slice(frame.samples);
    }
    let same =
        |from: usize, to: usize| own[from * 2048..to * 2048] == whole[from * 2048..to * 2048];
    assert!(same(0, 9) && !same(9, 10) && same(13, 200));
    let cut = decoder.frame(&all[..7]).unwrap();
    assert!(cut.is_damaged && cut.samples.len() == 2048);
}

#[test]
fn what_is_not_known_is_refused() {
    let setup = setup(true);
    let good = format(&setup);
    let refused = |own: Format<'_>| matches!(Decoder::new(&own), Err(Error::Unknown));
    assert!(!refused(good));
    assert!(refused(Format { codec: *b"what", ..good }));
    assert!(refused(Format { channels: 0, ..good }) && refused(Format { channels: 3, ..good }));
    assert!(refused(Format { size: 0, ..good }) && refused(Format { size: 9999, ..good }));
    assert!(refused(Format { setup: &[], ..good }) && refused(Format { codec: ONE, ..good }));
    assert!(refused(Format { channels: 10, ..good }));
}
