//! Streams of WMA Pro by lot, against what `FFmpeg` hears in them. (It has no encoder of it: how these are written is in `made/pro.rs`.)
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

mod made;
#[path = "made/packed.rs"]
mod packed;
#[path = "made/writer.rs"]
mod writer;

/// What the codes that the crate has are made of. (The files of codes are taken as they are.)
mod book {
    pub(crate) type Code = (u8, [u16; 2]);
    pub(crate) const END: [u16; 2] = [0, 0];
    pub(crate) const ESCAPE: [u16; 2] = [1, 0];
}
#[path = "../src/pro_codes.rs"]
mod pro_codes;

use made::{Lot, Stream, heard};
use packed::Plan;
use paranoid_wma::{Decoder, Error, Format, PRO};
use writer::drawn;

/// How much a sample may be off, of the loudest near it. (Both round in their own way.)
const OFF: f32 = 2e-5;

fn plan() -> Plan {
    Plan {
        channels: 2,
        speakers: 0,
        rate: 44_100,
        deep: 16,
        flags: 0x40,
        long: 2048,
        align: 6000,
        frames: 12,
        has_cuts: true,
    }
}

/// The first sample that is off by more than it may be, of those around it.
fn wrong(own: &[f32], wanted: &[f32]) -> Option<(usize, f32, f32)> {
    const NEAR: usize = 4096;
    for (at, (own, wanted)) in own.chunks(NEAR).zip(wanted.chunks(NEAR)).enumerate() {
        let most = wanted.iter().fold(1e-3f32, |most, own| most.max(own.abs()));
        let found =
            own.iter().zip(wanted).position(|(own, wanted)| (own - wanted).abs() > OFF * most);
        if let Some(found) = found {
            return Some((at * NEAR + found, own[found], wanted[found]));
        }
    }
    None
}

/// Writes a stream, and hears it as `FFmpeg` does. How many samples of a channel there were.
fn same(name: &str, lot: u32, plan: &Plan) -> usize {
    let stream = drawn(&mut Lot(lot), plan);
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    assert_eq!(
        (decoder.channels(), decoder.speakers(), decoder.lead()),
        (plan.channels, plan.speakers, 0)
    );
    let mut all = Vec::new();
    for (at, own) in stream.packets().enumerate() {
        let own = decoder.frame(own).unwrap();
        assert!(!own.is_damaged && !own.is_partial, "{name}: {at}");
        all.extend_from_slice(own.samples);
    }
    all.extend_from_slice(decoder.finish().unwrap().samples);
    let wanted = heard(name, &stream);
    // (The end is not the same: `FFmpeg` does not always hand it on.)
    assert!(all.len() >= wanted.len(), "{name}: {} of {}", all.len(), wanted.len());
    assert_eq!(wrong(&all, &wanted), None, "{name}");
    assert!(wanted.iter().any(|own| own.abs() > 1e-3), "{name} is silent");
    wanted.len() / plan.channels
}

#[test]
fn all_rates_and_lengths() {
    let mut lot = 1;
    for (rate, long) in [
        (8000, 512),
        (16_000, 512),
        (22_050, 1024),
        (32_000, 2048),
        (48_000, 2048),
        (96_000, 4096),
        (192_000, 8192),
    ] {
        for (way, long) in [(0, long), (2, long * 2), (4, long / 2), (6, long / 4)] {
            if !(128..=8192).contains(&long) {
                continue;
            }
            lot += 1;
            let own = Plan { rate, long, flags: 0x40 | way | 8, align: 12_000, ..plan() };
            assert!(same(&format!("rate-{rate}-{long}"), lot, &own) > 6 * long);
        }
    }
    assert_eq!(lot, 28);
}

#[test]
fn all_divisions_and_channels() {
    for halved in 0..=5u16 {
        for channels in 1..=8 {
            let own = Plan { channels, flags: 0x40 | halved << 3, align: 30_000, ..plan() };
            let lot = 100 + u32::from(halved) * 8 + u32::try_from(channels).unwrap();
            same(&format!("parts-{halved}-{channels}"), lot, &own);
        }
    }
}

#[test]
fn what_frames_can_have() {
    for (at, flags) in (0..).zip([0x40, 0xC0, 0, 0x80, 0x10, 0x98]) {
        for (deep, speakers) in [(16, 0x3), (24, 0x30), (20, 0)] {
            let own = Plan { deep, speakers, flags, frames: 60, align: 1500, ..plan() };
            same(&format!("has-{flags}-{deep}"), 300 + at, &own);
        }
    }
}

#[test]
fn from_any_packet_on() {
    let stream = drawn(
        &mut Lot(7),
        &Plan { frames: 150, flags: 0x50, has_cuts: false, align: 1500, ..plan() },
    );
    let packets: Vec<&[u8]> = stream.packets().collect();
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    let mut all = Vec::new();
    for (at, own) in packets.iter().enumerate() {
        // (Bits of a frame that began before: they come after six others, and are as many as 14.)
        let before = u32::from_be_bytes(*own.first_chunk().unwrap()) << 6 >> 18;
        let own = decoder.frame(own).unwrap();
        // All is a frame later than its time, for frames overlap; and one that began before is before the packet's time. The first cuts that off.
        let early = if at == 0 { 0 } else { 2048 + if before > 0 { 2048 } else { 0 } };
        assert_eq!(own.early, early, "{at}");
        all.push((own.samples.to_vec(), own.early));
    }
    assert!(packets.len() > 8);
    for from in 1..packets.len() - 2 {
        decoder.reset();
        // What began before is silent, and as long as it was: so the times are right.
        for (at, (own, (wanted, early))) in packets.iter().zip(&all).skip(from).enumerate() {
            let own = decoder.frame(own).unwrap();
            assert_eq!(own.early, *early, "{from} {at}");
            assert!(!own.is_damaged);
            assert_eq!(own.samples.len(), wanted.len(), "{from} {at}");
            if at >= 2 {
                assert_eq!(wrong(own.samples, wanted), None, "{from} {at}");
            }
        }
    }
}

#[test]
fn what_is_damaged_is_silent_and_as_long() {
    let stream = drawn(&mut Lot(8), &Plan { frames: 150, align: 1500, ..plan() });
    let packets: Vec<&[u8]> = stream.packets().collect();
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    let all: Vec<Vec<f32>> =
        packets.iter().map(|own| decoder.frame(own).unwrap().samples.to_vec()).collect();
    // (Bits somewhere in a packet: mostly within a frame, but where a frame says how long it is, those after it in the packet are lost too.)
    let (mut same, mut damaged) = (0, 0);
    for place in 0..40 {
        decoder.reset();
        for (at, (own, wanted)) in packets.iter().zip(&all).enumerate() {
            let mut own = own.to_vec();
            if at == 3 {
                own[place * 35 + 20..][..4].fill(0xFF);
            }
            let own = decoder.frame(&own).unwrap();
            assert!(own.samples.len() <= wanted.len(), "{place} {at}");
            assert!(at < 6 || own.samples == wanted.as_slice(), "{place} {at}");
            same += usize::from((3..5).contains(&at) && own.samples.len() == wanted.len());
            damaged += usize::from(own.is_damaged);
        }
    }
    assert!(same > 60 && damaged >= 8, "{same} {damaged}");
    // A packet that is missing is seen by the number of the next.
    decoder.reset();
    decoder.frame(packets[0]).unwrap();
    assert!(!decoder.frame(packets[1]).unwrap().is_damaged);
    assert!(decoder.frame(packets[3]).unwrap().is_damaged);
    assert!(!decoder.frame(packets[4]).unwrap().is_damaged);
    let own = decoder.frame(&[]).unwrap();
    assert!(own.is_damaged && own.samples.len() == 2 * 2048);
}

/// The last packet of some files says that more is to come than it has: but the frame in it is whole.
#[test]
fn the_last_packet_can_be_wrong() {
    let mut stream =
        drawn(&mut Lot(8), &Plan { frames: 150, align: 1500, has_cuts: false, ..plan() });
    let heard = |stream: &Stream| {
        let mut decoder = Decoder::new(&stream.format()).unwrap();
        let mut all = Vec::new();
        for own in stream.packets() {
            all.push(decoder.frame(own).unwrap().samples.to_vec());
        }
        all
    };
    let before = heard(&stream);
    let last = stream.data.len() - stream.align;
    // (All 14 bits that say how much there is of the frame that began before.)
    stream.data[last] |= 0x03;
    stream.data[last + 1] = 0xFF;
    stream.data[last + 2] |= 0xF0;
    let after = heard(&stream);
    let (last, rest) = after.split_last().unwrap();
    assert_eq!(rest, &before[..rest.len()]);
    assert_eq!(last[..], before[rest.len()][..2 * 2048]);
}

#[test]
fn what_nobody_knows_is_told() {
    let mut stream = drawn(&mut Lot(9), &Plan { frames: 150, ..plan() });
    // The frames of the lot have some bits that nobody knows: they are sound if the stream says that it is of version 10.
    stream.extra[16] |= 1;
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    let told: Vec<bool> =
        stream.packets().map(|own| decoder.frame(own).unwrap().is_partial).collect();
    assert!(told.contains(&true), "{told:?}");
    // Where frames do not say how long they are, those of the last packet are heard at the end.
    let mut stream = drawn(&mut Lot(9), &Plan { frames: 25, flags: 0, align: 50_000, ..plan() });
    stream.extra[16] |= 1;
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    assert_eq!(stream.packets().count(), 1);
    assert!(!decoder.frame(&stream.data).unwrap().is_partial);
    let own = decoder.finish().unwrap();
    assert!(own.is_partial && !own.is_damaged && own.samples.len() > 20 * 4096);
}

#[test]
fn what_is_not_known_has_no_decoder() {
    let mut extra = [0; 18];
    extra[0] = 16;
    let known =
        Format { tag: PRO, channels: 2, rate: 44_100, bytes: 16_000, align: 743, extra: &extra };
    assert!(Decoder::new(&known).is_ok());
    let changed = |at: usize, own: u8| {
        let mut extra = extra;
        extra[at] = own;
        extra
    };
    let mut nine = changed(3, 0xFF);
    nine[2] = 1;
    for own in [
        Format { extra: &extra[..15], ..known },
        Format { extra: &changed(0, 0), ..known },
        Format { extra: &changed(0, 33), ..known },
        // (Nine speakers; blocks halved six times; and a frame of twice the longest.)
        Format { extra: &nine, ..known },
        Format { extra: &changed(14, 6 << 3), ..known },
        Format { extra: &changed(14, 2), rate: 192_000, ..known },
        Format { channels: 0, ..known },
        Format { channels: 9, ..known },
        Format { rate: 0, ..known },
        Format { align: 0, ..known },
        Format { tag: 0x0A, ..known },
    ] {
        assert_eq!(Decoder::new(&own).unwrap_err(), Error::Unknown, "{own:?}");
    }
}
