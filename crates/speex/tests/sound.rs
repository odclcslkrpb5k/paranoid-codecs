//! Streams that libspeex wrote, and streams by lot of all kinds of frames: the sound of both is that of libspeex, as `FFmpeg` has it. And what is
//! missing, damaged or begun in the midst.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::disallowed_methods,
    reason = "a test: made streams, where a failure is a test failure"
)]

use paranoid_film::{Container, Limits, Reader};
use paranoid_speex::{Band, Decoder, Error, MOST};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

/// Bits of a frame of each kind after its first five: the sound up to 4000 Hz.
const NARROW: [usize; 9] = [0, 38, 114, 155, 215, 295, 359, 487, 74];
/// Where among them it is told how loud the frame is, by five.
const LOUD: [usize; 9] = [0, 29, 25, 18, 18, 30, 30, 30, 29];
/// Bits of the parts above that, after their first four.
const UPPER: [usize; 5] = [0, 32, 108, 188, 348];

fn ffmpeg(args: &str) -> Vec<u8> {
    let args = format!("-hide_banner -loglevel error -nostdin -y {args}");
    let made = Command::new("ffmpeg").args(args.split(' ')).output().unwrap();
    assert!(made.status.success(), "{:?}", made.stderr.escape_ascii());
    made.stdout
}

/// A file of this, and what `FFmpeg` hears of it.
fn heard(file: impl Fn(&str) -> Option<Vec<u8>>) -> (Vec<u8>, Vec<i16>) {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let turn = NEXT.fetch_add(1, Ordering::Relaxed);
    let path =
        std::env::temp_dir().join(format!("paranoid-speex-{}-{turn}.spx", std::process::id()));
    let shown = path.to_str().unwrap();
    if let Some(own) = file(shown) {
        std::fs::write(&path, own).unwrap();
    }
    let sound = ffmpeg(&format!("-c:a libspeex -i {shown} -f s16le -"));
    let file = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    (file, sound.as_chunks::<2>().0.iter().map(|own| i16::from_le_bytes(*own)).collect())
}

/// The first packet of a file, which says what it is, and those of its sound.
fn packets(file: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let mut reader = Reader::new(u64::try_from(file.len()).unwrap(), Limits::default());
    while let Some(own) = reader.wants() {
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        reader.give(&file[own]).unwrap();
    }
    let own = reader.film();
    assert_eq!((own.container(), own.tracks()[0].codec), (Some(Container::Ogg), *b"spex"));
    let packet = |number| {
        let place = own.sample(0, number).unwrap();
        let (at, size) = (usize::try_from(place.at).unwrap(), usize::try_from(place.size).unwrap());
        let mut to = Vec::new();
        own.unpack(0, number, &file[at..][..size], &mut to).unwrap();
        to
    };
    (own.tracks()[0].setup(*b"priv").unwrap().to_vec(), (0..own.count(0)).map(packet).collect())
}

/// Whole numbers of 16 bits.
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
fn round(own: &[f32]) -> Vec<i16> {
    own.iter().map(|own| (own * 32_768.0 + 0.5).floor().clamp(-32_768.0, 32_767.0) as i16).collect()
}

fn compare(name: &str, (file, theirs): &(Vec<u8>, Vec<i16>)) -> Vec<Vec<u8>> {
    let (head, packets) = packets(file);
    let mut decoder = Decoder::new(&head).unwrap();
    let mut own = Vec::new();
    for packet in &packets {
        let frame = decoder.frame(packet).unwrap();
        assert!(!frame.is_damaged, "{name}");
        own.extend(round(frame.samples));
    }
    // (`FFmpeg` may leave some of the last frame away, where the file says how long the sound is.)
    assert!(theirs.len() <= own.len() && theirs.len() + own.len() / 8 > own.len(), "{name}");
    // (For two ears it has whole numbers in between.)
    let most = if decoder.channels() == 2 { 2 } else { 1 };
    let far = own.iter().zip(theirs).position(|(own, theirs)| own.abs_diff(*theirs) > most);
    let near = far.map(|at| (&own[at - 8..at + 8], &theirs[at - 8..at + 8]));
    assert_eq!(far, None, "{name}: of {}: {near:?}", own.len());
    assert!(own.iter().any(|own| own.unsigned_abs() > 1000), "{name}");
    packets
}

#[test]
fn what_libspeex_writes() {
    let ways = (0..=10).map(|own| format!("-cbr_quality {own}")).chain([
        "-cbr_quality 4 -vad 1".to_owned(),
        "-cbr_quality 4 -vad 1 -dtx 1".to_owned(),
        "-cbr_quality 6 -frames_per_packet 4".to_owned(),
    ]);
    let ways: Vec<String> = ways.collect();
    let mut kinds = [[false; 9]; 3];
    for (band, rate) in [8000, 16_000, 32_000].into_iter().enumerate() {
        for (at, way) in ways.iter().enumerate() {
            let channels = 1 + at % 2;
            // (A voice and a noise that both come and go.)
            let sound = format!(
                "sine=f=170:d=2:r={rate},vibrato=f=5:d=.5,tremolo=f=.7:d=.99[a];\
                 anoisesrc=d=2:c=pink:a=.3:seed=7:r={rate},tremolo=f=.9:d=.99[b];[a][b]amix=2"
            );
            let args = format!("-f lavfi -i {sound} -ac {channels} -c:a libspeex {way}");
            let made = heard(|to| {
                ffmpeg(&format!("{args} {to}"));
                None
            });
            for packet in compare(&format!("{rate} {way}"), &made) {
                // (After what says where the voice comes from.)
                let mut first = [0; 4];
                first.iter_mut().zip(packet).for_each(|(to, own)| *to = own);
                let first = u32::from_be_bytes(first);
                let is_told = channels == 2 && first >> 23 == 0b0_1110_1001;
                let kind = first >> if is_told { 10 } else { 27 } & 15;
                kinds[band][usize::try_from(kind).unwrap()] = true;
            }
        }
    }
    assert!(kinds.concat().iter().all(|own| *own), "{kinds:?}");
}

/// Numbers by lot.
struct Lot(u64);

impl Lot {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 >> 24
    }

    fn below(&mut self, most: usize) -> usize {
        usize::try_from(self.next() % u64::try_from(most).unwrap()).unwrap()
    }

    /// So many bits.
    fn bits(&mut self, count: usize, to: &mut Vec<bool>) {
        for _ in 0..count {
            to.push(self.below(2) == 1);
        }
    }
}

fn put(own: usize, count: u32, to: &mut Vec<bool>) {
    to.extend((0..count).rev().map(|at| own >> at & 1 == 1));
}

/// A packet of frames by lot, with requests between them.
fn drawn(lot: &mut Lot, band: usize, frames: usize) -> Vec<u8> {
    let mut to = Vec::new();
    for _ in 0..frames {
        match lot.below(16) {
            0 => {
                // Where the voice comes from.
                put(0b0_1110_1001, 9, &mut to);
                lot.bits(8, &mut to);
            }
            1 => {
                let (asked, size) =
                    [(0, 1), (5, 4), (8, 8), (10, 16), (12, 32), (15, 64)][lot.below(6)];
                put(0b0_1110 << 4 | asked, 9, &mut to);
                lot.bits(size, &mut to);
            }
            2 => {
                let size = lot.below(16);
                put(0b0_1101 << 4 | size, 9, &mut to);
                lot.bits(5 + 8 * size, &mut to);
            }
            _ => {}
        }
        let kind = lot.below(NARROW.len());
        put(kind, 5, &mut to);
        let from = to.len();
        lot.bits(NARROW[kind], &mut to);
        if kind > 0 {
            // (Not so loud that whole numbers of 16 bits have no room for it.)
            let mut loud = Vec::new();
            put(lot.below(17), 5, &mut loud);
            to.splice(from + LOUD[kind]..from + LOUD[kind] + 5, loud);
        }
        if kind == 1 && lot.below(2) == 0 {
            // (Nobody speaks from here on.)
            to.truncate(to.len() - 4);
            put(15, 4, &mut to);
        }
        // (Above a part that has nothing there is nothing: libspeex 1.2.1 reads memory there that it never wrote. Later ones do not, and there the
        // sound was compared too.)
        let mut below = kind;
        for most in [UPPER.len(), 2].into_iter().take(band) {
            if lot.below(8) == 0 {
                break;
            }
            let kind = if below == 0 { 0 } else { lot.below(most) };
            below = kind;
            put(8 | kind, 4, &mut to);
            lot.bits(UPPER[kind], &mut to);
        }
    }
    // (What fills the last byte says that there is no more.)
    to.push(false);
    to.resize(to.len().next_multiple_of(8), true);
    to.chunks(8).map(|own| own.iter().fold(0, |sum, own| sum << 1 | u8::from(*own))).collect()
}

fn head(band: usize, channels: usize, frames: usize) -> Vec<u8> {
    let mut to = [&b"Speex   1.2"[..], &[0; 69]].concat();
    let numbers = [(28, 1), (32, 80), (36, 8000 << band), (40, band), (44, 4), (48, channels)];
    for (at, own) in numbers.into_iter().chain([(56, 160 << band), (64, frames)]) {
        to[at..at + 4].copy_from_slice(&u32::try_from(own).unwrap().to_le_bytes());
    }
    to
}

/// A page of an Ogg with one packet.
fn page(number: usize, count: usize, samples: usize, packet: &[u8]) -> Vec<u8> {
    let flags = if number == 0 { 2 } else { u8::from(number + 1 == count) << 2 };
    let mut to = [&b"OggS\0"[..], &[flags]].concat();
    to.extend(u64::try_from(samples).unwrap().to_le_bytes());
    to.extend([7, 0, 0, 0]);
    to.extend(u32::try_from(number).unwrap().to_le_bytes());
    to.extend([0; 4]);
    to.push(u8::try_from(packet.len() / 255 + 1).unwrap());
    to.extend(vec![255; packet.len() / 255]);
    to.push(u8::try_from(packet.len() % 255).unwrap());
    to.extend(packet);
    let sum = to.iter().fold(0u32, |sum, own| {
        let turn = |sum: u32, _| if sum >> 31 == 1 { sum << 1 ^ 0x04C1_1DB7 } else { sum << 1 };
        (0..8).fold(sum ^ u32::from(*own) << 24, turn)
    });
    to[22..26].copy_from_slice(&sum.to_le_bytes());
    to
}

fn ogg(band: usize, channels: usize, frames: usize, sound: &[Vec<u8>]) -> Vec<u8> {
    let count = sound.len() + 2;
    let each = (frames * 160) << band;
    let first = [head(band, channels, frames), vec![0; 8]];
    let all = first.iter().chain(sound).enumerate();
    let pages = all.map(|(at, own)| page(at, count, at.saturating_sub(1) * each, own));
    pages.collect::<Vec<_>>().concat()
}

#[test]
fn all_there_is_by_lot() {
    for seed in 1..=12u64 {
        let at = usize::try_from(seed).unwrap();
        let (band, channels, frames) = (at % 3, 1 + at / 3 % 2, 1 + at % 4);
        let mut lot = Lot(0x9E37_79B9_7F4A_7C15 ^ seed << 32);
        let sound: Vec<_> = (0..100).map(|_| drawn(&mut lot, band, frames)).collect();
        let made = heard(|_| Some(ogg(band, channels, frames, &sound)));
        assert!(compare(&format!("{seed}"), &made).eq(&sound));
    }
}

/// A number for a sound (FNV-1a).
fn sum(own: &[f32]) -> u64 {
    round(own).iter().flat_map(|own| own.to_le_bytes()).fold(0xCBF2_9CE4_8422_2325, |sum, own| {
        (sum ^ u64::from(own)).wrapping_mul(0x0100_0000_01B3)
    })
}

/// Some packets of a stream are missing: what is made up for them, and goes over into what comes after, is what libspeex makes up (`written` gives it
/// the same streams), of which these are the sums.
#[test]
fn what_is_missing() {
    const SUMS: [u64; 3] = [0x6D97_5700_D212_A180, 0x0BC2_8F1A_0D76_CC36, 0xF541_A273_D5D8_509E];
    for (band, wanted) in SUMS.into_iter().enumerate() {
        let mut decoder = Decoder::new(&head(band, 1, 1)).unwrap();
        let mut all = Vec::new();
        for packet in gaps(band) {
            let own = decoder.frame(&packet).unwrap();
            assert_eq!((own.is_damaged, own.samples.len()), (packet.is_empty(), 160 << band));
            all.extend_from_slice(own.samples);
        }
        assert_eq!(sum(&all), wanted, "{band}");
    }
}

/// Packets of one frame, of which some are missing: one at a time, and fifteen.
fn gaps(band: usize) -> Vec<Vec<u8>> {
    let mut lot = Lot(0x1234_5678_9ABC_DEF0);
    let is_there = |at: usize| at % 9 != 4 && !(60..75).contains(&at);
    let packets =
        (0..100).map(|at| if is_there(at) { drawn(&mut lot, band, 1) } else { Vec::new() });
    packets.collect()
}

/// Writes the streams of `what_is_missing` for a program that has libspeex: each packet with its length before it.
#[test]
#[ignore = "writes files, for a comparison by hand"]
fn written() {
    for band in 0..3 {
        let one =
            |own: &Vec<u8>| [&u32::try_from(own.len()).unwrap().to_le_bytes()[..], own].concat();
        let all: Vec<u8> = gaps(band).iter().flat_map(one).collect();
        std::fs::write(std::env::temp_dir().join(format!("gaps.{band}.pk")), all).unwrap();
    }
}

/// Noise too is the same again.
#[test]
fn a_decoder_that_is_reset_is_as_new() {
    for band in 0..3 {
        let mut decoder = Decoder::new(&head(band, 2, 1)).unwrap();
        let packets = gaps(band);
        let mut played = || {
            let all = packets.iter().map(|own| decoder.frame(own).unwrap().samples.to_vec());
            let all: Vec<Vec<f32>> = all.collect();
            decoder.reset();
            all
        };
        let first = played();
        assert!(first == played(), "{band}");
    }
}

/// A packet that is not whole is as long as it should be; and one that says that it ends has no more.
#[test]
fn what_is_cut_off() {
    let mut lot = Lot(99);
    let mut two = Decoder::new(&head(1, 1, 2)).unwrap();
    let mut plain = Decoder::plain(Band::Wide, false);
    for _ in 0..40 {
        let one = drawn(&mut lot, 1, 1);
        let own = two.frame(&one).unwrap();
        assert_eq!((own.samples.len(), own.is_damaged), (320, false));
        let own = plain.frame(&one).unwrap();
        assert_eq!((own.samples.len(), own.is_damaged), (320, false));
        let both = drawn(&mut lot, 1, 2);
        let own = plain.frame(&both).unwrap();
        assert_eq!((own.samples.len(), own.is_damaged), (640, false), "{both:x?}");
        let own = two.frame(&both[..both.len() / 3]).unwrap();
        assert_eq!(own.samples.len(), 640);
        assert!(own.is_damaged || both.len() < 40);
    }
    // A frame of nothing: what is after it says that there is no more, or it is cut off.
    for (last, long, is_damaged) in [(0b011, 320, false), (0b111, 640, true)] {
        let own = two.frame(&[last]).unwrap();
        assert_eq!((own.samples.len(), own.is_damaged), (long, is_damaged));
    }
    // Kinds that are not known: of the first part, and of the second.
    for bytes in [[0b0100_1000, 0], [0b0000_0111, 0b0100_0000]] {
        let own = two.frame(&bytes).unwrap();
        assert_eq!((own.samples.len(), own.is_damaged), (640, true));
    }
    let nothing = vec![0; MOST];
    assert_eq!(plain.frame(&nothing), Err(Error::TooLong));
    assert_eq!(plain.frame(&nothing[..10]).unwrap().samples.len(), 16 * 320);
}

#[test]
fn heads() {
    let good = head(2, 2, 3);
    let decoder = Decoder::new(&good).unwrap();
    assert_eq!((decoder.rate(), decoder.channels(), decoder.samples()), (32_000, 2, 640));
    for (at, own) in [(0, 0), (40, 3), (48, 0), (48, 3)] {
        let mut bad = good.clone();
        bad[at] = own;
        assert_eq!(Decoder::new(&bad).err(), Some(Error::Unknown), "{at} {own}");
    }
    assert_eq!(Decoder::new(&good[..79]).err(), Some(Error::Unknown));
    let mut long = good;
    long[65] = 2;
    assert_eq!(Decoder::new(&long).err(), Some(Error::TooLong));
}
