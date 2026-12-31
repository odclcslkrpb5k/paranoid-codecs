//! Sound of the second format, on packets by lot, against what `FFmpeg` hears in them.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made sound and a program known to be good, where a failure is a test failure"
)]

use paranoid_qdm::{Decoder, Error, Head, SECOND};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// Numbers by lot.
struct Lot(u32);

impl Lot {
    /// Below a number.
    fn below(&mut self, most: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) % most
    }

    fn byte(&mut self) -> u8 {
        u8::try_from(self.below(256)).unwrap()
    }
}

/// Bits, of which the first is the lowest of its byte.
fn bytes(bits: &str) -> Vec<u8> {
    let bits: Vec<u8> = bits.bytes().map(|own| own - b'0').collect();
    bits.chunks(8).map(|own| own.iter().rev().fold(0, |all, own| all << 1 | own)).collect()
}

/// The codes of an entry's levels 9 to 17.
const FIRST: [&str; 9] = ["1000", "0100", "0000", "110", "111", "101", "011", "0001", "1001"];

/// An entry that is as loud all the time.
fn entry(lot: &mut Lot) -> String {
    let own = FIRST[usize::try_from(lot.below(9)).unwrap()];
    // (Seven times "one further, and no louder".)
    format!("{own}{}", "0001".repeat(7))
}

/// What a film says of such sound.
#[derive(Clone, Copy, Debug)]
struct Kind {
    channels: u32,
    lines: u32,
    bits: u32,
    size: u32,
}

/// The size of packets here, unless it is said.
const SIZE: u32 = 1200;

impl Kind {
    const fn new(channels: u32, lines: u32, bits: u32) -> Self {
        Self { channels, lines, bits, size: SIZE }
    }

    /// What a film has in its box `QDCA`.
    fn inside(&self) -> Vec<u8> {
        let all = [1, self.channels, 44100, self.bits, self.lines * 16, self.lines, self.size];
        all.iter().flat_map(|own| own.to_be_bytes()).collect()
    }

    fn decoder(&self) -> Decoder {
        Decoder::new(SECOND, &self.inside()).unwrap()
    }

    /// A packet of the kind without a sum, or of the one with it.
    fn packet(&self, parts: &[(u8, Vec<u8>)], has_sum: bool) -> Vec<u8> {
        let mut own = vec![if has_sum { 0x82 } else { 0x83 }, 0, 0];
        own.extend([0; 2].iter().filter(|_| has_sum));
        for (kind, data) in parts {
            let [high, low] = u16::try_from(data.len()).unwrap().to_be_bytes();
            if high == 0 {
                own.extend([*kind, low]);
            } else {
                own.extend([kind | 0x80, high, low]);
            }
            own.extend(data);
        }
        // (A part of kind 0 is the end.)
        own.extend([0; 2]);
        assert!(own.len() <= usize::try_from(self.size).unwrap(), "{} bytes", own.len());
        let [high, low] = u16::try_from(own.len() - 3).unwrap().to_be_bytes();
        own.splice(1..3, [high, low]);
        own.resize(usize::try_from(self.size).unwrap(), 0);
        if has_sum {
            // The two are in the sum themselves: 257 a + 2 b = a + b + all others.
            let sum = own.iter().fold(0u32, |sum, own| sum + u32::from(*own));
            let (a, b) = (0..256u32)
                .flat_map(|a| (0..256u32).map(move |b| (a, b)))
                .find(|(a, b)| (256 * a + b) % 65536 == sum % 65536)
                .unwrap();
            own[3] = u8::try_from(a).unwrap();
            own[4] = u8::try_from(b).unwrap();
        }
        own
    }
}

/// How many files were made.
static FILES: AtomicU32 = AtomicU32::new(0);

/// What `FFmpeg` hears in packets.
fn heard(kind: &Kind, packets: &[Vec<u8>]) -> Vec<i16> {
    let long = |own: usize| u64::try_from(own).unwrap().to_be_bytes();
    let mut file = b"caff\0\x01\0\0desc".to_vec();
    file.extend(long(32));
    file.extend(44100f64.to_be_bytes());
    file.extend(b"QDM2");
    let all = [0, kind.size, kind.lines * 16, kind.channels, 0];
    file.extend(all.iter().flat_map(|own| own.to_be_bytes()));
    let setup =
        [&b"\0\0\0\x0CfrmaQDM2\0\0\0\x24QDCA"[..], &kind.inside(), b"\0\0\0\x08QDCP"].concat();
    file.extend([&b"kuki"[..], &long(setup.len()), &setup].concat());
    let packets = packets.concat();
    file.extend([&b"data"[..], &long(packets.len() + 4), &[0; 4], &packets].concat());
    // (No two tests have the same file.)
    let number = FILES.fetch_add(1, Ordering::Relaxed);
    let path = format!("{}/qdm-{}-{number}.caf", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    std::fs::write(&path, file).unwrap();
    let args = ["-loglevel", "error", "-nostdin", "-i", &path, "-f", "s16le", "-"];
    let ended = Command::new("ffmpeg").args(args).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    let told = String::from_utf8_lossy(&ended.stderr);
    // (It says the first of bands that both channels share before any kinds are known, and makes noise; and the second where the code that says that there are
    // no more tones is not whole, as in real films.)
    let is_known = |own: &str| {
        let known = [
            "coding method invalid",
            "overread in qdm2_fft_decode_tones()",
            "Last message repeated",
        ];
        known.iter().any(|known| own.contains(known))
    };
    assert!(told.lines().all(|own| own.trim().is_empty() || is_known(own)), "{kind:?}: {told}");
    ended.stdout.as_chunks::<2>().0.iter().map(|own| i16::from_le_bytes(*own)).collect()
}

/// How far a sample is from one of 16 bits, which was cut towards 0. (So half of one is the most that can be asked for.)
fn off(own: f32, theirs: i16) -> f32 {
    (own * 32768.0 - f32::from(theirs) - 0.5 * f32::from(theirs.signum())).abs()
}

/// Holds our sound of packets against that of `FFmpeg`, and returns how loud it is.
fn compare(kind: &Kind, packets: &[Vec<u8>]) -> f32 {
    /// Steps of 16 bits. (Where it is loud, `FFmpeg` cuts twice, and all is a little less exact.)
    const MOST: f32 = 4.0;
    let theirs = heard(kind, packets);
    let mut decoder = kind.decoder();
    let own = decoder.frame(&packets.concat()).unwrap();
    assert!(!own.is_damaged);
    assert_eq!(own.samples.len(), theirs.len());
    for ((own, theirs), at) in own.samples.iter().zip(&theirs).zip(0..) {
        assert!(off(*own, *theirs) < MOST, "{kind:?}: {at} is {} not {theirs}", own * 32768.0);
    }
    theirs.iter().fold(0.0, |most, own| f32::from(*own).abs().max(most))
}

/// Makes a part as long as wanted, or nearly, that is not damaged. Few bytes by lot are valid, so it grows by some at a time.
fn grown(
    lot: &mut Lot,
    decoder: &Decoder,
    long: usize,
    packet: &dyn Fn(&[u8]) -> Vec<u8>,
    first: &[u8],
) -> Vec<u8> {
    let mut own = first.to_vec();
    let mut tries = 0;
    while own.len() < long && tries < 80 {
        let before = own.len();
        for _ in 0..=lot.below(3) {
            own.push(lot.byte());
        }
        if decoder.clone().frame(&packet(&own)).unwrap().is_damaged {
            own.truncate(before);
            tries += 1;
        } else {
            tries = 0;
        }
    }
    own
}

/// The six levels of a part of kind 13, as bits.
fn levels(lot: &mut Lot) -> String {
    let own = (0..6).map(|_| 9 + lot.below(9));
    own.flat_map(|own| (0..6).map(move |bit| if own >> bit & 1 == 1 { '1' } else { '0' })).collect()
}

/// Packets with nothing but tones.
fn with_tones(lot: &mut Lot, kind: &Kind, count: usize) -> Vec<Vec<u8>> {
    let mut decoder = kind.decoder();
    let longest = 23 - (2 - u8::try_from(kind.lines.ilog2() - 6).unwrap());
    let mut all = Vec::new();
    for number in 0..count {
        // (Without levels they are those of the last packet, and all a little less.)
        let mut parts = Vec::new();
        if number % 6 != 5 {
            parts.push((13, bytes(&levels(lot))));
        }
        // The levels of the second packet are told by a code: 0, 18, 1, 5, 17, 6.
        if number == 1 {
            parts.push((14, bytes("100001001001110010111001001001100011")));
        }
        let plain = u8::from(lot.below(2) == 0) * 16;
        let own: Vec<u8> = match number % 4 {
            // All lengths in one part; and in another, that has levels of its own.
            2 => vec![31],
            3 => vec![46],
            _ => (0..4).map(|less| longest - less + plain).collect(),
        };
        for own in own {
            let first = if own == 46 { bytes(&(levels(lot) + "0000")) } else { Vec::new() };
            let long = usize::try_from(lot.below(40)).unwrap() + first.len();
            let with = |data: &[u8]| {
                kind.packet(&[&parts[..], &[(own, data.to_vec())]].concat(), number % 2 == 0)
            };
            let data = grown(lot, &decoder, long, &with, &first);
            // (Few bytes may be no whole tone.)
            if !decoder.clone().frame(&with(&data)).unwrap().is_damaged {
                parts.push((own, data));
            }
        }
        let own = kind.packet(&parts, number % 2 == 0);
        assert!(!decoder.frame(&own).unwrap().is_damaged);
        all.push(own);
    }
    all
}

#[test]
fn tones_are_those_that_ffmpeg_hears() {
    let mut lot = Lot(1);
    for channels in [1, 2] {
        for lines in [64, 128, 256] {
            for _ in 0..4 {
                let kind = Kind::new(channels, lines, 32000);
                let packets = with_tones(&mut lot, &kind, 8);
                assert!(compare(&kind, &packets) > 1000.0);
            }
        }
    }
}

/// A packet's parts for bands: the entries, all that is finer, and lines as long as wanted.
fn with_bands(lot: &mut Lot, kind: &Kind, count: usize, most: u32) -> Vec<Vec<u8>> {
    let mut decoder = kind.decoder();
    let mut all = Vec::new();
    for number in 0..count {
        let entries: String = (0..9 * kind.channels).map(|_| entry(lot)).collect();
        let mut finer: String = (0..kind.channels).map(|_| entry(lot)).collect();
        for _ in 0..lot.below(500) {
            finer.push(if lot.below(2) == 0 { '0' } else { '1' });
        }
        let mut parts = vec![(9, bytes(&entries)), (10, bytes(&finer))];
        // (The first packet has too low a number for kinds to be known: it is all noise.)
        let first = [if number == 0 { 3 } else { 255 }, 0, 0, 0];
        for own in [11, 12] {
            let first = if own == 11 { &first[..] } else { &[] };
            let long = usize::try_from(4 + lot.below(most)).unwrap();
            let with =
                |data: &[u8]| kind.packet(&[&parts[..], &[(own, data.to_vec())]].concat(), false);
            let data = grown(lot, &decoder, long, &with, first);
            parts.push((own, data));
        }
        // (The last number of the third part ends in what follows it, which was not there yet.)
        if decoder.clone().frame(&kind.packet(&parts, false)).unwrap().is_damaged {
            parts.truncate(2);
        }
        // Without the finer ones, or without any, it is all noise too.
        parts.truncate(match number % 4 {
            3 => 0,
            2 => 1,
            _ => 4,
        });
        let own = kind.packet(&parts, false);
        assert!(!decoder.frame(&own).unwrap().is_damaged);
        all.push(own);
    }
    all
}

/// Holds bands of kinds of sound against `FFmpeg`'s: channels, lines and bits a second.
fn compare_bands(seed: u32, all: &[(u32, u32, u32)]) {
    let mut lot = Lot(seed);
    for (channels, lines, bits) in all {
        let kind = Kind::new(*channels, *lines, *bits);
        let packets = with_bands(&mut lot, &kind, 5, 400);
        assert!(compare(&kind, &packets) > 100.0);
    }
}

/// All ways to choose tables by bits a second, on both sides of where they change.
#[test]
fn bands_of_one_channel_are_those_that_ffmpeg_hears() {
    let all = [
        (1, 256, 8000),
        (1, 256, 8001),
        (1, 256, 15_999),
        (1, 256, 16_000),
        (1, 256, 80_000),
        (1, 256, 80_001),
        (1, 256, 115_200),
        (1, 256, 115_201),
        (1, 256, 140_800),
        (1, 256, 140_801),
        (1, 256, 179_200),
        (1, 256, 179_201),
    ];
    compare_bands(6, &all);
}

#[test]
fn bands_of_two_channels_are_those_that_ffmpeg_hears() {
    let all = [
        (2, 256, 100_000),
        (2, 256, 100_001),
        (2, 256, 176_001),
        (2, 256, 224_001),
        (2, 128, 72_000),
        (2, 128, 72_001),
        (2, 64, 48_000),
        (2, 64, 48_001),
    ];
    compare_bands(2, &all);
}

#[test]
fn fewer_bands_are_those_that_ffmpeg_hears() {
    let all = [
        (1, 128, 8000),
        (1, 128, 12_000),
        (1, 128, 56_001),
        (1, 64, 8000),
        (1, 64, 12_000),
        (1, 64, 40_001),
    ];
    compare_bands(7, &all);
}

#[test]
fn who_begins_later_hears_the_same() {
    let mut lot = Lot(3);
    let kind = Kind::new(2, 256, 64000);
    let packets = with_tones(&mut lot, &kind, 12);
    let mut whole = kind.decoder();
    let all: Vec<Vec<f32>> =
        packets.iter().map(|own| whole.frame(own).unwrap().samples.to_vec()).collect();
    let mut decoder = kind.decoder();
    for from in [7, 0, 4] {
        decoder.reset();
        for number in from..packets.len() {
            let own = decoder.frame(&packets[number]).unwrap();
            if number >= from + Decoder::LEAD || from == 0 {
                assert!(own.samples == all[number], "{number} from {from}");
            }
        }
    }
    // (Fewer are not enough.)
    let is_other = |from: usize| {
        decoder.reset();
        let last = from + Decoder::LEAD - 1;
        let own = decoder.frame(&packets[from..=last].concat()).unwrap().samples;
        !own.ends_with(&all[last])
    };
    assert!((1..9).any(is_other));
}

#[test]
fn what_is_damaged_is_told_and_lasts_as_long() {
    let mut lot = Lot(4);
    let kind = Kind::new(1, 128, 24000);
    let packets = with_tones(&mut lot, &kind, 5);
    let long = 128 * 16;
    let mut decoder = kind.decoder();
    let own = decoder.frame(&packets.concat()).unwrap();
    assert_eq!((own.is_damaged, own.samples.len()), (false, long * 5));
    // One that has a sum of its bytes, with one of them changed; that is silent, but for what sounded on.
    let mut broken = packets[2].clone();
    broken[40] ^= 1;
    for own in [&broken[..], &[], &packets[0][..700], &[0x84; 1200], &[0; 1200]] {
        decoder.reset();
        let count = own.len().div_ceil(1200);
        let own = decoder.frame(own).unwrap();
        assert_eq!((own.is_damaged, own.samples.len()), (count > 0, long * count));
        assert!(own.samples.iter().all(|own| *own == 0.0));
    }
    // Parts that end too early, of entries and in the middle of a tone.
    for (part, data) in [(9, vec![0x33]), (22, vec![0x66])] {
        decoder.reset();
        assert!(decoder.frame(&kind.packet(&[(part, data)], false)).unwrap().is_damaged, "{part}");
    }
}

#[test]
fn any_bytes_are_some_sound() {
    let mut lot = Lot(5);
    for number in 0..300u32 {
        let kind = Kind::new(1 + number % 2, 64 << (number % 3), 8000 << (number % 6));
        let mut decoder = kind.decoder();
        for _ in 0..4 {
            let part = |lot: &mut Lot, kind: u8| {
                let long = lot.below(200);
                (kind, (0..long).map(|_| lot.byte()).collect())
            };
            let some = [9, 10, 11, 12, 13, 14, 22, 21, 36, 31, 46];
            let mut parts: Vec<(u8, Vec<u8>)> = Vec::new();
            for own in some {
                if lot.below(4) > 0 && parts.len() < 5 {
                    parts.push(part(&mut lot, own));
                }
            }
            let own = decoder.frame(&kind.packet(&parts, false)).unwrap();
            assert_eq!(
                own.samples.len(),
                usize::try_from(kind.lines * 16 * kind.channels).unwrap()
            );
            assert!(own.samples.iter().all(|own| (-1.0..=1.0).contains(own)));
        }
    }
}

#[test]
fn what_a_film_says_is_read() {
    let kind = Kind::new(2, 256, 64000);
    let own = Head::of(&kind.inside()).unwrap();
    assert_eq!((own.channels, own.rate, own.bits), (2, 44100, 64000));
    assert_eq!((own.samples, own.size), (4096, 1200));
    // It may be anywhere in what is around it.
    let around = [&b"\0\0\0\x0CfrmaQDM2\0\0\0\x24QDCA"[..], &kind.inside(), b"\0\0\0\0"].concat();
    assert_eq!(Head::of(&around), Some(own));
    assert_eq!(kind.decoder().head(), &own);
    for wrong in [
        Kind { channels: 0, ..kind },
        Kind { channels: 3, ..kind },
        Kind { lines: 512, ..kind },
        Kind { lines: 100, ..kind },
        Kind { size: 31, ..kind },
        Kind { size: 65537, ..kind },
    ] {
        assert_eq!(Head::of(&wrong.inside()), None, "{wrong:?}");
        assert_eq!(Decoder::new(SECOND, &wrong.inside()).unwrap_err(), Error::Unknown);
    }
    // Samples that are not 16 times the lines; what is cut; and another codec.
    let mut own = kind.inside();
    own[18] = 8;
    assert_eq!(Head::of(&own), None);
    assert_eq!(Head::of(&kind.inside()[..27]), None);
    assert_eq!(Decoder::new(*b"QDMC", &kind.inside()).unwrap_err(), Error::Unknown);
}
