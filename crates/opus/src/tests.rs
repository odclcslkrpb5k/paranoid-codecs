//! Packets of an encoder and by lot, compared with what libopus makes of them; and those that are missing or are none.

use super::*;
use crate::made::{Lot, encoded, head, ogg, packet, theirs};
use crate::packet::Packet;
use std::path::Path;

/// The sound of all packets, and how many samples of each channel each has.
fn read(head: &[u8], packets: &[Vec<u8>]) -> (Vec<f32>, Vec<usize>) {
    let mut decoder = Decoder::new(head).unwrap();
    let count = decoder.places().len();
    let mut all = Vec::new();
    let mut sizes = Vec::new();
    for packet in packets {
        let own = decoder.frame(packet);
        assert_eq!(own.is_damaged, packet.is_empty());
        all.extend(own.samples);
        sizes.push(own.samples.len().checked_div(count).unwrap());
    }
    (all, sizes)
}

fn loudest(all: impl Iterator<Item = f32>) -> f32 {
    all.map(f32::abs).fold(0.0, f32::max)
}

/// By how much each packet's sound is off from libopus's at most, beside the loudest there is or can be.
fn off(name: &str, head: &[u8], packets: &[Vec<u8>]) -> Vec<f32> {
    let (ours, sizes) = read(head, packets);
    let packets: Vec<_> = packets.iter().cloned().zip(sizes).collect();
    let theirs = theirs(name, &ogg(head, &packets));
    assert_eq!(ours.len(), theirs.len(), "{name}");
    let channels = usize::from(head[9]);
    let mut at = 0usize;
    let mut all = Vec::new();
    for (_, size) in packets {
        let own = at..at.wrapping_add(size.wrapping_mul(channels));
        at = own.end;
        let (ours, theirs) = (&ours[own.clone()], &theirs[own]);
        let far = loudest(ours.iter().zip(theirs).map(|(one, other)| one - other));
        all.push(far / loudest(theirs.iter().copied()).max(1.0));
    }
    all
}

/// By how much the worst packet is off, in half steps of 16 bits.
fn worst(name: &str, head: &[u8], packets: &[Vec<u8>]) -> f32 {
    off(name, head, packets).into_iter().fold(0.0, f32::max) / NEAR
}

/// Whether a packet has speech of 16 kHz. Of it the `FFmpeg` at hand makes a little else: its libopus is built with neural networks.
fn is_wide(packet: &[u8]) -> bool {
    (0x40..0x80).contains(&packet[0])
}

/// Half a step of 16 bits.
const NEAR: f32 = 0.5 / 32_768.0;

/// The first byte of a packet of every kind, with one channel; and how many samples its frames have.
fn kinds() -> impl Iterator<Item = (u8, usize)> {
    (0..32u8).map(|own| {
        let first = own << 3;
        (first, Packet::read(&[first, 0], false).unwrap().samples())
    })
}

/// Any packet of this kind.
fn any(lot: &mut Lot, kind: u8, samples: usize, says_length: bool) -> Vec<u8> {
    let most = 5760usize.checked_div(samples).unwrap().min(6);
    let count = lot.below(most).wrapping_add(1);
    let size = [3, 8, 30, 90, 260][lot.below(5)];
    let is_alike = lot.below(2) == 0;
    let mut frames = Vec::new();
    for _ in 0..count {
        let size = if is_alike { size } else { lot.below(size).wrapping_add(2) };
        frames.push(lot.bytes(size));
    }
    let fill = [None, None, Some(0), Some(7), Some(254), Some(600)][lot.below(6)];
    packet(kind, &frames, fill, says_length)
}

/// Any bytes are some sound, of every kind and with one channel or two, heard with one or two.
#[test]
fn any_packets_sound_as_they_do_elsewhere() {
    let mut lot = Lot(1);
    for (kind, samples) in kinds() {
        for pair in [0, 4] {
            let own: Vec<_> = (0..12).map(|_| any(&mut lot, kind | pair, samples, false)).collect();
            for channels in [1, 2] {
                let head = head(channels, 0, 0, [0; 2], &[]);
                // (Where it is louder than can be, such speech is off by some steps there.)
                let most = if is_wide(&own[0]) { 8.0 } else { 1.0 };
                let far = worst(&format!("any-{kind}-{pair}-{channels}"), &head, &own);
                assert!(far < most, "{kind} {pair} {channels}: {far}");
            }
        }
    }
}

/// Where speech becomes music, or the other way, some sound is made by both; and it is made as if it was missing, unless the packet has it.
///
/// No standard says how, and another version of libopus makes it a little differently. So few packets may be off.
#[test]
fn one_kind_becomes_another() {
    let kinds: Vec<_> = kinds().collect();
    let (mut count, mut all) = (0usize, 0usize);
    for number in 0..16u8 {
        let mut lot = Lot(u64::from(number).wrapping_add(1));
        let mut own = Vec::new();
        while own.len() < 120 {
            let (kind, samples) = kinds[lot.below(32)];
            let pair = [0, 4][lot.below(2)];
            for _ in 0..=lot.below(4) {
                own.push(any(&mut lot, kind | pair, samples, false));
            }
        }
        let head = head((number & 1).wrapping_add(1), 0, 0, [0; 2], &[]);
        let far = off(&format!("change-{number}"), &head, &own);
        count = count.wrapping_add(far.iter().filter(|own| **own > 1e-3).count());
        all = all.wrapping_add(far.len());
        // (And none is off by much.)
        assert!(far.iter().all(|own| *own < 0.3), "{number}: {far:?}");
    }
    assert!(count.wrapping_mul(20) < all, "{count} of {all}");
}

/// What an encoder makes, in each of its ways; and where packets are missing, which their first bytes alone stand for.
#[test]
fn encoded_sound_is_as_it_is_elsewhere() {
    let settings = [
        (1, "-application voip -b:a 8k -frame_duration 60"),
        (1, "-application voip -b:a 9k -frame_duration 40"),
        (2, "-application voip -b:a 18k -frame_duration 10"),
        (1, "-application voip -b:a 24k -vbr off"),
        (2, "-application voip -b:a 40k -fec 1 -packet_loss 20"),
        (2, "-application audio -b:a 32k"),
        (2, "-application audio -b:a 64k -frame_duration 120"),
        (2, "-application audio -b:a 160k"),
        (1, "-application lowdelay -b:a 32k -frame_duration 2.5"),
        (2, "-application lowdelay -b:a 96k -frame_duration 5"),
    ];
    for (number, (channels, settings)) in (0..).zip(settings) {
        let own = encoded(channels, settings);
        let (first, packets) = own.split_first().unwrap();
        assert!(worst(&format!("coded-{number}"), first, packets) < 1.0, "{settings}");
        let mut lot = Lot(9);
        let mut left = 0usize;
        let mut some = packets.to_vec();
        for own in &mut some {
            if left == 0 && lot.below(12) == 0 {
                left = [1, 1, 2, 9][lot.below(4)];
            }
            if left > 0 {
                own.truncate(1);
                own[0] &= 0xFC;
                left = left.wrapping_sub(1);
            }
        }
        let far = off(&format!("lost-{number}"), first, &some);
        for (at, (own, far)) in some.iter().zip(far).enumerate() {
            let before = some.get(at.saturating_sub(16)..at).unwrap_or_default();
            // After a gap the libopus 1.6 of the `FFmpeg` at hand goes on otherwise than 1.5.2, but in the speech that is not wide. `gaps_end_as_they_do_elsewhere` has those packets.
            let has_other = own.len() > 1
                && (is_wide(own) || own[0] >= 0x80)
                && before.iter().any(|own| own.len() == 1);
            // Music in a gap is made of a filter for which rounding is much.
            let most = if own[0] >= 0x80 { 150.0 * NEAR } else { NEAR };
            assert!(has_other || far < most, "{settings}, with gaps, {at}: {}", far / NEAR);
        }
    }
}

/// Gaps in speech and music, and what is after them, as libopus 1.5.2 has them.
///
/// Each file has the number of channels, of packets, and of those before the ones whose sound is there; then the packets, each after its length; then the sound of 16 bits.
#[test]
fn gaps_end_as_they_do_elsewhere() {
    let all: [(&str, f32, &[u8]); 5] = [
        ("wide", 3.0, include_bytes!("../tests/gaps/wide.bin")),
        ("mixed", 3.0, include_bytes!("../tests/gaps/mixed.bin")),
        ("hybrid", 3.0, include_bytes!("../tests/gaps/hybrid.bin")),
        ("music", 3.0, include_bytes!("../tests/gaps/music.bin")),
        // (Short frames, several in a packet: then a packet that is missing altogether is made in as short ones.)
        // Its filter is one for which rounding is much: two builds of the reference are 20 half steps apart.
        ("pieces", 40.0, include_bytes!("../tests/gaps/pieces.bin")),
    ];
    for (name, most, bytes) in all {
        let (&[channels, count, before], mut rest) = bytes.split_first_chunk().unwrap();
        let mut packets = Vec::new();
        for _ in 0..count {
            let (size, more) = rest.split_first_chunk().unwrap();
            let (own, more) = more.split_at(usize::from(u16::from_le_bytes(*size)));
            packets.push(own.to_vec());
            rest = more;
        }
        let (ours, sizes) = read(&head(channels, 0, 0, [0; 2], &[]), &packets);
        let skipped = sizes.iter().take(usize::from(before)).sum::<usize>();
        let ours = &ours[skipped.wrapping_mul(usize::from(channels))..];
        let theirs = rest.as_chunks::<2>().0;
        assert_eq!(ours.len(), theirs.len(), "{name}");
        let theirs = theirs.iter().map(|own| f32::from(i16::from_le_bytes(*own)) / 32_768.0);
        let far = loudest(ours.iter().zip(theirs).map(|(one, other)| one - other));
        // (Half a step is what the 16 bits leave out.)
        assert!(far < most * NEAR, "{name}: {}", far / NEAR);
    }
}

/// Streams of several channels, some of which are silent or the same, and one of which nothing is heard of.
#[test]
fn every_channel_is_where_it_belongs() {
    let own = encoded(6, "-b:a 256k -mapping_family 1");
    let (first, rest) = own.split_first().unwrap();
    assert!(worst("six", first, rest) < 1.0);
    let six =
        [Place::Left, Place::Right, Place::Center, Place::Low, Place::BackLeft, Place::BackRight];
    assert_eq!(Decoder::new(first).unwrap().places(), six);
    let own = encoded(8, "-b:a 300k -mapping_family 1");
    let (first, rest) = own.split_first().unwrap();
    assert!(worst("eight", first, rest) < 1.0);
    let mut lot = Lot(77);
    let kinds: Vec<_> = kinds().collect();
    // Three streams, the first of two channels: their channels are 0 to 3.
    let twenty: Vec<_> = kinds.iter().filter(|own| own.1 == 960 && !is_wide(&[own.0])).collect();
    // (`FFmpeg` changes the second and third even where channels have no places: so those two are the same there.)
    for (number, family, places) in [(0, 255, [3, 1, 1, 255, 0]), (1, 1, [2, 0, 1, 3, 0])] {
        let kinds: Vec<_> = (0..3).map(|_| twenty[lot.below(twenty.len())].0).collect();
        let mut own = Vec::new();
        for _ in 0..40 {
            let mut all = Vec::new();
            for (stream, kind) in kinds.iter().enumerate() {
                let pair = if stream == 0 { [0, 4][lot.below(2)] } else { 0 };
                let size = lot.below(80).wrapping_add(2);
                all.extend(packet(kind | pair, &[lot.bytes(size)], None, stream < 2));
            }
            own.push(all);
        }
        let head = head(5, -512, family, [3, 1], &places);
        let far = worst(&format!("three-{number}"), &head, &own);
        assert!(far < 1.0, "{number}: {far}");
    }
}

/// What a file says of its stream, as Ogg and as MP4 have it; and what is no such thing.
#[test]
fn heads_are_read() {
    let mut own = head(2, 0, 0, [0; 2], &[]);
    own[10..12].copy_from_slice(&312u16.to_le_bytes());
    assert_eq!(Decoder::new(&own).unwrap().skipped(), 312);
    assert_eq!(Decoder::new(&own).unwrap().places(), [Place::Left, Place::Right]);
    let mp4 = [0, 1, 1, 56, 0, 0, 0xBB, 0x80, 0xFA, 0, 0];
    let mut quiet = Decoder::new(&mp4).unwrap();
    assert_eq!((quiet.skipped(), quiet.places()), (312, &[Place::Center][..]));
    // (0xFA00 is 6 dB less.)
    let packet = Lot(4).bytes(100);
    let packet = [&[0xF8], &packet[..]].concat();
    let loud = loudest(Decoder::plain(false).unwrap().frame(&packet).samples.iter().copied());
    let quiet = loudest(quiet.frame(&packet).samples.iter().copied());
    assert!((quiet / loud - 0.501).abs() < 0.001);
    for (own, places) in [
        ([1, 1], &[0, 2][..]),
        ([0, 0], &[255, 255]),
        ([1, 2], &[0, 0]),
        ([200, 60], &[0, 0]),
        ([1, 1], &[0]),
    ] {
        assert_eq!(Decoder::new(&head(2, 0, 255, own, places)).err(), Some(Error::Unknown));
    }
    for (channels, family) in [(0, 0), (3, 0), (9, 1), (0, 255), (2, 77)] {
        let own = head(channels, 0, family, [1, 0], &[0; 9]);
        assert_eq!(Decoder::new(&own).err(), Some(Error::Unknown), "{channels} {family}");
    }
    assert!(Decoder::new(&[]).is_err() && Decoder::new(b"OpusHead\x10").is_err());
}

/// Packets that are none sound as long as the last one, and are told.
#[test]
fn what_cannot_be_read_is_told() {
    let own = encoded(2, "-b:a 64k -frame_duration 40");
    let mut decoder = Decoder::new(&own[0]).unwrap();
    // (Before any sound there is silence.)
    let none = decoder.frame(&[]);
    assert!(none.is_damaged && none.samples == [0.0; 2 * 960]);
    assert_eq!(decoder.frame(&own[1]).samples.len(), 2 * 1920);
    let kind = own[1][0] & 0xFC;
    let long = packet(kind, &[vec![1; 1276]], None, false);
    // (More than 120 ms.)
    let many = [kind | 3, 49];
    let odd = [kind | 1, 1, 2, 3];
    let short = [kind | 2, 9, 3];
    let filled = [kind | 3, 65, 200, 1];
    for bad in [&[][..], &long, &many, &[kind | 3, 0], &[kind | 3], &odd, &short, &filled] {
        for packet in &own[2..6] {
            assert!(!decoder.frame(packet).is_damaged);
        }
        let made = decoder.frame(bad);
        assert!(made.is_damaged && made.samples.len() == 2 * 1920);
        assert!(made.samples.iter().all(|own| own.abs() < 1.0));
    }
    // (Of several streams all must be as long.)
    let two = head(2, 0, 255, [2, 0], &[0, 1]);
    let long = packet(0xF8, &[vec![7; 9]], None, true);
    let other = packet(0xF0, &[vec![7; 9]], None, false);
    assert!(Decoder::new(&two).unwrap().frame(&[long.clone(), other].concat()).is_damaged);
    assert!(Decoder::new(&two).unwrap().frame(&long).is_damaged);
}

/// A decoder that begins 80 ms earlier has the same sound, all but what cannot be heard; and one that is reset is as good as new.
#[test]
fn a_seek_needs_no_more_than_its_lead() {
    for settings in ["-application voip -b:a 20k", "-b:a 96k", "-b:a 32k"] {
        let own = encoded(1, settings);
        let whole = read(&own[0], &own[1..]).0;
        let from = 60usize;
        let lead = usize::try_from(LEAD).unwrap().checked_div(960).unwrap();
        let mut decoder = Decoder::new(&own[0]).unwrap();
        let some = own[1..].get(from.wrapping_sub(lead)..).unwrap();
        for _ in 0..2 {
            decoder.reset();
            let mut all = Vec::new();
            for packet in some {
                all.extend(decoder.frame(packet).samples);
            }
            let ours = all.iter().skip(960usize.wrapping_mul(lead));
            let theirs = whole.iter().skip(960usize.wrapping_mul(from));
            let far = loudest(ours.zip(theirs).map(|(one, other)| one - other));
            assert!(far < 0.03, "{settings}: {far}");
        }
        let mut new = Decoder::new(&own[0]).unwrap();
        decoder.reset();
        for packet in some {
            assert_eq!(new.frame(packet), decoder.frame(packet));
        }
    }
}

/// The packets of RFC 8251's vectors, each with where the range decoder is to end.
fn listed(bytes: &[u8]) -> Vec<(u32, &[u8])> {
    let mut rest = bytes;
    let mut all = Vec::new();
    while let Some(([a, b, c, d, e, f, g, h], more)) = rest.split_first_chunk() {
        let size = usize::try_from(u32::from_be_bytes([*a, *b, *c, *d])).unwrap();
        all.push((u32::from_be_bytes([*e, *f, *g, *h]), more.get(..size).unwrap()));
        rest = more.get(size..).unwrap();
    }
    all
}

/// Of the vectors in the folder that `OPUS_VECTORS` names: where the range decoder ends, and the sound.
///
/// Others can be there too, made by hand: where a packet's range is 0 it is not checked.
/// Their `.dec` files are of two channels. The sound of one is held against what the reference made of them, if that is there as `NN.1`.
#[test]
#[ignore = "needs the vectors of RFC 8251, which are 70 MB"]
#[expect(
    clippy::disallowed_methods,
    clippy::print_stdout,
    reason = "it is run by hand, with files that are not here"
)]
fn vectors_are_as_the_standard_has_them() {
    let folder = std::env::var("OPUS_VECTORS").unwrap();
    let mut is_well = true;
    for vector in 1..=99 {
        for (is_pair, end) in [(true, ".dec"), (false, ".1")] {
            let get = |end: &str| {
                std::fs::read(Path::new(&folder).join(format!("testvector{vector:02}{end}")))
            };
            let Ok(bytes) = get(".bit") else { continue };
            let Ok(sound) = get(end) else { continue };
            let sound: Vec<i16> =
                sound.as_chunks::<2>().0.iter().map(|own| i16::from_le_bytes(*own)).collect();
            let mut told = sound.iter();
            let mut decoder = Decoder::plain(is_pair).unwrap();
            let mut far = Vec::new();
            for (at, (range, packet)) in listed(&bytes).into_iter().enumerate() {
                let frame = decoder.frame(packet);
                assert!(
                    frame.is_damaged == packet.is_empty(),
                    "{vector}, packet {at}: {:?}",
                    packet.get(..4)
                );
                let samples = frame.samples.to_vec();
                if range != 0 && decoder.range != range {
                    println!("{vector:02}{end}, packet {at}: ends elsewhere");
                    is_well = false;
                }
                let (mut most, mut peak) = (0.0f32, 0.0f32);
                for own in samples {
                    let told = f32::from(*told.next().unwrap_or_else(|| {
                        panic!("{vector}{end}, packet {at} of {}", listed(&bytes).len())
                    }));
                    let own = own.clamp(-1.0, 32_767.0 / 32_768.0);
                    most = most.max((own * 32_768.0 - told).abs());
                    peak = peak.max(own.abs());
                }
                if most > 2.0 {
                    far.push((at, packet.first().copied(), packet.len(), most, peak));
                }
            }
            assert!(told.next().is_none());
            println!("{vector:02}{end}: {} packets off", far.len());
            for own in &far {
                println!("    {own:?}");
            }
            is_well &= far.is_empty();
        }
    }
    assert!(is_well);
}
