//! Sound that `FFmpeg` writes, and streams by lot, against what `FFmpeg` hears in them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

mod made;

use made::{Lot, Stream, heard, written};
use paranoid_wma::{Decoder, Error, FIRST, Format, LEAD, SECOND};

/// How much a sample may be off, of the loudest near it. (Both round in their own way.)
const OFF: f32 = 2e-5;
/// The same where a curve is told by angles: `FFmpeg` takes its fourth root from a table.
const OFF_ANGLES: f32 = 2e-4;

fn read(stream: &Stream) -> Vec<f32> {
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    let mut all = Vec::new();
    for own in stream.packets() {
        let own = decoder.frame(own).unwrap();
        assert!(!own.is_damaged);
        all.extend_from_slice(own.samples);
    }
    all.extend_from_slice(decoder.finish().unwrap().samples);
    all
}

/// The first sample that is off by more than it may be, of those around it.
fn wrong(own: &[f32], wanted: &[f32], off: f32) -> Option<(usize, f32, f32)> {
    const NEAR: usize = 4096;
    for (at, (own, wanted)) in own.chunks(NEAR).zip(wanted.chunks(NEAR)).enumerate() {
        let most = wanted.iter().fold(1e-3f32, |most, own| most.max(own.abs()));
        let found =
            own.iter().zip(wanted).position(|(own, wanted)| (own - wanted).abs() > off * most);
        if let Some(found) = found {
            return Some((at * NEAR + found, own[found], wanted[found]));
        }
    }
    None
}

fn same(version: u8, channels: usize, rate: u32, bits: u32) {
    let name = format!("{version}-{channels}-{rate}-{bits}");
    let stream = written(&name, version, channels, rate, bits);
    assert_eq!(stream.tag, if version == 1 { FIRST } else { SECOND });
    let (own, wanted) = (read(&stream), heard(&name, &stream));
    assert_eq!(own.len(), wanted.len(), "{name}");
    assert_eq!(wrong(&own, &wanted, OFF), None, "{name}");
    assert!(own.len() > 50_000 * channels);
}

#[test]
fn all_rates() {
    for rate in [8000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000] {
        for version in [1, 2] {
            same(version, 2, rate, (rate * 2).max(32_000));
            same(version, 1, rate, rate.max(24_000));
        }
    }
}

#[test]
fn all_books_and_noise() {
    for bits in [24_000, 32_000, 48_000, 64_000, 96_000, 128_000, 192_000] {
        for version in [1, 2] {
            same(version, 2, 44_100, bits);
            same(version, 1, 44_100, bits);
        }
    }
}

/// A stream by lot: packets of chance bits, of which each is drawn anew until nothing in it is damaged.
fn drawn(lot: &mut Lot, mut stream: Stream) -> Stream {
    /// Packets of a stream, and how often one is drawn before the one before it is drawn anew.
    const PACKETS: usize = 12;
    const DRAWS: usize = 600;
    let has_kept = stream.extra[if stream.tag == FIRST { 2 } else { 4 }] & 2 != 0;
    let mut all = vec![(Decoder::new(&stream.format()).unwrap(), Vec::new())];
    while all.len() <= PACKETS {
        let found = (0..DRAWS).find_map(|_| {
            let mut own: Vec<u8> = (0..stream.align).map(|_| lot.next().to_le_bytes()[0]).collect();
            if has_kept {
                // (Of the frames that begin here not all fit with many.)
                own[0] = own[0] & 0xF0 | (2 + own[0] % 2);
                own[1] &= 0x1F;
            }
            if has_kept && all.len() == 1 {
                // (Nothing began before the first.)
                own[1..3].fill(0);
            }
            let mut decoder = all.last().unwrap().0.clone();
            let is_good = decoder
                .frame(&own)
                .is_ok_and(|own| !own.is_damaged && own.samples.iter().all(|own| own.abs() < 1e4));
            is_good.then_some((decoder, own))
        });
        match found {
            Some(own) => all.push(own),
            None if all.len() > 1 => drop(all.pop()),
            None => (),
        }
    }
    stream.data = all.into_iter().flat_map(|own| own.1).collect();
    stream
}

/// Streams by lot, with what these flags ask for: 1 is curves by codes, 2 frames that go on in the next packet, 4 blocks of many sizes, and 8 and
/// 16 how many.
fn lots(name: &str, tags: &[u16], flags: &[u16], off: f32) {
    let rates = [8000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000];
    let mut lot = Lot(0x1234_5678);
    let mut count = 0;
    for &tag in tags {
        for rate in rates {
            for flags in flags {
                let channels = 1 + usize::from(lot.next().is_multiple_of(2));
                let bytes = rate * [1, 2, 3][usize::try_from(lot.next() % 3).unwrap()] / 12;
                let mut extra = vec![0; if tag == FIRST { 4 } else { 10 }];
                let at = if tag == FIRST { 2 } else { 4 };
                extra[at..at + 2].copy_from_slice(&flags.to_le_bytes());
                let bytes = bytes * u32::try_from(channels).unwrap();
                let data = Vec::new();
                let stream = Stream { tag, channels, rate, bytes, align: 900, extra, data };
                let stream = drawn(&mut lot, stream);
                let name = format!("{name}-{tag}-{rate}-{flags}-{channels}-{bytes}");
                let (own, wanted) = (read(&stream), heard(&name, &stream));
                assert_eq!(own.len(), wanted.len(), "{name}");
                // (After the last block `FFmpeg` has what was there before it.)
                let end = own.len() - 2048 * channels;
                assert_eq!(wrong(&own[..end], &wanted[..end], off), None, "{name}");
                count += 1;
            }
        }
    }
    assert_eq!(count, 7 * tags.len() * flags.len());
}

#[test]
fn by_lot_blocks_of_one_size() {
    lots("one", &[FIRST, SECOND], &[1, 1], OFF);
}

/// (Of version 1 `FFmpeg` has the bands of all sizes in one place, where the last remain: nothing tells whether ours are right.)
#[test]
fn by_lot_blocks_of_many_sizes() {
    lots("many", &[SECOND], &[5, 5 + 8, 5 + 16, 5 + 24], OFF);
}

#[test]
fn by_lot_curves_by_angles() {
    lots("angles", &[FIRST, SECOND], &[0, 0], OFF_ANGLES);
    lots("angles, many", &[SECOND], &[4, 4 + 24], OFF_ANGLES);
}

#[test]
fn by_lot_frames_that_go_on() {
    lots("on", &[FIRST, SECOND], &[3, 3], OFF);
}

/// Noise too is the same again.
#[test]
fn a_decoder_that_is_reset_is_as_new() {
    let mut lot = Lot(7);
    for (tag, rate) in [(FIRST, 22_050), (SECOND, 44_100)] {
        let mut extra = vec![0; if tag == FIRST { 4 } else { 10 }];
        extra[if tag == FIRST { 2 } else { 4 }] = 1;
        let data = Vec::new();
        let stream = Stream { tag, channels: 1, rate, bytes: rate / 12, align: 900, extra, data };
        let stream = drawn(&mut lot, stream);
        let mut decoder = Decoder::new(&stream.format()).unwrap();
        let mut played = || {
            let all = stream.packets().map(|own| decoder.frame(own).unwrap().samples.to_vec());
            let all: Vec<Vec<f32>> = all.collect();
            decoder.reset();
            all
        };
        let first = played();
        assert!(first.concat().iter().any(|own| own.abs() > 1e-6));
        assert!(first == played(), "{tag}");
    }
}

#[test]
fn from_any_packet_on() {
    let stream = drawn(
        &mut Lot(99),
        Stream {
            tag: SECOND,
            channels: 2,
            rate: 44_100,
            bytes: 12_000,
            align: 900,
            extra: vec![0, 0, 0, 0, 3, 0, 0, 0, 0, 0],
            data: Vec::new(),
        },
    );
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    let packets: Vec<&[u8]> = stream.packets().collect();
    let all: Vec<Vec<f32>> =
        packets.iter().map(|own| decoder.frame(own).unwrap().samples.to_vec()).collect();
    let lead = usize::try_from(LEAD).unwrap();
    let (mut count, mut early) = (0, 0);
    for from in 0..packets.len() - lead {
        // (Where noise begins is not told: only what has none is the same.)
        decoder.reset();
        for (own, wanted) in packets.iter().zip(&all).skip(from).take(lead) {
            // (What began before is silent, and as long as it was: so the times are right.)
            let own = decoder.frame(own).unwrap();
            assert!(!own.is_damaged);
            assert_eq!(own.samples.len(), wanted.len(), "{from}");
            // (The frame that ends here, where one does: it is before the packet's time.)
            assert!(own.early == 0 || own.early == 2048, "{from}");
            early += own.early / 2048;
        }
        let own = decoder.frame(packets[from + lead]).unwrap();
        assert!(!own.is_damaged);
        assert_eq!(wrong(own.samples, &all[from + lead], OFF), None, "{from}");
        count += 1;
    }
    assert_eq!((count, early), (10, 19));
}

#[test]
fn several_packets_at_once_are_the_same() {
    let stream = written("several", 2, 2, 44_100, 96_000);
    let head = stream.head();
    let format = Format::read(&head).unwrap();
    assert_eq!(format, stream.format());
    assert_eq!(Format::read(&head[..13]), None);
    let mut decoder = Decoder::new(&format).unwrap();
    let mut all = Vec::new();
    for own in stream.data.chunks(3 * stream.align) {
        let own = decoder.frame(own).unwrap();
        assert!(!own.is_damaged);
        all.extend_from_slice(own.samples);
    }
    all.extend_from_slice(decoder.finish().unwrap().samples);
    assert_eq!(all, read(&stream));
}

#[test]
fn a_call_makes_some_minutes_at_the_most() {
    let extra = [0, 0, 0, 0, 3, 0];
    let format =
        Format { tag: SECOND, channels: 2, rate: 44_100, bytes: 16_000, align: 1, extra: &extra };
    let mut decoder = Decoder::new(&format).unwrap();
    // (Packets of a byte that all say to have 15 frames.)
    let own = decoder.frame(&vec![0x0F; 100_000]).unwrap();
    assert!(own.is_damaged);
    assert!((1 << 24..17 << 20).contains(&own.samples.len()), "{}", own.samples.len());
}

#[test]
fn what_is_damaged_is_silent_and_as_long() {
    let stream = written("damaged", 2, 2, 44_100, 128_000);
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    let packets: Vec<&[u8]> = stream.packets().collect();
    let long = decoder.frame(packets[0]).unwrap().samples.len();
    assert_eq!(long, 2 * 2048);
    decoder.frame(packets[1]).unwrap();
    for own in [&[][..], &[0xFF; 20]] {
        let own = decoder.frame(own).unwrap();
        assert!(own.is_damaged);
        assert_eq!(own.samples.len(), long);
    }
    let own = decoder.frame(&[]).unwrap();
    assert!(own.samples.iter().all(|own| *own == 0.0));
}

#[test]
fn what_is_not_known_has_no_decoder() {
    let known = Format {
        tag: SECOND,
        channels: 2,
        rate: 44_100,
        bytes: 16_000,
        align: 743,
        extra: &[0; 10],
    };
    assert!(Decoder::new(&known).is_ok());
    for own in [
        Format { tag: 0x0A, ..known },
        Format { channels: 0, ..known },
        Format { channels: 3, ..known },
        Format { rate: 0, ..known },
        Format { rate: 96_000, ..known },
        Format { align: 0, ..known },
        Format { bytes: 0, ..known },
    ] {
        assert_eq!(Decoder::new(&own).unwrap_err(), Error::Unknown);
    }
}
