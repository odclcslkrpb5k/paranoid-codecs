//! Streams of WMA Lossless by lot, against what `FFmpeg` hears in them: bit for bit. (How they are written is in `made/whole.rs`.)
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

mod made;
#[path = "made/packed.rs"]
mod packed;
#[path = "made/whole.rs"]
mod whole;

use made::{Lot, Stream, heard};
use packed::Plan;
use paranoid_wma::{Decoder, Error, Format, LOSSLESS};
use whole::{Unknown, drawn, drawn_with};

fn plan() -> Plan {
    Plan {
        channels: 2,
        speakers: 0,
        rate: 44_100,
        deep: 16,
        flags: 0x20,
        long: 2048,
        align: 13_375,
        frames: 16,
        has_cuts: true,
    }
}

/// The sound of each packet, and of the end.
fn sound(stream: &Stream) -> Vec<Vec<f32>> {
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    let mut all = Vec::new();
    for (at, own) in stream.packets().enumerate() {
        let own = decoder.frame(own).unwrap();
        assert!(!own.is_damaged && !own.is_partial, "{at}");
        all.push(own.samples.to_vec());
    }
    let own = decoder.finish().unwrap();
    assert!(!own.is_damaged && !own.is_partial, "at the end, of {}", all.len());
    all.push(own.samples.to_vec());
    all
}

/// Writes a stream, and hears it as `FFmpeg` does.
fn same(name: &str, lot: u32, plan: &Plan) {
    let stream = drawn(&mut Lot(lot), plan);
    let decoder = Decoder::new(&stream.format()).unwrap();
    assert_eq!(
        (decoder.channels(), decoder.speakers(), decoder.lead()),
        (plan.channels, plan.speakers, 0)
    );
    let own = sound(&stream).concat();
    let wanted = heard(name, &stream);
    let long = plan.long * plan.channels;
    assert!(own.len() <= plan.frames * long && own.len() > (plan.frames - 1) * long);
    let at = own.iter().zip(&wanted).position(|(own, wanted)| (own - wanted).abs() > 0.0);
    assert_eq!(at.map(|at| (at, own[at], wanted[at])), None, "{name}: of {}", own.len());
    assert_eq!(own.len(), wanted.len(), "{name}");
    assert!(own.iter().filter(|own| own.abs() > 1e-4).count() > own.len() / 20, "{name} is silent");
}

#[test]
fn all_rates_and_lengths() {
    let mut lot = 1;
    for (rate, long) in
        [(8000, 512), (22_050, 1024), (48_000, 2048), (96_000, 4096), (192_000, 8192)]
    {
        for (way, long) in [(0, long), (2, long * 2), (4, long / 2), (6, long / 4)] {
            lot += 1;
            for flags in [0x28, 0x128] {
                let own =
                    Plan { rate, long, flags: flags | way, align: 32_768, frames: 9, ..plan() };
                if long > 8192 {
                    // (`FFmpeg` has no room for packets that have such frames.)
                    let stream = drawn(&mut Lot(lot), &Plan { align: 65_535, ..own });
                    assert!(sound(&stream).concat().len() > 8 * 2 * long);
                    continue;
                }
                same(&format!("rate-{rate}-{long}-{flags}"), lot, &own);
            }
        }
    }
}

#[test]
fn all_channels_and_divisions() {
    for channels in 1..=8 {
        for (at, deep) in (0..).zip([16, 24]) {
            for halved in 0..=5u16 {
                let flags = halved << 3 | if channels % 2 == 0 { 0x100 } else { 0 };
                let own = Plan {
                    channels,
                    deep,
                    flags,
                    align: (channels * 16_384).min(65_535),
                    frames: 6,
                    ..plan()
                };
                let lot = 100 + u32::from(halved) * 20 + u32::try_from(channels).unwrap() * 2 + at;
                same(&format!("parts-{halved}-{channels}-{deep}"), lot, &own);
            }
        }
    }
}

#[test]
fn what_frames_can_have() {
    for (at, flags) in (0..).zip([0x20, 0x60, 0xA0, 0xE0, 0x120, 0x160, 0x1A0, 0x1E0]) {
        for (deep, speakers) in [(16, 0x3), (24, 0x30), (24, 0)] {
            let own = Plan { deep, speakers, flags, frames: 60, align: 30_000, ..plan() };
            same(&format!("has-{flags}-{deep}-{speakers}"), 300 + at, &own);
        }
    }
}

/// Some files have no block that begins anew, for all of their samples are told as they are.
#[test]
fn nothing_but_plain_samples() {
    for flags in [0x20, 0x1A0] {
        let plan = Plan { frames: 9, flags, has_cuts: false, ..plan() };
        let stream = drawn_with(&mut Lot(5), &plan, Unknown::Plain);
        let own = sound(&stream).concat();
        assert_eq!(own.len(), 9 * 2 * 2048);
        assert_eq!(own, heard(&format!("plain-{flags}"), &stream));
    }
}

/// Where decoding can begin is told; and `early` says when what it brings is to be heard.
#[test]
fn from_any_packet_on() {
    for flags in [0x20, 0x60] {
        let plan = Plan { frames: 250, flags, has_cuts: false, ..plan() };
        let stream = drawn(&mut Lot(7), &plan);
        let packets: Vec<&[u8]> = stream.packets().collect();
        let mut decoder = Decoder::new(&stream.format()).unwrap();
        // (The time of a packet is what was handed on before, and what of it was early.)
        let (mut all, mut times) = (Vec::new(), Vec::new());
        for own in &packets {
            let own = decoder.frame(own).unwrap();
            times.push(all.len() / 2 + own.early);
            all.extend_from_slice(own.samples);
        }
        assert!(times.iter().zip(&times[1..]).all(|(one, other)| one < other));
        let mut begun = 0;
        for from in 1..packets.len() - 6 {
            decoder.reset();
            let mut is_right = false;
            for (at, own) in packets.iter().enumerate().skip(from).take(6) {
                let begins = decoder.begins(own);
                let own = decoder.frame(own).unwrap();
                assert!(!own.is_damaged, "{from} {at}");
                let start = times[at] - own.early;
                for (at, (own, wanted)) in own.samples.iter().zip(&all[start * 2..]).enumerate() {
                    // (Silence is what is not there yet.)
                    let is_same = (own - wanted).abs() <= 0.0;
                    assert!(
                        is_same || (*own == 0.0 && !(is_right && at / 2 >= 2048)),
                        "{from} {at}"
                    );
                }
                is_right |= begins;
            }
            begun += usize::from(is_right);
        }
        assert!(begun > 10, "{begun}");
    }
}

#[test]
fn what_is_damaged_is_silent_until_it_begins_anew() {
    let plan = Plan { frames: 120, flags: 0x60, align: 30_000, has_cuts: false, ..plan() };
    let stream = drawn(&mut Lot(8), &plan);
    let packets: Vec<&[u8]> = stream.packets().collect();
    let all = sound(&stream);
    let mut decoder = Decoder::new(&stream.format()).unwrap();
    // A packet that is missing is seen by the number of the next.
    let mut damaged = Vec::new();
    for (at, own) in packets.iter().enumerate().filter(|(at, _)| *at != 6) {
        let own = decoder.frame(own).unwrap();
        damaged.push(own.is_damaged);
        assert!(own.is_damaged || own.samples == all[at] || own.samples.is_empty(), "{at}");
    }
    assert_eq!(damaged.iter().position(|own| *own), Some(6));
    let end = damaged.iter().rposition(|own| *own).unwrap();
    assert!(end < 14, "{damaged:?}");
    // And one that is empty is lost.
    decoder.reset();
    assert!(!decoder.frame(packets[0]).unwrap().is_damaged);
    let own = decoder.frame(&[]).unwrap();
    assert!(
        own.is_damaged && own.samples.iter().all(|own| *own == 0.0) && own.samples.len() == 4096
    );
}

/// Numbers told in another way, and a further filter: nobody has published either.
#[test]
fn what_nobody_knows_is_told() {
    for (unknown, flags) in
        [(Unknown::Numbers, 0x40), (Unknown::Filter, 0x140), (Unknown::Filter, 0x100)]
    {
        let plan = Plan { flags, frames: 100, has_cuts: false, ..plan() };
        let stream = drawn_with(&mut Lot(9), &plan, unknown);
        let mut decoder = Decoder::new(&stream.format()).unwrap();
        let mut told = Vec::new();
        for own in stream.packets() {
            let own = decoder.frame(own).unwrap();
            told.push(own.is_partial);
            // (Not what is wrong: silence.)
            assert!(!own.is_partial || own.is_damaged);
        }
        assert!(told.contains(&true) && told[..4] == [false; 4], "{told:?}");
    }
}

#[test]
fn what_is_not_known_has_no_decoder() {
    let mut extra = [0; 18];
    extra[0] = 16;
    let known = Format {
        tag: LOSSLESS,
        channels: 2,
        rate: 44_100,
        bytes: 108_000,
        align: 13_375,
        extra: &extra,
    };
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
        Format { extra: &changed(0, 20), ..known },
        // (Nine speakers; and blocks halved six times.)
        Format { extra: &nine, ..known },
        Format { extra: &changed(14, 6 << 3), ..known },
        Format { channels: 0, ..known },
        Format { channels: 9, ..known },
        Format { rate: 0, ..known },
        Format { align: 0, ..known },
    ] {
        assert_eq!(Decoder::new(&own).unwrap_err(), Error::Unknown, "{own:?}");
    }
}
