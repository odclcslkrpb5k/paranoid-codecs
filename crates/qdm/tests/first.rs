//! The first format against `FFmpeg`, which hears packets that were put together by lot from all that it knows.
#![expect(clippy::unwrap_used, reason = "a test fails so")]
#![expect(clippy::indexing_slicing, clippy::arithmetic_side_effects, reason = "a test fails so")]

use paranoid_qdm::{Decoder, FIRST_FORMAT};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// Numbers by lot, the same each time.
struct Lot(u64);

impl Lot {
    fn next(&mut self, below: usize) -> usize {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % below
    }

    fn bits(&mut self, count: usize) -> String {
        (0..count).map(|_| if self.next(2) == 1 { '1' } else { '0' }).collect()
    }

    fn one<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.next(all.len())]
    }
}

/// What a film says of its sound.
#[derive(Clone, Copy, Debug)]
struct Kind {
    channels: usize,
    rate: u32,
    bits: u32,
    samples: usize,
    size: usize,
    /// How many bands of noise there are then.
    bands: usize,
}

/// A step that is none, for all of a packet: with it a band is silent.
const SILENT: &str = "00 11111 00 11111 00 1100 00";
/// After this as many times as there are lengths of tones, a packet is over, whatever follows: the way is farther than any packet is long.
const END: &str = "0110001010110101111111111111";
/// Lengths, each with what stands for it: the short ones, those with more bits, and two that have no code of their own.
const LENGTHS: [(usize, &str); 14] = [
    (1, "0"),
    (2, "10"),
    (3, "1100"),
    (4, "1110"),
    (5, "11110"),
    (6, "11111"),
    (7, "1101010"),
    (8, "1101011"),
    (9, "11010010"),
    (11, "1101000000"),
    (13, "110100001000"),
    (15, "110100001001"),
    (3, "1101000011 100 01"),
    (7, "1101000011 010 101 0"),
];
/// Steps of loudness, seldom ones too, and three that have no code of their own.
const LOUDNESS: [(i32, &str); 28] = [
    (0, "00"),
    (1, "100"),
    (-1, "11"),
    (2, "101"),
    (-2, "011"),
    (3, "01001"),
    (-3, "01010"),
    (4, "010001"),
    (-4, "0101100"),
    (5, "0100000"),
    (-5, "010111110"),
    (6, "0101110"),
    (-6, "0101101011"),
    (7, "010000111"),
    (-7, "01011110000"),
    (8, "010111111"),
    (9, "010111101"),
    (10, "010110110"),
    (11, "010000101"),
    (12, "010000110"),
    (13, "010000100"),
    (14, "010110111"),
    (15, "010110100"),
    (16, "0101101010"),
    (18, "010111100010"),
    (3, "010111100011 010 101"),
    (-6, "010111100011 110 0011"),
    (-16, "010111100011 101 000001"),
];
/// Beginnings of the seldom codes of tones: places, their loudness, and what a second channel has.
const SELDOM: [&str; 12] = [
    "0110001",
    "00010111",
    "01100010101",
    "0110001010110100",
    "0110001010110101",
    "011000101011010101 110 0011",
    "10 0110001101111 001 10001",
    "10 011000",
    "10 0100001",
    "10 01 11 000 01111111",
    "10 11 000 010 1010",
    "10 01 0110001101111 001 01011",
];

/// A step of loudness that does not leave what a file has. (`FFmpeg` has it in a byte: what is far below silence is loud again there.)
fn step(lot: &mut Lot, level: &mut i32) -> &'static str {
    loop {
        let (more, word) = lot.one(&LOUDNESS);
        if (-10..=26).contains(&(*level + more)) {
            *level += more;
            return word;
        }
    }
}

impl Kind {
    fn setup(self) -> Vec<u8> {
        let numbers = [
            1,
            u32::try_from(self.channels).unwrap(),
            self.rate,
            self.bits,
            u32::try_from(self.samples).unwrap(),
            u32::try_from(self.samples / 32).unwrap(),
            u32::try_from(self.size).unwrap(),
        ];
        let mut own = b"\0\0\0\x0CfrmaQDMC\0\0\0\x24QDCA".to_vec();
        own.extend(numbers.iter().flat_map(|own| own.to_be_bytes()));
        // (`FFmpeg` wants something behind it.)
        own.extend([0; 16]);
        own
    }

    /// A packet of these bits, with the sum that it should have.
    fn packet(self, bits: &str) -> Vec<u8> {
        let bits: Vec<u8> = bits.bytes().filter(|own| *own != b' ').map(|own| own - b'0').collect();
        let mut own = b"QMC\x01\0\0".to_vec();
        own.extend(bits.chunks(8).map(|own| {
            own.iter().rev().fold(0, |all, own| all << 1 | own) << (8 - own.len())
                >> (8 - own.len())
        }));
        own.resize(self.size, 0);
        let sum = own[6..].iter().fold(226u16, |sum, own| sum.wrapping_add((*own).into()));
        own[4..6].copy_from_slice(&sum.to_le_bytes());
        own
    }

    /// Noise that changes by lot, with bits enough to say it all.
    fn noise(self, lot: &mut Lot) -> String {
        let mut own = String::new();
        for _ in 0..self.bands * self.channels {
            let (mut level, mut left) = (0, 15);
            own += step(lot, &mut level);
            while left > 0 {
                let (long, word) = lot.one(&LENGTHS);
                if long <= left {
                    left -= long;
                    own += word;
                    own += step(lot, &mut level);
                }
            }
        }
        own
    }

    fn decoder(self) -> Decoder {
        Decoder::new(FIRST_FORMAT, &self.setup()).unwrap()
    }
}

/// What `FFmpeg` hears in each packet: nothing where it refuses one.
fn heard(kind: Kind, packets: &[Vec<u8>]) -> Vec<Option<Vec<i16>>> {
    /// Tests run at the same time: each file has a number.
    static NUMBER: AtomicU32 = AtomicU32::new(0);
    let long = |own: usize| u64::try_from(own).unwrap().to_be_bytes();
    let mut file = b"caff\0\x01\0\0desc".to_vec();
    file.extend(long(32));
    file.extend(f64::from(kind.rate).to_be_bytes());
    file.extend(FIRST_FORMAT);
    for own in [0, kind.size, kind.samples, kind.channels, 0] {
        file.extend(u32::try_from(own).unwrap().to_be_bytes());
    }
    let setup = kind.setup();
    file.extend(b"kuki");
    file.extend(long(setup.len()));
    file.extend(setup);
    file.extend(b"data");
    file.extend(long(packets.len() * kind.size + 4));
    file.extend([0; 4]);
    file.extend(packets.iter().flatten());
    let number = NUMBER.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("qdm-first-{}-{number}.caf", std::process::id()));
    std::fs::write(&path, file).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-nostats", "-max_error_rate", "1", "-i"])
        .arg(&path)
        .args(["-af", "ashowinfo", "-f", "s16le", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    let mut sound = ended.stdout.as_chunks::<2>().0.chunks(kind.samples * kind.channels);
    let mut all = vec![None; packets.len()];
    let told = String::from_utf8_lossy(&ended.stderr);
    for own in told.lines().filter(|own| own.contains("ashowinfo")) {
        let Some((_, time)) = own.split_once(" pts:") else { continue };
        let time: usize = time.split(' ').next().unwrap().parse().unwrap();
        all[time / kind.samples] =
            Some(sound.next().unwrap().iter().map(|own| i16::from_le_bytes(*own)).collect());
    }
    assert!(sound.next().is_none(), "{told}");
    all
}

/// Holds our sound against `FFmpeg`'s, packet by packet: those that one refuses, both do. Returns how many were heard.
fn compare(kind: Kind, packets: &[Vec<u8>]) -> usize {
    let mut decoder = kind.decoder();
    let mut count = 0;
    for (number, (packet, theirs)) in packets.iter().zip(heard(kind, packets)).enumerate() {
        let ours = decoder.frame(packet).unwrap();
        assert_eq!(ours.samples.len(), kind.samples * kind.channels);
        assert_eq!(ours.is_damaged, theirs.is_none(), "{kind:?} {number}");
        let Some(theirs) = theirs else {
            assert!(ours.samples.iter().all(|own| own.to_bits() == 0));
            continue;
        };
        count += 1;
        for (ours, theirs) in ours.samples.iter().zip(theirs) {
            // (`FFmpeg` leaves out what is behind the point; and it rounds a little otherwise where a sound is very loud.)
            let apart = (ours * 32768.0 - f32::from(theirs)).abs();
            assert!(apart < 4.0, "{kind:?} {number}: {ours} {theirs}");
        }
    }
    count
}

/// The three sizes of packets, by how many samples a second there are.
const SIZES: [(u32, usize); 3] = [(44100, 8192), (22050, 4096), (11025, 2048)];

#[test]
fn tones_are_those_that_ffmpeg_hears() {
    let mut lot = Lot(1);
    for channels in [1, 2] {
        for (rate, samples) in SIZES {
            let kind = Kind { channels, rate, bits: 2000, samples, size: 200, bands: 4 };
            let packets: Vec<Vec<u8>> = (0..1500)
                .map(|number| {
                    let mut own = SILENT.repeat(kind.bands * channels);
                    for _ in 0..number % 4 {
                        own += lot.one(&["", "", "1", "0"]);
                        own += lot.one(&SELDOM);
                    }
                    let count = 5 + lot.next(40);
                    own += &lot.bits(count);
                    kind.packet(&(own + &END.repeat(6)))
                })
                .collect();
            let count = compare(kind, &packets);
            assert!(count > 50, "{kind:?}: {count}");
        }
    }
}

/// All five ways to share the spectrum among bands, on both sides of the bits a second where they change.
#[test]
fn noise_is_that_which_ffmpeg_hears() {
    let mut lot = Lot(2);
    let classes = [
        (1, 0, 0, 4),
        (1, 0, 4666, 4),
        (1, 0, 4667, 9),
        (1, 0, 13_999, 9),
        (1, 0, 14_000, 11),
        (1, 0, 23_333, 11),
        (1, 0, 23_334, 14),
        (1, 0, 32_666, 14),
        (1, 0, 32_667, 19),
        (1, 0, 200_000, 19),
        (2, 0, 6999, 4),
        (2, 0, 7000, 9),
        (2, 0, 20_999, 9),
        (2, 0, 21_000, 11),
        (2, 0, 35_000, 14),
        (2, 0, 49_000, 19),
        (1, 1, 3333, 4),
        (1, 1, 3334, 9),
        (2, 1, 14_999, 9),
        (2, 1, 15_000, 11),
        (1, 2, 7999, 9),
        (1, 2, 8000, 11),
        (2, 2, 40_000, 19),
    ];
    for (channels, size, bits, bands) in classes {
        let (rate, samples) = SIZES[size];
        let kind = Kind { channels, rate, bits, samples, size: 1400, bands };
        let packets: Vec<Vec<u8>> =
            (0..10).map(|_| kind.packet(&(kind.noise(&mut lot) + &END.repeat(5)))).collect();
        assert_eq!(compare(kind, &packets), packets.len(), "{kind:?}");
    }
}

/// Tones and noise, one packet after the other, some of them damaged: what goes on from one to the next stops there.
#[test]
fn packets_follow_each_other() {
    let mut lot = Lot(3);
    let kind =
        Kind { channels: 2, rate: 44100, bits: 24_000, samples: 8192, size: 1200, bands: 11 };
    let packets: Vec<Vec<u8>> = (0..150)
        .map(|number| {
            // (The first tone begins late, and goes on in the next packet.)
            let tones = "011000101111 0001010000 01 101 000 00 01";
            let mut own = kind.packet(&(kind.noise(&mut lot) + tones + &END.repeat(6)));
            if number % 5 == 4 {
                own[4] ^= 1;
            }
            own
        })
        .collect();
    assert!(compare(kind, &packets) >= 120);
}

#[test]
fn who_begins_later_hears_the_same_tones() {
    let kind = Kind { channels: 1, rate: 44100, bits: 2000, samples: 8192, size: 200, bands: 4 };
    let packets: Vec<Vec<u8>> = (0..12)
        .map(|_| {
            // (Late in the packet.)
            let tones = "011000101111 0001010000 000 010";
            kind.packet(&(SILENT.repeat(4) + tones + &END.repeat(6)))
        })
        .collect();
    let mut decoder = kind.decoder();
    let whole = decoder.frame(&packets.concat()).unwrap();
    assert!(!whole.is_damaged && whole.samples.iter().any(|own| own.abs() > 0.01));
    let whole = whole.samples.to_vec();
    decoder.reset();
    let from = 5;
    let own = decoder.frame(&packets[from..].concat()).unwrap().samples;
    let lead = Decoder::LEAD * kind.samples;
    assert_eq!(own[lead..], whole[from * kind.samples + lead..]);
    assert_ne!(own[..lead], whole[from * kind.samples..][..lead]);
}

#[test]
fn what_is_damaged_is_silent() {
    let kind = Kind { channels: 1, rate: 44100, bits: 2000, samples: 8192, size: 200, bands: 4 };
    let good = kind.packet(&(SILENT.repeat(4) + "10 000 010" + &END.repeat(6)));
    let mut decoder = kind.decoder();
    assert!(!decoder.frame(&good).unwrap().is_damaged);
    let mut name = good.clone();
    name[3] = 2;
    let mut sum = good.clone();
    sum[100] ^= 16;
    // A length past the packet's end, a place that is farther than all, and no end.
    let long = kind.packet(&("00 1101000010 11".to_string() + &SILENT.repeat(4) + &END.repeat(6)));
    let far = kind.packet(&(SILENT.repeat(4) + "011000101011010101 101 111111" + &END.repeat(6)));
    let endless = kind.packet(&(SILENT.repeat(4) + &"10 000 010".repeat(175)));
    for own in [&name, &sum, &long, &far, &endless, &good[..199].to_vec(), &vec![0; 200]] {
        decoder.frame(&good).unwrap();
        let own = decoder.frame(own).unwrap();
        assert!(own.is_damaged && own.samples.len() == 8192);
        assert!(own.samples.iter().all(|own| own.to_bits() == 0));
    }
    assert!(!decoder.frame(&good).unwrap().is_damaged);
    // Films that say what cannot be.
    for own in
        [Kind { rate: 22050, ..kind }, Kind { samples: 4096, ..kind }, Kind { channels: 3, ..kind }]
    {
        assert!(Decoder::new(FIRST_FORMAT, &own.setup()).is_err(), "{own:?}");
    }
    assert!(Decoder::new(*b"QDM2", &kind.setup()).is_err());
}
