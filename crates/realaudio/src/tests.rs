//! Frames of Cook that are written here, by lot, against what `FFmpeg` hears in them, and what must hold whatever is in one.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    reason = "made sound and a program known to be good, where a failure is a test failure"
)]

use crate::cook_numbers::STEPS;
use crate::cook_pairs::{GROUPS, PAIRS_2, PAIRS_3, PAIRS_4, PAIRS_5, PAIRS_6};
use crate::{Decoder, FIRST, Format, Frame, SECOND, SIPRO};
use paranoid_film::{Limits, Reader};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How files number a frame of one channel, of two each on its own, of two together, and of several.
const ONE: u32 = 0x0100_0001;
/// Of two, each on its own.
const TWO: u32 = 0x0100_0002;
/// Of two together.
const JOINT: u32 = 0x0100_0003;
/// Of several, in parts.
const MANY: u32 = 0x0200_0000;

/// One of the parts of which sound is made.
#[derive(Clone, Copy)]
struct Part {
    version: u32,
    mask: u32,
    /// Bands of a channel, those of them that are not shared, and bits of a share.
    bands: usize,
    from: usize,
    share: usize,
}

/// Sound that is made here.
#[derive(Clone)]
struct Made {
    channels: usize,
    /// Samples of each channel in a frame.
    long: usize,
    parts: Vec<Part>,
}

impl Made {
    fn of(
        channels: usize,
        long: usize,
        version: u32,
        (bands, from, share): (usize, usize, usize),
    ) -> Self {
        Self { channels, long, parts: vec![Part { version, mask: 0, bands, from, share }] }
    }

    fn setup(&self) -> Vec<u8> {
        let mut own = Vec::new();
        for part in &self.parts {
            let of = match (part.version, part.mask.count_ones()) {
                (MANY, 1) => 1,
                (MANY, _) => 2,
                _ => self.channels,
            };
            own.extend(part.version.to_be_bytes());
            own.extend(((self.long * of) as u16).to_be_bytes());
            own.extend((part.bands as u16).to_be_bytes());
            own.extend([0; 4]);
            own.extend((part.from as u16).to_be_bytes());
            own.extend((part.share as u16).to_be_bytes());
            if part.version == MANY {
                own.extend(part.mask.to_be_bytes());
            }
        }
        own
    }
}

/// Numbers by lot, below what is asked.
struct Lot(u64);

impl Lot {
    fn below(&mut self, most: usize) -> usize {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % most
    }
}

/// Bits, the first of a byte being its highest.
#[derive(Default)]
struct Bits(Vec<bool>);

impl Bits {
    fn put(&mut self, own: usize, count: usize) {
        self.0.extend((0..count).rev().map(|bit| own >> bit & 1 == 1));
    }

    /// The code of a number, of codes that have these lengths.
    fn code(&mut self, lengths: &[u8], own: usize) {
        let long = lengths[own];
        let before = |(number, other): (usize, &u8)| {
            let is_before = *other > 0 && (*other, number) < (long, own);
            if is_before { 1usize << (16 - other) } else { 0 }
        };
        let start: usize = lengths.iter().enumerate().map(before).sum();
        self.put(start >> (16 - long), long.into());
    }

    /// As many bytes, changed as files have them.
    fn bytes(mut self, size: usize) -> Vec<u8> {
        self.0.resize(size * 8, false);
        let byte = |own: &[bool; 8]| own.iter().fold(0u8, |all, own| all << 1 | u8::from(*own));
        let veil = [0x37, 0xC5, 0x11, 0xF2].iter().cycle();
        self.0.as_chunks::<8>().0.iter().map(byte).zip(veil).map(|(own, veil)| own ^ veil).collect()
    }
}

/// What a channel is told, or two together, in so many bytes: all by lot, and as loud as `loud` more or less.
fn told(lot: &mut Lot, part: &Part, size: usize, loud: i32) -> Vec<u8> {
    let mut bits = Bits::default();
    let is_joint = part.version == JOINT || part.version == MANY && part.mask.count_ones() == 2;
    let changes = lot.below(4);
    bits.put((1 << (changes + 1)) - 2, changes + 1);
    for own in 0..changes {
        bits.put(own * 2 + lot.below(3), 3);
        let is_told = lot.below(4) > 0;
        bits.put(is_told.into(), 1);
        if is_told {
            bits.put(3 + lot.below(7), 4);
        }
    }
    if is_joint {
        let is_coded = lot.below(3) > 0;
        bits.put(is_coded.into(), 1);
        let codes: [&[u8]; 5] = [&PAIRS_2, &PAIRS_3, &PAIRS_4, &PAIRS_5, &PAIRS_6];
        if part.from < part.bands {
            for _ in GROUPS[part.from]..=GROUPS[part.bands - 1] {
                let own = lot.below((1 << part.share) - 1);
                if is_coded {
                    bits.code(codes[part.share - 2], own);
                } else {
                    bits.put(own, part.share);
                }
            }
        }
    }
    let mut last = loud;
    bits.put((loud + 6) as usize, 6);
    for band in 1..part.bands + if is_joint { part.from } else { 0 } {
        let next = loud + lot.below(4) as i32 - 1;
        let kind = if band >= part.from * 2 { band - part.from } else { (band / 2).max(1) };
        bits.code(&STEPS[kind.min(13) - 1], (next - last + 12) as usize);
        last = next;
    }
    bits.put(0, 5);
    while bits.0.len() < size * 8 {
        bits.put(lot.below(256), 8);
    }
    bits.bytes(size)
}

/// So many bytes a band, more or less, and so loud.
fn frame(lot: &mut Lot, made: &Made, bytes: usize, loud: i32) -> Vec<u8> {
    let (mut own, mut sizes) = (Vec::new(), Vec::new());
    for (number, part) in made.parts.iter().enumerate() {
        let bands = part.bands + if part.version == TWO { 0 } else { part.from };
        // (Of two that have half of the bits each, it can be half of a byte that one ends in.)
        let is_odd = part.version == TWO && bands % 2 == 1;
        let size = (bands * bytes).next_multiple_of(2);
        if number > 0 {
            sizes.push((size / 2) as u8);
        }
        own.extend(told(lot, part, size, loud));
        if part.version == TWO {
            own.extend(told(lot, part, size + usize::from(is_odd), loud));
        }
    }
    own.extend(sizes);
    own
}

fn chunk(name: [u8; 4], own: &[u8]) -> Vec<u8> {
    [&name[..], &(own.len() as u32 + 8).to_be_bytes(), own].concat()
}

/// The head of a track, in the later version or the one before it.
fn head(made: &Made, size: usize, is_fifth: bool) -> Vec<u8> {
    let setup = made.setup();
    let two = |own: usize| (own as u16).to_be_bytes().to_vec();
    let mut own = b".ra\xFD\0\x05\0\0.ra5\0\0\0\0\0\x05\0\0\0\0".to_vec();
    own.extend([vec![0; 18], two(1), two(size), two(size), vec![0; 2]].concat());
    if is_fifth {
        own.extend([0; 6]);
    } else {
        own[5] = 4;
    }
    own.extend([two(44_100), vec![0, 0], two(16), two(made.channels)].concat());
    own.extend(if is_fifth {
        &b"Int0cook\x01\x07\0\0"[..]
    } else {
        &b"\x04Int0\x04cook\x01\x07\0"[..]
    });
    own.extend((setup.len() as u32).to_be_bytes());
    own.extend(setup);
    own
}

/// A film of these frames, all of one size.
fn film(made: &Made, frames: &[Vec<u8>]) -> Vec<u8> {
    film_of(&head(made, frames[0].len(), true), frames)
}

fn film_of(own: &[u8], frames: &[Vec<u8>]) -> Vec<u8> {
    let size = frames[0].len();
    let name = b"audio/x-pn-realaudio";
    let four = |own: usize| (own as u32).to_be_bytes();
    let mut track = [[0; 4], four(64_000), four(64_000), four(size), four(size)].concat();
    track.extend([[0; 4], [0; 4], four(frames.len() * 100)].concat());
    track.extend([&[0, 0, 0, name.len() as u8][2..], &name[..], &four(own.len()), own].concat());
    let mut all = b".RMF\0\0\0\x12\0\0\0\0\0\0\0\0\0\x02".to_vec();
    all.extend(chunk(*b"MDPR", &track));
    let mut data = [&[0, 0][..], &four(frames.len()), &[0; 4]].concat();
    for (number, own) in frames.iter().enumerate() {
        let long = (own.len() as u16 + 12).to_be_bytes();
        data.extend([&[0, 0][..], &long, &[0, 0], &four(number * 100), &[0, 2], own].concat());
    }
    all.extend(chunk(*b"DATA", &data));
    all
}

/// What `FFmpeg` hears in it. (It leaves the first two frames away.)
fn heard(film: &[u8]) -> Vec<f32> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let own = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!("cook-{}-{own}.rm", std::process::id()));
    std::fs::write(&path, film).unwrap();
    let ended = Command::new("ffmpeg")
        .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-i"])
        .arg(&path)
        .args(["-f", "f32le", "-"])
        .output()
        .unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(ended.status.success(), "{}", String::from_utf8_lossy(&ended.stderr));
    ended.stdout.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}

/// What we hear in it, and how the speakers are told.
fn ours(film: &[u8]) -> (Vec<f32>, u32) {
    let (sound, speakers, damaged) = ours_with_damage(film);
    assert_eq!(damaged, 0);
    (sound, speakers)
}

/// The same, and how many packets are not what they were.
fn ours_with_damage(film: &[u8]) -> (Vec<f32>, u32, usize) {
    let mut damaged = 0;
    let mut reader = Reader::new(film.len() as u64, Limits::default());
    while let Some(wanted) = reader.wants() {
        reader.give(&film[wanted.start as usize..wanted.end as usize]).unwrap();
    }
    let all = reader.film();
    let format = Format::read(all.tracks()[0].setup(*b"priv").unwrap()).unwrap();
    let mut decoder = Decoder::new(&format).unwrap();
    let mut sound = Vec::new();
    for number in 0..all.count(0) {
        let own = all.sample(0, number).unwrap();
        let Frame { samples, is_damaged } =
            decoder.frame(&film[own.at as usize..][..own.size as usize]).unwrap();
        damaged += usize::from(is_damaged);
        sound.extend(samples);
    }
    (sound, decoder.speakers(), damaged)
}

fn loud(own: impl Iterator<Item = f64>) -> f64 {
    own.map(|own| own * own).sum()
}

/// All kinds of sound: of one channel, of two and of six, short and long.
fn all() -> Vec<Made> {
    let of = |(mask, bands, from, share)| Part { version: MANY, mask, bands, from, share };
    let six = [(0x3, 11, 4, 3), (0xC, 9, 0, 2), (0x30, 10, 10, 4)].map(of).to_vec();
    let five = [(0x3, 24, 2, 5), (0x4, 25, 0, 0), (0x30, 14, 9, 6)].map(of).to_vec();
    vec![
        Made::of(1, 256, ONE, (12, 0, 0)),
        Made::of(1, 1024, ONE, (50, 0, 0)),
        Made::of(2, 256, TWO, (11, 0, 0)),
        Made::of(2, 512, TWO, (25, 0, 0)),
        Made::of(2, 1024, TWO, (37, 0, 0)),
        Made::of(2, 256, JOINT, (12, 2, 2)),
        Made::of(2, 512, JOINT, (20, 6, 4)),
        Made::of(2, 1024, JOINT, (37, 12, 5)),
        Made::of(2, 1024, JOINT, (50, 1, 6)),
        Made { channels: 6, long: 256, parts: six },
        Made { channels: 5, long: 512, parts: five },
    ]
}

#[test]
fn frames_by_lot_sound_as_they_are_meant() {
    let mut lot = Lot(3);
    for (number, made) in all().iter().enumerate() {
        // (With as many bits no line is noise.)
        let frames: Vec<_> = (0..24).map(|_| frame(&mut lot, made, 9, 14)).collect();
        let film = film(made, &frames);
        let ((ours, speakers), theirs) = (ours(&film), heard(&film));
        let ours = &ours[2 * made.long * made.channels..];
        assert_eq!(ours.len(), theirs.len(), "{number}");
        assert_eq!(speakers, made.parts.iter().map(|own| own.mask).sum::<u32>(), "{number}");
        let off = loud(ours.iter().zip(&theirs).map(|(a, b)| f64::from(*a) - f64::from(*b)));
        let apart = 10.0 * (loud(theirs.iter().map(|own| f64::from(*own))) / off).log10();
        assert!(apart > 100.0, "{number}: {apart}");
    }
}

#[test]
fn noise_is_as_loud_as_theirs() {
    let mut lot = Lot(5);
    let made = Made::of(2, 1024, JOINT, (37, 12, 5));
    for bytes in [1, 2, 3] {
        // (With so few bits most lines are noise.)
        let frames: Vec<_> = (0..60).map(|_| frame(&mut lot, &made, bytes, 14)).collect();
        let film = film(&made, &frames);
        let (ours, theirs) = (ours(&film).0, heard(&film));
        let of = |own: &[f32]| loud(own.iter().map(|own| f64::from(*own)));
        let more = of(&ours[2 * 1024 * 2..]) / of(&theirs);
        assert!((0.97..1.03).contains(&more), "{bytes}: {more}");
    }
}

/// A decoder of sound that is made here, for frames of so many bytes.
fn decoder(made: &Made, size: usize) -> Decoder {
    let head = head(made, size, true);
    Decoder::new(&Format::read(&head).unwrap()).unwrap()
}

#[test]
fn packets_can_be_cut_and_joined() {
    let mut lot = Lot(9);
    for made in all() {
        let frames: Vec<_> = (0..8).map(|_| frame(&mut lot, &made, 4, 14)).collect();
        let mut own = decoder(&made, frames[0].len());
        assert_eq!(own.channels(), made.channels);
        let whole = own.frame(&frames.concat()).unwrap().samples.to_vec();
        assert_eq!(whole.len(), 8 * made.long * made.channels);
        // (Forgotten sound is as none was: its noise begins anew too.)
        own.reset();
        let parts: Vec<_> =
            frames.iter().flat_map(|one| own.frame(one).unwrap().samples.to_vec()).collect();
        assert_eq!(whole, parts);
        assert_eq!(own.frame(&[]).unwrap().samples, []);
    }
}

#[test]
fn a_jump_needs_one_frame_before() {
    let mut lot = Lot(11);
    for made in all() {
        let frames: Vec<_> = (0..6).map(|_| frame(&mut lot, &made, 9, 14)).collect();
        let mut own = decoder(&made, frames[0].len());
        let whole = own.frame(&frames.concat()).unwrap().samples.to_vec();
        own.reset();
        let long = made.long * made.channels;
        let later = own.frame(&frames[3 - crate::LEAD as usize..].concat()).unwrap().samples;
        assert_eq!(later[long..], whole[3 * long..]);
        assert_ne!(later[..long], whole[2 * long..3 * long]);
    }
}

#[test]
fn what_is_broken_is_silent_and_told() {
    let mut lot = Lot(13);
    let made = Made::of(2, 256, TWO, (12, 0, 0));
    let mut frames: Vec<_> = (0..5).map(|_| frame(&mut lot, &made, 9, 14)).collect();
    let size = frames[0].len();
    let mut own = decoder(&made, size);
    // One that says that a band is as loud as none can be: from the loudest on, always louder.
    let mut bits = Bits::default();
    bits.put(0, 1);
    bits.put(63, 6);
    for _ in 1..12 {
        bits.code(&STEPS[0], 23);
    }
    frames[1] = [bits.bytes(size / 2), frames[1][..size / 2].to_vec()].concat();
    let told: Vec<_> = frames
        .iter()
        .map(|one| {
            let own = own.frame(one).unwrap();
            (own.is_damaged, own.samples.len(), own.samples.iter().all(|own| *own == 0.0))
        })
        .collect();
    let long = 2 * 256;
    // (What the one before told of its second half is still heard.)
    let all = [(false, long, false), (true, long, false), (false, long, false)];
    assert_eq!(told[..3], all);
    // One that is too short, and one of nothing but zeros and ones.
    for one in [&frames[2][..size - 1], &[0xFF], &vec![0xFF; size][..]] {
        assert_eq!(own.frame(one).unwrap().samples.len(), long);
    }
    assert!(own.frame(&frames[2][..size - 1]).unwrap().is_damaged);
    // Two parts of which the second is longer than both.
    let many = all_of_six();
    let one = frame(&mut lot, &many, 9, 14);
    let mut own = decoder(&many, one.len());
    let mut wrong = one.clone();
    *wrong.last_mut().unwrap() = 255;
    assert!(!own.frame(&one).unwrap().is_damaged);
    assert!(own.frame(&wrong).unwrap().is_damaged);
}

fn all_of_six() -> Made {
    all().into_iter().find(|own| own.channels == 6).unwrap()
}

#[test]
fn channels_are_in_the_order_of_their_speakers() {
    let mut lot = Lot(17);
    let made = all_of_six();
    let own = frame(&mut lot, &made, 9, 14);
    let first = decoder(&made, own.len()).frame(&own).unwrap().samples.to_vec();
    // The first two in the file are said to be the last ones, and the last ones the first.
    let mut other = made.clone();
    (other.parts[0].mask, other.parts[2].mask) = (0x30, 0x3);
    let mut decoder = decoder(&other, own.len());
    assert_eq!(decoder.speakers(), 0x3F);
    let second = decoder.frame(&own).unwrap().samples;
    for (one, two) in first.as_chunks::<6>().0.iter().zip(second.as_chunks::<6>().0) {
        assert_eq!([one[4], one[5], one[2], one[3], one[0], one[1]], *two);
    }
    // Where two are said to be at one place, they are as the file has them.
    other.parts[0].mask = 0x3;
    let format = head(&other, own.len(), true);
    let mut decoder = Decoder::new(&Format::read(&format).unwrap()).unwrap();
    assert_eq!(decoder.speakers(), 0);
    assert_eq!(decoder.frame(&own).unwrap().samples, first);
}

#[test]
fn heads_are_read_and_wrong_ones_refused() {
    let made = Made::of(2, 1024, JOINT, (37, 12, 5));
    let setup = made.setup();
    for is_fifth in [false, true] {
        let own = head(&made, 300, is_fifth);
        let format =
            Format { codec: *b"cook", channels: 2, rate: 44_100, size: 300, setup: &setup };
        assert_eq!(Format::read(&own), Some(format), "{is_fifth}");
        for end in 0..own.len() {
            assert_eq!(Format::read(&own[..end]), None);
        }
    }
    let good = Format { codec: *b"cook", channels: 2, rate: 44_100, size: 300, setup: &setup };
    assert!(Decoder::new(&good).is_ok());
    let is_refused = |own: Format<'_>| Decoder::new(&own).err() == Some(crate::Error::Unknown);
    assert!(is_refused(Format { codec: *b"sipr", ..good }));
    assert!(is_refused(Format { size: 0, ..good }));
    assert!(is_refused(Format { channels: 0, ..good }));
    assert!(is_refused(Format { channels: 1, ..good }));
    assert!(is_refused(Format { setup: &[], ..good }));
    // Another version, another length, too many bands and none, too many with those of the other channel, and shares of one bit and of seven.
    for (at, own) in [(3, 9), (4, 3), (7, 51), (7, 0), (13, 17), (15, 1), (15, 7)] {
        let mut wrong = setup.clone();
        wrong[at] = own;
        assert!(is_refused(Format { setup: &wrong, ..good }), "{at} {own}");
    }
}

/// The head of sound of the second version, "28.8".
fn second_head() -> Vec<u8> {
    plain_head(SECOND, 38, 0)
}

/// The head of sound that nothing sets up: the codec, bytes of a frame, and the number of its kind.
fn plain_head(codec: [u8; 4], size: u8, kind: u8) -> Vec<u8> {
    let mut own = head(&Made::of(1, 256, ONE, (12, 0, 0)), size.into(), true);
    own.truncate(own.len() - 16);
    let at = own.len() - 12;
    assert_eq!(own[at..at + 4], *b"cook");
    own[at..at + 4].copy_from_slice(&codec);
    own.truncate(own.len() - 4);
    own.extend([0; 4]);
    own[22..28].copy_from_slice(&[0, kind, 0, 0, 0, size]);
    own
}

/// Frames of the second version by lot: every bit of them can be anything.
fn second(count: usize, seed: u64) -> Vec<Vec<u8>> {
    let mut lot = Lot(seed);
    (0..count).map(|_| (0..38).map(|_| lot.below(256) as u8).collect()).collect()
}

#[test]
fn the_second_version_sounds_as_theirs() {
    let film = film_of(&second_head(), &second(80, 23));
    let (ours, theirs) = (ours(&film).0, heard(&film));
    assert_eq!((ours.len(), theirs.len()), (80 * 160, 80 * 160));
    let all = loud(theirs.iter().map(|own| f64::from(*own)));
    let off = loud(ours.iter().zip(&theirs).map(|(a, b)| f64::from(*a) - f64::from(*b)));
    let apart = 10.0 * (all / off).log10();
    assert!(apart > 60.0, "{apart} {all}");
}

#[test]
fn the_second_version_can_be_cut_and_broken() {
    let head = second_head();
    let format = Format::read(&head).unwrap();
    assert_eq!(format, Format { codec: SECOND, channels: 1, rate: 44_100, size: 38, setup: &[] });
    assert!(Decoder::new(&Format { channels: 2, ..format }).is_err());
    assert!(Decoder::new(&Format { size: 37, ..format }).is_err());
    let mut own = Decoder::new(&format).unwrap();
    let frames = second(200, 29);
    let whole = own.frame(&frames.concat()).unwrap().samples.to_vec();
    own.reset();
    for (one, whole) in frames.iter().zip(whole.chunks(160)) {
        assert_eq!(own.frame(one).unwrap().samples, whole);
    }
    // One that is too short is silent, and what comes after it is as if it had not been there.
    let last = own.frame(&frames[0]).unwrap().samples.to_vec();
    own.reset();
    own.frame(&frames.concat()).unwrap();
    let short = own.frame(&frames[0][1..]).unwrap();
    assert_eq!((short.is_damaged, short.samples), (true, &[0.0; 160][..]));
    assert_eq!(own.frame(&frames[0]).unwrap().samples, last);
    // After a jump it is soon as it was.
    let from = 199 - own.lead() as usize;
    own.reset();
    let later = own.frame(&frames[from..].concat()).unwrap().samples;
    let (later, whole) = (&later[later.len() - 160..], &whole[199 * 160..]);
    let all = loud(whole.iter().map(|own| f64::from(*own)));
    let off = loud(later.iter().zip(whole).map(|(a, b)| f64::from(*a) - f64::from(*b)));
    assert!(all > off * 1e4, "{all} {off}");
}

/// The kinds of Sipro's: bytes of a frame, and samples.
const KINDS: [(u8, usize); 4] = [(29, 288), (19, 144), (37, 480), (20, 160)];

/// Frames of one size by lot.
fn any(size: u8, count: usize, seed: u64) -> Vec<Vec<u8>> {
    let mut lot = Lot(seed);
    (0..count).map(|_| (0..size).map(|_| lot.below(256) as u8).collect()).collect()
}

/// How much louder the sound is than what is wrong with it, in decibels.
fn apart(ours: &[f32], theirs: &[f32]) -> f64 {
    let all = loud(theirs.iter().map(|own| f64::from(*own)));
    let off = loud(ours.iter().zip(theirs).map(|(a, b)| f64::from(*a) - f64::from(*b)));
    10.0 * (all / off).log10()
}

#[test]
fn sipro_sounds_as_theirs() {
    for (kind, (size, long)) in (0u8..).zip(KINDS) {
        for seed in 0..4 {
            let film = film_of(&plain_head(SIPRO, size, kind), &any(size, 120, 31 + seed));
            let (ours, theirs) = (ours(&film).0, heard(&film));
            assert_eq!((ours.len(), theirs.len()), (120 * long, 120 * long), "{kind}");
            let apart = apart(&ours, &theirs);
            assert!(apart > 80.0, "kind {kind}, lot {seed}: {apart}");
        }
    }
}

#[test]
fn sipro_can_be_cut_and_broken() {
    for (kind, (size, long)) in (0u8..).zip(KINDS) {
        let head = plain_head(SIPRO, size, kind);
        let format = Format::read(&head).unwrap();
        let wanted =
            Format { codec: SIPRO, channels: 1, rate: 44_100, size: size.into(), setup: &[] };
        assert_eq!(format, wanted);
        assert!(Decoder::new(&Format { channels: 2, ..format }).is_err());
        assert!(Decoder::new(&Format { size: 30, ..format }).is_err());
        let mut own = Decoder::new(&format).unwrap();
        let frames = any(size, 200, 37);
        let whole = own.frame(&frames.concat()).unwrap().samples.to_vec();
        own.reset();
        for (one, whole) in frames.iter().zip(whole.chunks(long)) {
            assert_eq!(own.frame(one).unwrap().samples, whole);
        }
        // One that is too short is silent, and what comes after it is as if it had not been there.
        let last = own.frame(&frames[0]).unwrap().samples.to_vec();
        own.reset();
        own.frame(&frames.concat()).unwrap();
        let short = own.frame(&frames[0][1..]).unwrap();
        assert_eq!((short.is_damaged, short.samples), (true, &vec![0.0; long][..]));
        assert_eq!(own.frame(&frames[0]).unwrap().samples, last);
        // After a jump it is soon as it was.
        let from = 199 - own.lead() as usize;
        own.reset();
        let later = own.frame(&frames[from..].concat()).unwrap().samples;
        let apart = apart(&later[later.len() - long..], &whole[199 * long..]);
        assert!(apart > 40.0, "kind {kind}: {apart}");
    }
    assert!(Format::read(&plain_head(SIPRO, 20, 4)).is_none());
}

/// An echo that is louder each time grows until nothing could hold it: then it is told, and what comes after it is as new.
#[test]
fn sipro_does_not_grow_for_ever() {
    for (kind, (size, _)) in (0u8..).zip(KINDS) {
        let head = plain_head(SIPRO, size, kind);
        let mut own = Decoder::new(&Format::read(&head).unwrap()).unwrap();
        let loudest = vec![0xFF; size.into()];
        let ended = (0..2000).find(|_| own.frame(&loudest).unwrap().is_damaged);
        assert!(ended.is_some(), "kind {kind}");
        let frames = any(size, 5, 41).concat();
        let after = own.frame(&frames).unwrap().samples.to_vec();
        own.reset();
        assert_eq!(own.frame(&frames).unwrap().samples, after, "kind {kind}");
    }
}

/// Whole numbers: all is the same to the last bit, and so is what overflows, which loud frames by lot often do.
#[test]
fn the_first_version_is_the_same_to_the_last_bit() {
    for seed in 0..6 {
        let film = film_of(&plain_head(*b"lpcJ", 20, 0), &any(20, 1500, 43 + seed));
        let (ours, _, damaged) = ours_with_damage(&film);
        let theirs = heard(&film);
        assert_eq!((ours.len(), theirs.len()), (1500 * 160, 1500 * 160));
        let first = ours.iter().zip(&theirs).position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(first, None, "lot {seed}");
        assert!((1..1500).contains(&damaged), "{damaged}");
    }
}

#[test]
fn the_first_version_can_be_cut_and_broken() {
    let wanted = Format { codec: FIRST, channels: 1, rate: 8000, size: 20, setup: &[] };
    assert_eq!(Format::read(b".ra\xFD\0\x03\0\x3A"), Some(wanted));
    let head = plain_head(*b"lpcJ", 20, 0);
    assert_eq!(Format::read(&head), Some(Format { rate: 44_100, ..wanted }));
    assert!(Decoder::new(&Format { channels: 2, ..wanted }).is_err());
    assert!(Decoder::new(&Format { size: 19, ..wanted }).is_err());
    let mut own = Decoder::new(&wanted).unwrap();
    let frames = any(20, 200, 53);
    let whole = own.frame(&frames.concat()).unwrap().samples.to_vec();
    own.reset();
    for (one, whole) in frames.iter().zip(whole.chunks(160)) {
        assert_eq!(own.frame(one).unwrap().samples, whole);
    }
    // One that is too short is silent, and what comes after it is as if it had not been there.
    let last = own.frame(&frames[0]).unwrap().samples.to_vec();
    own.reset();
    own.frame(&frames.concat()).unwrap();
    let short = own.frame(&frames[0][1..]).unwrap();
    assert_eq!((short.is_damaged, short.samples), (true, &[0.0; 160][..]));
    assert_eq!(own.frame(&frames[0]).unwrap().samples, last);
}
