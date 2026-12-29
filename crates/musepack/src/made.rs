//! Tests on files made here by lot, of everything that a file can say, against what `FFmpeg` hears in them. `MUSEPACK_FILES` names a folder that
//! they are written to, for the format's own program.
#![expect(
    clippy::disallowed_methods,
    clippy::arithmetic_side_effects,
    reason = "a test: files made here and a program known to be good, where a failure is a test failure"
)]

use crate::codes::{
    BANDS_8, FINE_8, HEAD, HIGH_8, LEVELS, LEVELS_8, LINES, LINES_8, ONES_8, PARTS, PARTS_8,
};
use crate::sound::high;
use crate::{DELAY, Decoder, FRAME, Info, LEAD_EIGHT, LEAD_SEVEN};
use paranoid_mpa::parts::Codes;
use std::process::Command;

struct Lot(u64);

impl Lot {
    fn below(&mut self, most: i32) -> i32 {
        self.0 =
            self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        i32::try_from((self.0 >> 33) % u64::try_from(most).unwrap()).unwrap()
    }

    fn from(&mut self, least: i32, most: i32) -> i32 {
        least + self.below(most - least + 1)
    }

    fn one_in(&mut self, most: i32) -> bool {
        self.below(most) == 0
    }
}

/// Bits, the first of a byte being its highest.
#[derive(Default)]
struct Pen(Vec<bool>);

impl Pen {
    fn put(&mut self, own: i32, count: u32) {
        assert!(own >= 0 && (count == 31 || own < 1 << count), "{own} in {count}");
        self.0.extend((0..count).rev().map(|at| own >> at & 1 == 1));
    }

    fn code(&mut self, codes: Codes, what: i32) {
        let mut start = 0u32;
        for own in codes {
            let long = u32::from(own >> 8);
            if own.to_be_bytes()[1].cast_signed() == i8::try_from(what).unwrap_or(-128) {
                self.put(i32::try_from(start >> (16 - long)).unwrap(), long);
                return;
            }
            start += 1 << (16 - long);
        }
        assert!(codes.is_empty(), "{what} has no code");
    }

    fn any(&mut self, codes: Codes, lot: &mut Lot) -> i32 {
        let own = codes[usize::try_from(lot.below(i32::try_from(codes.len()).unwrap())).unwrap()];
        let what = i32::from(own.to_be_bytes()[1].cast_signed());
        self.code(codes, what);
        what
    }

    /// One of so many numbers that are as likely.
    fn among(&mut self, own: i32, count: i32) {
        if count < 2 {
            return;
        }
        let long = 32 - (count - 1).leading_zeros();
        let less = if count == 601_080_390 { 0 } else { (1 << long) - count };
        if own < less { self.put(own, long - 1) } else { self.put(own + less, long) }
    }

    /// Which are taken, the first one first.
    fn choice(&mut self, taken: &[bool]) {
        let count = taken.iter().filter(|own| **own).count();
        let is_more = count * 2 > taken.len();
        let mut left = if is_more { taken.len() - count } else { count };
        let ways = |of: usize, left: usize| {
            (0..left).fold(1usize, |all, at| all * of.saturating_sub(at) / (at + 1))
        };
        let all = ways(taken.len(), left);
        let mut code = 0;
        for (own, at) in taken.iter().zip((0..taken.len()).rev()) {
            if *own != is_more {
                code += ways(at, left);
                left -= 1;
            }
        }
        self.among(i32::try_from(code).unwrap(), i32::try_from(all).unwrap());
    }

    fn bytes(mut self, to: usize) -> Vec<u8> {
        while !self.0.len().is_multiple_of(8 * to) {
            self.0.push(false);
        }
        self.0
            .as_chunks::<8>()
            .0
            .iter()
            .map(|own| own.iter().fold(0, |sum, own| sum << 1 | u8::from(*own)))
            .collect()
    }
}

/// How fine all bands of both channels are, by lot: with noise, or without.
fn finenesses(lot: &mut Lot, bands: usize, most: i32, noise: bool) -> Vec<[i32; 2]> {
    let one = |lot: &mut Lot| {
        let own = if lot.one_in(3) { lot.from(0, 4) } else { lot.from(-1, most) };
        if own < 0 && !noise { 0 } else { own }
    };
    (0..bands).map(|_| [one(lot), one(lot)]).collect()
}

/// A level that is not so loud that all bands together are more than there is room for.
const QUIET: i32 = 16;

fn seven(lot: &mut Lot, pen: &mut Pen, before: &mut [[i32; 2]; 32], bands: usize, noise: bool) {
    let mut own = Pen::default();
    let fine = finenesses(lot, bands, 17, noise);
    let mut last = [0; 2];
    let mut used = Vec::new();
    for (band, fine) in fine.iter().enumerate() {
        let mut real = *fine;
        for (own_fine, last) in real.iter_mut().zip(&mut last) {
            if band == 0 {
                *own_fine = (*own_fine).clamp(0, 15);
                own.put(*own_fine, 4);
            } else {
                let by = *own_fine - *last;
                if (-5..=3).contains(&by) && !lot.one_in(8) || !(0..=15).contains(own_fine) {
                    // (What cannot be told by itself is as near as it can be.)
                    let by = by.clamp(-5, 3);
                    *own_fine = *last + by;
                    own.code(HEAD, by);
                } else {
                    own.code(HEAD, 4);
                    own.put(*own_fine, 4);
                }
            }
            *last = *own_fine;
        }
        if real != [0, 0] {
            own.put(lot.below(2), 1);
        }
        used.push(real);
    }
    let parts: Vec<[i32; 2]> = used
        .iter()
        .map(|fine| fine.map(|fine| if fine == 0 { 0 } else { own.any(PARTS, lot) }))
        .collect();
    for ((fine, parts), before) in used.iter().zip(&parts).zip(before) {
        for ((fine, parts), last) in fine.iter().zip(parts).zip(before) {
            if *fine == 0 {
                continue;
            }
            for is_same in [false, parts & 2 != 0, parts & 1 != 0] {
                if is_same {
                    continue;
                }
                let to = if lot.one_in(3) {
                    lot.from(QUIET, 63)
                } else {
                    (*last + lot.from(-7, 7)).max(QUIET)
                };
                if (-7..=7).contains(&(to - *last)) {
                    own.code(LEVELS, to - *last);
                } else {
                    own.code(LEVELS, 8);
                    own.put(to.min(63), 6);
                }
                *last = if (-7..=7).contains(&(to - *last)) { to } else { to.min(63) };
            }
        }
    }
    for fine in used.concat() {
        match fine {
            ..=0 => {}
            1..=7 => {
                let which = lot.below(2);
                own.put(which, 1);
                let count = [12, 18, 36][usize::try_from(fine - 1).unwrap().min(2)];
                for _ in 0..count {
                    own.any(LINES[usize::try_from((fine - 1) * 2 + which).unwrap()], lot);
                }
            }
            _ => {
                for _ in 0..36 {
                    own.put(
                        lot.from(0, 2 * high(i8::try_from(fine).unwrap())),
                        u32::try_from(fine - 1).unwrap(),
                    );
                }
            }
        }
    }
    pen.put(i32::try_from(own.0.len()).unwrap(), 20);
    pen.0.append(&mut own.0);
}

/// A file of version 7, of so many frames.
fn old(lot: &mut Lot, frames: i32, bands: usize, noise: bool) -> Vec<u8> {
    let mut pen = Pen::default();
    pen.put(frames >> 16, 16);
    pen.put(frames & 0xFFFF, 16);
    // (Channels are told as sums and differences; how many bands; and nothing else.)
    pen.put(1, 2);
    pen.put(i32::try_from(bands).unwrap() - 1, 6);
    pen.put(0, 24);
    for _ in 0..3 {
        pen.put(0, 32 - 1);
        pen.put(0, 1);
    }
    pen.put(0, 8);
    let mut before = [[0; 2]; 32];
    // (Of the first frame the level must be told by itself, or counts from 0.)
    for _ in 0..frames {
        seven(lot, &mut pen, &mut before, bands, noise);
    }
    pen.put(0, 11);
    let mut file = b"MP+\x07".to_vec();
    for own in pen.bytes(4).as_chunks::<4>().0 {
        file.extend(own.iter().rev());
    }
    file
}

fn eight(
    lot: &mut Lot,
    own: &mut Pen,
    (known, before): (&mut Option<i32>, &mut [[Option<i32>; 2]; 32]),
    bands: usize,
    noise: bool,
) {
    let used = lot.from(0, i32::try_from(bands).unwrap());
    let used = if lot.one_in(8) { used } else { used.max(i32::try_from(bands).unwrap() - 2) };
    match *known {
        None => {
            own.among(used, i32::try_from(bands).unwrap() + 1);
            *before = [[None; 2]; 32];
        }
        Some(known) => own.code(BANDS_8, (used - known).rem_euclid(33)),
    }
    *known = Some(used);
    let fine = finenesses(lot, usize::try_from(used).unwrap(), 15, noise);
    let mut above = [0; 2];
    for fine in fine.iter().rev() {
        for (fine, above) in fine.iter().zip(&mut above) {
            own.code(FINE_8[usize::from(*above > 2)], (fine - *above).rem_euclid(17));
            *above = *fine;
        }
    }
    let joint: Vec<bool> =
        fine.iter().filter(|own| **own != [0, 0]).map(|_| lot.one_in(2)).collect();
    let count = joint.iter().filter(|own| **own).count();
    own.among(i32::try_from(count).unwrap(), i32::try_from(joint.len()).unwrap() + 1);
    own.choice(&joint);
    let parts: Vec<[i32; 2]> = fine
        .iter()
        .map(|fine| match fine {
            [0, 0] => [0, 0],
            [_, 0] | [0, _] => [own.any(PARTS_8[0], lot); 2],
            _ => {
                let both = own.any(PARTS_8[1], lot);
                [both >> 2, both & 3]
            }
        })
        .collect();
    for ((fine, parts), before) in fine.iter().zip(&parts).zip(before) {
        for ((fine, parts), last) in fine.iter().zip(parts).zip(before) {
            if *fine == 0 {
                continue;
            }
            for (is_same, is_first) in
                [(false, true), (parts & 2 != 0, false), (parts & 1 != 0, false)]
            {
                if is_same {
                    continue;
                }
                let near = last.unwrap_or(40) + lot.from(-9, 9);
                let mut to = if lot.one_in(4) { lot.from(QUIET, 120) } else { near };
                to = to.clamp(QUIET, 120);
                let (codes, most) = if is_first { (LEVELS_8[1], 64) } else { (LEVELS_8[0], 31) };
                if let Some(last) = *last {
                    let mut by = (to - last + 25) & 127;
                    if by == 31 && !is_first {
                        // (That is told otherwise: as the same.)
                        (by, to) = (by + 1, to + 1);
                    }
                    own.code(codes, if by < 64 { by } else { most });
                    if by >= 64 {
                        own.put(by - 64, 6);
                    }
                } else {
                    own.put(to + 6, 7);
                }
                *last = Some(to);
            }
        }
    }
    for fine in fine.concat() {
        lines(lot, own, fine);
    }
}

fn lines(lot: &mut Lot, own: &mut Pen, fine: i32) {
    /// Above what the second table is used.
    const LOUD: [i32; 9] = [0, 0, 3, 0, 0, 1, 3, 4, 8];
    let which = usize::try_from(fine.max(0)).unwrap();
    let most = LOUD.get(which).copied().unwrap_or(0);
    let mut last = 2 * most;
    match fine {
        ..=0 => {}
        1 => {
            for _ in 0..2 {
                let often = lot.from(1, 6);
                let taken: Vec<bool> = (0..18).map(|_| lot.from(0, 6) < often).collect();
                let count = taken.iter().filter(|own| **own).count();
                own.code(ONES_8, i32::try_from(count).unwrap());
                own.choice(&taken);
                own.put(lot.below(1 << count), u32::try_from(count).unwrap());
            }
        }
        2 => {
            for _ in 0..12 {
                let what = own.any(LINES_8[usize::from(last > most)], lot);
                last =
                    last / 2 + [1, 5, 25].map(|by| (what / by % 5 - 2).abs()).iter().sum::<i32>();
            }
        }
        3 | 4 => {
            for _ in 0..18 {
                own.any(LINES_8[which - 1], lot);
            }
        }
        5..=8 => {
            for _ in 0..36 {
                let table = 4 + 2 * (which - 5) + usize::from(last > most);
                last = last / 2 + own.any(LINES_8[table], lot).abs();
            }
        }
        _ => {
            for _ in 0..36 {
                own.any(HIGH_8, lot);
                let count = u32::try_from(fine - 9).unwrap();
                own.put(lot.below(1 << count), count);
            }
        }
    }
}

/// A number of seven bits a byte.
fn number(own: usize) -> Vec<u8> {
    let own = u32::try_from(own).unwrap();
    let up = |at: u32| u8::try_from(own >> (7 * at) & 127).unwrap() | if at > 0 { 128 } else { 0 };
    (0..4).rev().map(up).collect()
}

fn block(name: [u8; 2], own: &[u8]) -> Vec<u8> {
    [&name[..], &number(own.len() + 6), own].concat()
}

/// CRC-32.
fn sum(own: &[u8]) -> u32 {
    !own.iter().fold(!0u32, |sum, own| {
        (0..8).fold(sum ^ u32::from(*own), |sum, _| {
            sum >> 1 ^ if sum & 1 == 1 { 0xEDB8_8320 } else { 0 }
        })
    })
}

/// A file of version 8, of so many packets of `4^power` frames each.
fn new(lot: &mut Lot, packets: usize, power: u8, bands: usize, noise: bool) -> Vec<u8> {
    let frames = 1usize << (2 * power);
    let samples = packets * frames * FRAME - usize::try_from(DELAY).unwrap();
    let mut head = vec![8];
    head.extend(number(samples));
    head.push(0);
    head.push(u8::try_from(bands).unwrap() - 2);
    head.push(0b1_1000 | power);
    let head = [&sum(&head).to_be_bytes()[..], &head].concat();
    let mut file = [&b"MPCK"[..], &block(*b"SH", &head)].concat();
    let mut before = [[None; 2]; 32];
    for _ in 0..packets {
        let (mut known, mut own) = (None, Pen::default());
        for _ in 0..frames {
            eight(lot, &mut own, (&mut known, &mut before), bands, noise);
        }
        file.extend(block(*b"AP", &own.bytes(1)));
    }
    file.extend(block(*b"SE", b""));
    file
}

/// What a file says of itself, and its packets, as `paranoid-film` gives them.
fn packets(file: &[u8]) -> (Vec<u8>, Vec<Vec<u8>>) {
    let length = u64::try_from(file.len()).unwrap();
    let mut reader = paranoid_film::Reader::new(length, paranoid_film::Limits::default());
    while let Some(own) = reader.wants() {
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        reader.give(&file[own]).unwrap();
    }
    let own = reader.film();
    let packet = |number| {
        let place = own.sample(0, number).unwrap();
        let at = usize::try_from(place.at).unwrap();
        let bytes = &file[at..at + usize::try_from(place.size).unwrap()];
        let mut packet = Vec::new();
        own.unpack(0, number, bytes, &mut packet).unwrap();
        packet
    };
    let head = own.tracks()[0].setup(*b"priv").unwrap().to_vec();
    (head, (0..own.count(0)).map(packet).collect())
}

/// Adds what is heard in a packet; whether some of it is damaged.
fn hear(decoder: &mut Decoder, packet: &[u8], to: &mut Vec<f32>) -> bool {
    let mut is_damaged = false;
    decoder.begin(decoder.info().long);
    while let Some(own) = decoder.next(packet) {
        is_damaged |= own.is_damaged;
        to.extend_from_slice(own.samples);
    }
    is_damaged
}

/// What we hear in a file, from the first sample that comes out, which is before what is to be heard.
fn ours(file: &[u8]) -> Vec<f32> {
    let (head, packets) = packets(file);
    let mut decoder = Decoder::new(&head).unwrap();
    let mut all = Vec::new();
    for own in &packets {
        assert!(!hear(&mut decoder, own, &mut all));
    }
    all
}

fn theirs(file: &[u8], name: &str) -> Vec<f32> {
    let path = std::env::temp_dir().join(format!("paranoid-{}-{name}.mpc", std::process::id()));
    std::fs::write(&path, file).unwrap();
    let args = ["-v", "error", "-nostdin", "-i", path.to_str().unwrap(), "-f", "f32le", "-"];
    let made = Command::new("ffmpeg").args(args).output().unwrap();
    std::fs::remove_file(&path).unwrap();
    assert!(made.status.success(), "{}", made.stderr.escape_ascii());
    made.stdout.as_chunks::<4>().0.iter().map(|own| f32::from_le_bytes(*own)).collect()
}

/// How much louder the sound is than what two hear differently in it, in decibels.
fn apart(own: &[f32], other: &[f32]) -> f64 {
    let sum = |all: &mut dyn Iterator<Item = f64>| all.map(|own| own * own).sum::<f64>();
    let loud = sum(&mut other.iter().map(|own| f64::from(*own)));
    let off = sum(&mut own.iter().zip(other).map(|(a, b)| f64::from(*a) - f64::from(*b)));
    10.0 * (loud / off.max(1e-30)).log10()
}

/// All files, with what they are called.
fn files(noise: bool) -> Vec<(String, Vec<u8>)> {
    let mut all = Vec::new();
    for (bands, seed) in [(32, 1), (32, 2), (20, 3), (2, 4)] {
        let mut lot = Lot(seed);
        all.push((format!("7-{bands}-{seed}"), old(&mut lot, 60, bands, noise)));
        for power in 0..4 {
            let packets = 64 >> (2 * power);
            all.push((format!("8-{bands}-{power}"), new(&mut lot, packets, power, bands, noise)));
        }
    }
    all
}

/// (Of version 8 `FFmpeg` hears something else in some of these files than the format's own program, which hears what we do: see the next.)
#[test]
fn version_seven_is_heard_as_it_is() {
    let mut all = Vec::new();
    for (name, file) in files(false).into_iter().filter(|own| own.0.starts_with('7')) {
        let (own, other) = (ours(&file), theirs(&file, &name));
        all.push((name, own.len(), other.len(), apart(&own, &other)));
    }
    assert!(all.len() == 4 && all.iter().all(|own| own.1 == own.2 && own.3 > 60.0), "{all:#?}");
}

/// What was heard in all files on 2026-12-29, when it was the same as what the format's own program (r475) hears, to 129 dB or more.
#[test]
fn all_that_can_be_said_is_heard_as_it_was() {
    let mut all = 0u32;
    let mut loudest = 0f32;
    for (_, file) in files(true) {
        for own in ours(&file) {
            all = all.wrapping_mul(31).wrapping_add(own.to_bits());
            loudest = loudest.max(own.abs());
        }
    }
    assert_eq!((all, loudest > 0.5), (69_519_243, true));
}

#[test]
fn a_reset_is_as_new_and_who_lands_hears_the_same_soon() {
    for (name, file) in files(true) {
        let (head, packets) = packets(&file);
        let mut decoder = Decoder::new(&head).unwrap();
        let (mut first, mut second) = (Vec::new(), Vec::new());
        for own in &packets {
            assert!(!hear(&mut decoder, own, &mut first));
        }
        decoder.reset();
        for own in &packets {
            assert!(!hear(&mut decoder, own, &mut second));
        }
        assert!(first.eq(&second), "{name}");
    }
    for (name, file) in files(false) {
        let (head, packets) = packets(&file);
        let mut decoder = Decoder::new(&head).unwrap();
        let lead = if decoder.info().version == 7 { LEAD_SEVEN } else { LEAD_EIGHT };
        let lead = usize::try_from(lead).unwrap();
        let Some(from) = packets.len().checked_sub(lead + 1) else { continue };
        let whole = ours(&file);
        decoder.land();
        let mut own = Vec::new();
        for packet in &packets[from..] {
            assert!(!hear(&mut decoder, packet, &mut own));
        }
        let last = own.len() / (lead + 1);
        let (own, whole) = (&own[own.len() - last..], &whole[whole.len() - last..]);
        assert!(own.eq(whole), "{name}: {}", apart(own, whole));
    }
}

/// Who lands in version 7 does not know levels that are told as differences: that band is silent, and not as loud as if it had been 0 before.
#[test]
fn a_level_that_is_not_known_is_silent() {
    let mut own = Pen::default();
    own.put(5, 4);
    own.put(0, 4);
    own.put(0, 1);
    own.code(HEAD, 0);
    own.code(HEAD, 0);
    own.put(0, 1);
    for _ in 0..2 {
        own.code(PARTS, 3);
    }
    for _ in 0..2 {
        own.code(LEVELS, 1);
    }
    for _ in 0..2 {
        own.put(0, 1);
        for _ in 0..36 {
            own.code(LINES[8], 7);
        }
    }
    let mut packet = Pen::default();
    packet.put(0, 8);
    packet.put(i32::try_from(own.0.len()).unwrap(), 20);
    packet.0.extend(own.0);
    let packet = packet.bytes(4);
    let (head, _) = packets(&old(&mut Lot(1), 1, 2, false));
    let mut decoder = Decoder::new(&head).unwrap();
    let mut loudest = |is_new: bool| {
        if is_new {
            decoder.reset();
        } else {
            decoder.land();
        }
        let mut all = Vec::new();
        assert!(!hear(&mut decoder, &packet, &mut all));
        all.iter().fold(0f32, |most, own| most.max(own.abs()))
    };
    assert!(loudest(true) > 0.1);
    assert!(loudest(false) < 1e-6);
}

#[test]
fn damage_is_told_and_time_goes_on() {
    for (name, file) in files(false) {
        let (head, packets) = packets(&file);
        let mut decoder = Decoder::new(&head).unwrap();
        let info = *decoder.info();
        let packet = &packets[0];
        let mut all = Vec::new();
        // Cut off, and nothing at all.
        for long in [packet.len() / 2, 1, 0] {
            all.clear();
            assert!(hear(&mut decoder, &packet[..long], &mut all), "{name} {long}");
            assert_eq!(all.len(), usize::try_from(info.long).unwrap() * info.channels);
        }
        // The next one is heard again.
        assert!(!hear(&mut decoder, packet, &mut all));
        // Fewer samples than a frame has, and none.
        decoder.begin(5);
        assert_eq!(decoder.next(packet).unwrap().samples.len(), 10);
        assert_eq!(decoder.next(packet), None);
    }
}

#[test]
fn heads_that_make_no_sense() {
    let (seven, eight) =
        (packets(&old(&mut Lot(1), 1, 2, false)).0, packets(&new(&mut Lot(1), 1, 0, 2, false)).0);
    for own in [&seven, &eight] {
        assert!(Info::new(own).is_ok());
        for long in 0..own.len().min(12) {
            assert!(Info::new(&own[..long]).is_err(), "{long}");
        }
    }
    let changed = |own: &[u8], at: usize, to: u8| {
        let mut own = own.to_vec();
        own[at] = to;
        Info::new(&own).is_ok()
    };
    // Versions, one band, and 63; then a rate that there is not, 33 bands, and three channels.
    assert!(!changed(&seven, 3, 8) && !changed(&seven, 11, 0) && !changed(&seven, 11, 63));
    let last = eight.len() - 1;
    assert!(!changed(&eight, 0, 7) && !changed(&eight, last - 1, 0x80));
    assert!(!changed(&eight, last - 1, 31) && !changed(&eight, last, 0x20));
}

/// Writes all files for the format's own program, if a folder is named.
#[test]
fn files_for_the_formats_own_program() {
    let Ok(folder) = std::env::var("MUSEPACK_FILES") else { return };
    for (name, file) in files(true) {
        std::fs::write(format!("{folder}/{name}.mpc"), file).unwrap();
    }
}
