//! Packets that the tests make by lot, against what `FFmpeg` hears in them. Its window is not that of the text: it is measured, and used here.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "tests stop where a number does not fit"
)]

use super::*;
use crate::express_bands::SAME;
use crate::made::Lot;
use crate::made_exact::substream_at;
use crate::substream::Parts as Substream;
use crate::tests::play;
use crate::{Decoder, Place, substream};

/// Speakers by their numbers, in the order in which `FFmpeg` has them.
const ORDER: [u32; 6] = [1, 2, 0, 5, 3, 4];

/// What the head of a stream says: samples a second by their code, speakers, flags, and bits a second.
#[derive(Clone, Copy, Debug)]
struct Kind(u8, u8, u8, u32);

/// All frequencies, or a half or a quarter of them; a low channel; and channels that a mix of them for two comes before.
const FULL: u8 = 5 << 2;
const HALF: u8 = 2 << 2;
const QUARTER: u8 = 4 << 2;
const LOW_TOO: u8 = 2;
const MIXED: u8 = 0x20;

const KINDS: [Kind; 12] = [
    Kind(12, 15, FULL | LOW_TOO, 256_000),
    // (So few that noise is less loud, and would be less so still if the two of the mix were counted.)
    Kind(12, 15, FULL | LOW_TOO | MIXED, 130_000),
    Kind(12, 2, FULL, 192_000),
    Kind(12, 2, FULL, 48_000),
    Kind(12, 1, FULL, 64_000),
    Kind(12, 3, HALF, 110_000),
    Kind(12, 2, QUARTER, 60_000),
    Kind(6, 6, FULL, 128_000),
    Kind(2, 2, FULL, 120_000),
    Kind(11, 7, FULL, 128_000),
    Kind(5, 2, HALF, 40_000),
    Kind(10, 2, FULL, 32_000),
];

impl Kind {
    fn head(self) -> [u8; HEAD] {
        let [low, next, high, _] = self.3.to_le_bytes();
        [self.0, self.1, 0, 0, 8, self.2, high * 17, low, next, low, next]
    }
}

/// Numbers one after another, each with its bits.
fn numbers(all: impl IntoIterator<Item = (u32, u32)>) -> Vec<u8> {
    let (mut to, mut count) = (Vec::new(), 0);
    for (own, bits) in all {
        for bit in 0..bits {
            if count % 8 == 0 {
                to.push(0);
            }
            *to.last_mut().unwrap() |= ((own >> bit & 1) as u8) << (count % 8);
            count += 1;
        }
    }
    to
}

/// Bytes by lot, and so many, until something can be read from them.
fn by_lot(
    lot: &mut Lot,
    (least, most): (u32, u32),
    mut read: impl FnMut(&[u8]) -> bool,
) -> Vec<u8> {
    for _ in 0..200_000 {
        let count = least + lot.up_to(most - least);
        let own: Vec<u8> = (0..count).map(|_| lot.up_to(255) as u8).collect();
        if read(&own) {
            return own;
        }
    }
    panic!("nothing of {least} to {most} bytes can be read");
}

fn put(to: &mut Vec<u8>, kind: u8, own: &[u8]) {
    let long = u16::try_from(own.len()).unwrap().to_be_bytes();
    if long[0] == 0 {
        to.extend([kind, long[1]]);
    } else {
        to.extend([kind | 0x80, long[0], long[1]]);
    }
    to.extend(own);
}

/// A part whose predictions, half a byte for each number, are none of those that hardly fade: with them what each decoder rounds in its own way
/// grows until it is heard.
fn calm(own: &[u8], part: usize, channels: usize) -> Vec<u8> {
    let (from, count) = match part {
        1 => (1, 16 * channels),
        2 => (0, 4 * channels),
        _ => (0, 0),
    };
    let mut own = own.to_vec();
    for to in own.iter_mut().skip(from).take(count) {
        *to = (4 + (*to & 15) % 8) | (4 + (*to >> 4) % 8) << 4;
    }
    own
}

/// The chunks of a frame that can be read. To measure the window with, it has no tones: they grow in a way of their own.
fn chunks(lot: &mut Lot, kind: Kind, is_measure: bool) -> Vec<u8> {
    let setup = Setup::read(&kind.head()).unwrap();
    let mut own = Express::new();
    own.begin(setup, kind.3).unwrap();
    let mut to = Vec::new();
    if kind.2 & LOW_TOO != 0 {
        // (From near nothing, in steps that are small at first.)
        let (long, code, steps) = if lot.one_of(2) { (24, 6, 90) } else { (16, 4, 40) };
        let first = [(lot.up_to(200), long - 1), (lot.up_to(1), 1), (lot.up_to(steps), 8)];
        let all = first.into_iter().chain((0..64).map(|_| (lot.up_to((1 << code) - 1), code)));
        put(&mut to, 10, &numbers(all));
    }
    let ways = (setup.channels, setup.ways.long - 3);
    let louder = numbers((0..6).map(|_| (lot.up_to(26), 6)));
    own.tones.begin();
    own.tones.louder(&mut Low::new(&louder));
    // (All in one, all lengths by themselves, or none.)
    match if is_measure { 1 } else { lot.up_to(3) } {
        0 => {
            // (With how loud they are in their first 36 bits. `FFmpeg` 8.0 forgets that where it has a chunk of its own before this one.)
            let begun = |all: &[u8]| {
                let mut own = all.to_vec();
                own[..4].copy_from_slice(&louder[..4]);
                own[4] = own[4] & 0xF0 | louder[4];
                own
            };
            let all = by_lot(lot, (40, 90), |all| {
                let all = begun(all);
                let bits = &mut Low::new(&all);
                let mut tones = own.tones.clone();
                tones.louder(bits);
                tones.read_all(bits, &own.books, ways).is_some() && !bits.is_over()
            });
            put(&mut to, 22, &begun(&all));
        }
        1 => {}
        _ => {
            put(&mut to, 14, &louder);
            let kinds = if lot.one_of(2) { 0x11 } else { 0x17 };
            for length in 0..5u8 {
                let all = by_lot(lot, (4, 60), |all| {
                    let (bits, mut tones) = (&mut Low::new(all), own.tones.clone());
                    tones.read(bits, &own.books, length.into(), ways).is_some() && !bits.is_over()
                });
                put(&mut to, kinds + 4 - length, &all);
            }
        }
    }
    for (pair, at) in (0..setup.channels.div_ceil(2)).zip(0u8..) {
        let count = 2.min(setup.channels - 2 * pair);
        let mut parts: [Vec<u8>; 4] = Default::default();
        for part in 0..4 {
            let size = [(20, 70), (60, 160), (30, 160), (60, 2200)][part];
            let found = by_lot(lot, size, |all| {
                let all = &calm(all, part, count);
                let mut channels = vec![Channel::new(); count];
                for own in &mut channels {
                    own.samples.resize(BANDS * ALL, 0.0);
                }
                let mut four = parts.each_ref().map(Vec::as_slice);
                four[part] = all;
                let [first, finer, low, high] = four;
                let mut pair = Pair::default();
                let is_read = Reader {
                    ways: &setup.ways,
                    books: &own.books,
                    pair: &mut pair,
                    channels: &mut channels,
                    chance: &mut Chance(1),
                }
                .read(&Parts { first, finer, low, high })
                .is_some();
                // (How loud each side is, is all there or not told: `FFmpeg` goes on with the bytes after a chunk.)
                let is_same =
                    |own: &Channel| own.sides.as_flattened().iter().all(|own| *own == SAME);
                is_read && (pair.has_sides || channels.iter().all(is_same))
            });
            parts[part] = calm(&found, part, count);
        }
        for (own, kind) in parts.iter().zip([0x30, 0x40, 0x50, 0x60]) {
            put(&mut to, kind + at, own);
        }
    }
    to
}

/// A frame, with its head or without, and with a sum or without.
fn packet(kind: Kind, has_head: bool, has_sum: bool, chunks: &[u8]) -> Vec<u8> {
    let mut to = MARK.to_vec();
    if has_head {
        to.push(2);
        to.extend(kind.head());
    } else {
        to.push(1);
    }
    let size = chunks.len() + if has_sum { 2 } else { 0 };
    let [high, low] = u16::try_from(size).unwrap().to_be_bytes();
    let head = [if has_sum { 0x84 } else { 0x86 }, high, low];
    to.extend(head);
    if has_sum {
        let sum = head.iter().chain(chunks).fold(0u16, |all, own| all.wrapping_add((*own).into()));
        to.extend(sum.to_be_bytes());
    }
    to.extend(chunks);
    to
}

/// In a packet as streams have it, in a substream of some number.
fn wrapped(own: &[u8], channels: usize, number: u32) -> Vec<u8> {
    substream_at(number, &[(0x100, own.to_vec())], channels, (24, 12))
}

fn frames(kind: Kind, seed: u32, count: usize) -> Vec<Vec<u8>> {
    let mut lot = Lot(seed);
    (0..count)
        .map(|at| packet(kind, at % 3 == 0, !lot.one_of(3), &chunks(&mut lot, kind, false)))
        .collect()
}

/// What `FFmpeg` hears, by the speakers of a decoder that has read the same.
fn heard(frames: &[Vec<u8>], own: &Express) -> Vec<(u32, Vec<f64>)> {
    let mut places: Vec<u32> = own.speakers().collect();
    places.sort_by_key(|own| ORDER.iter().position(|at| at == own));
    let all: Vec<Vec<u8>> = frames.iter().map(|own| wrapped(own, places.len(), 0)).collect();
    let all = play(&all.concat(), &[]);
    assert_eq!(all.len(), frames.len() * own.samples() * places.len());
    let of = |at| all.iter().skip(at).step_by(places.len()).map(|own| f64::from(*own)).collect();
    places.iter().copied().zip((0..places.len()).map(of)).collect()
}

/// A decoder with a window: with fewer waves it is some of the same numbers.
fn with(kind: Kind, window: &[f32; MOST]) -> Express {
    let mut own = Express::new();
    own.begin(Setup::read(&kind.head()).unwrap(), kind.3).unwrap();
    let each = MOST / (own.samples() / STEPS);
    let window = window.iter().step_by(each);
    own.table.window.iter_mut().zip(window).for_each(|(to, own)| *to = *own);
    own
}

/// As samples of 24 bits, at the most.
fn most(own: f32) -> f64 {
    (f64::from(own) * 8_388_608.0).clamp(-8_388_608.0, 8_388_607.0)
}

/// `FFmpeg`'s window. Each sample is one of a wave that grows by it and one of the wave before that falls by it, backwards: heard by themselves
/// with windows that are 1 in one half and 0 in the other, they tell both numbers that come nearest to all samples. (The first waves of a
/// stream alone would tell it as well, but are too quiet for it.)
fn measured() -> [f32; MOST] {
    let kind = KINDS[0];
    let half = |is_first: bool| {
        std::array::from_fn(|at| if (at < MOST / 2) == is_first { 1.0 } else { 0.0 })
    };
    // For each place: the squares of both parts, their product, and each by what is heard.
    let mut sums = [[0.0f64; 5]; MOST];
    for seed in 1..=6 {
        let one = [packet(kind, true, true, &chunks(&mut Lot(1000 + seed), kind, true))];
        let mut halves = [true, false].map(|is_first| with(kind, &half(is_first)));
        for own in &mut halves {
            own.packet(&one[0]).unwrap().unwrap();
        }
        let [first, second] = &halves;
        let theirs = heard(&one, first);
        let sounds = first.sound.chunks(first.samples()).zip(second.sound.chunks(first.samples()));
        for (speaker, (first, second)) in first.speakers().zip(sounds).filter(|own| own.0 != 5) {
            let theirs = &theirs.iter().find(|own| own.0 == speaker).unwrap().1;
            for (at, ((first, second), theirs)) in first.iter().zip(second).zip(theirs).enumerate()
            {
                let own = [*first, *second].map(|own| f64::from(own) * 8_388_608.0);
                let at = at % MOST;
                let [grows, falls] = if at < MOST / 2 { own } else { [own[1], own[0]] };
                // (Where it is too loud it is cut off.)
                if theirs.abs() < 8e6 {
                    let more = [
                        grows * grows,
                        falls * falls,
                        grows * falls,
                        grows * theirs,
                        falls * theirs,
                    ];
                    sums[at].iter_mut().zip(more).for_each(|(to, own)| *to += own);
                }
            }
        }
    }
    sums.map(|[a, b, both, one, other]| {
        let all = a * b - both * both;
        if all > 0.0 { ((one * b - other * both) / all) as f32 } else { 0.0 }
    })
}

#[test]
fn few_bytes_sound_as_elsewhere() {
    let window = measured();
    for (kind, seed) in KINDS.into_iter().zip(1..) {
        let mut own = with(kind, &window);
        let all = frames(kind, seed, 7);
        let theirs = heard(&all, &own);
        for (at, packet) in all.iter().enumerate() {
            own.packet(packet).unwrap().unwrap();
            let each = own.samples();
            for (speaker, sound) in own.speakers().zip(own.sound.chunks(each)) {
                let theirs = &theirs.iter().find(|own| own.0 == speaker).unwrap().1;
                let theirs = &theirs[at * each..][..each];
                // (Of low sound `FFmpeg` has less exact sums; and what the window lacks is in proportion to how loud it is, before it is cut off.)
                let loud = sound.iter().fold(0.0, |most: f32, own| most.max(own.abs()));
                let loud = f64::from(loud) * 8_388_608.0;
                let far = if speaker == 5 { 4.0 + loud / 50.0 } else { 4.0 + loud / 200_000.0 };
                let off = sound.iter().zip(theirs).map(|(own, theirs)| (most(*own) - theirs).abs());
                let off = off.fold(0.0, f64::max);
                assert!(off <= far, "{kind:?} frame {at} speaker {speaker}: {off} of {loud}");
            }
        }
    }
}

/// The first low sample is told by how large it is and whether it is below nothing, and the others go on from there.
#[test]
fn low_sound_begins_where_it_says() {
    for (long, code) in [(24, 6), (16, 4)] {
        let begun = [0, 1].map(|sign| {
            // (Half as much as there is, and the smallest step.)
            let first = [(1 << (long - 2), long - 1), (sign, 1), (0, 8)];
            let mut to = [0.0; LOWS];
            let all = first.into_iter().chain((0..64).map(|_| (0, code)));
            low(&numbers(all), 1.0, &mut to).unwrap();
            to[0]
        });
        assert!((begun[0] - 0.5).abs() < 0.001 && (begun[1] + 0.5).abs() < 0.001, "{begun:?}");
    }
}

/// The places, the rate and how much there is, as a player is told it; and streams whose substreams all have a number that is not the first.
#[test]
fn packets_of_few_bytes_are_frames() {
    use Place::{Center, Left, Low, Right, SideLeft, SideRight};
    let five = [Left, Right, Center, Low, SideLeft, SideRight];
    for (at, rate, samples, places) in [
        (0, 48_000, 4096, five.as_slice()),
        (1, 48_000, 4096, &five[..2]),
        (4, 48_000, 4096, &five[2..3]),
        (9, 24_000, 2048, &[Left, Right, Center, SideLeft, SideRight]),
        (11, 12_000, 1024, &five[..2]),
    ] {
        for number in [0, 2] {
            let all = frames(KINDS[at], 5, 3);
            let all: Vec<_> = all.iter().map(|own| wrapped(own, places.len(), number)).collect();
            let mut decoder = Decoder::new().unwrap();
            decoder.push(&all.concat()).unwrap();
            decoder.finish();
            let mut count = 0;
            while let Some(own) = decoder.frame().unwrap() {
                assert_eq!((own.rate, own.depth, own.places), (rate, 24, places));
                assert_eq!(own.samples.len(), samples * places.len());
                assert!(
                    !own.is_damaged && !own.is_lossless && own.samples.iter().any(|own| *own != 0)
                );
                count += 1;
            }
            assert_eq!(count, 3);
        }
    }
}

/// Noise too is the same again.
#[test]
fn a_decoder_that_is_reset_is_as_new() {
    for kind in KINDS {
        let mut own = Express::new();
        let all = frames(kind, 5, 3);
        let mut played = || {
            let sounds = all.iter().map(|packet| {
                own.packet(packet).unwrap().unwrap();
                own.sound.iter().map(|own| own.to_bits()).collect()
            });
            let sounds: Vec<Vec<u32>> = sounds.collect();
            own.reset();
            sounds
        };
        let first = played();
        assert!(first == played(), "{kind:?}");
    }
}

/// One of four packets is not what it was: it is silent and as long as the others, and what comes after it has nothing of what was before.
#[test]
fn a_damaged_packet_of_few_bytes_is_silent() {
    let mut all = frames(KINDS[0], 9, 4);
    // (Only those with a sum can tell.)
    let chunks = chunks(&mut Lot(77), KINDS[0], false);
    all[1] = packet(KINDS[0], true, true, &chunks);
    let end = all[1].len() - 9;
    all[1][end] ^= 4;
    let all: Vec<_> = all.iter().map(|own| wrapped(own, 6, 0)).collect();
    let mut decoder = Decoder::new().unwrap();
    let mut sounds = Vec::new();
    for own in &all {
        let is_there = decoder.whole(own).unwrap().is_some();
        assert_eq!((decoder.rate, decoder.places.len(), decoder.own.len()), (48_000, 6, 6 * 4096));
        assert_eq!(is_there, decoder.own.iter().any(|own| *own != 0));
        sounds.push((is_there, decoder.own.clone()));
    }
    assert_eq!([0, 1, 2, 3].map(|at| sounds[at].0), [true, false, true, true]);
    let mut other = Decoder::new().unwrap();
    other.whole(&all[0]).unwrap().unwrap();
    other.reset();
    assert!(other.whole(&all[2]).unwrap().is_some() && other.own == sounds[2].1);
    // Without a head before it, nothing is known of it.
    let mut other = Decoder::new().unwrap();
    assert_eq!(other.whole(&all[2]), Ok(None));
    assert_eq!((other.rate, other.own.len(), other.places.len()), (0, 0, 0));
}

/// Kinds that no stream is known to have are not guessed at.
#[test]
fn heads_that_cannot_be_read() {
    let good = KINDS[0].head();
    assert!(Setup::read(&good).is_some());
    for (at, own) in
        [(0, 3), (1, 0), (1, 8), (1, 31), (2, 1), (4, 9), (5, 1 << 2), (5, FULL | 0x40)]
    {
        let mut head = good;
        head[at] = own;
        assert_eq!(Setup::read(&head), None, "{at} {own}");
    }
    // A mix for two needs three channels, and less than eight bands are none.
    assert_eq!(Setup::read(&Kind(12, 2, FULL | MIXED, 1000).head()), None);
    assert_eq!(Setup::read(&Kind(0, 2, HALF, 1000).head()), None);
    let parts = substream::read(&wrapped(&[1, 2, 3], 2, 3)).unwrap();
    assert!(matches!(parts, Substream { express: Some(own), core: None, .. } if own.len() == 3));
}
