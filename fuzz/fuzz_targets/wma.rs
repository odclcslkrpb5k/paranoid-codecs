//! Windows Media Audio of any bytes. Never a panic; every sample is a number, whole frames come out, and what was reset is as good as new.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_wma::{Decoder, FIRST, Format, SECOND};

/// Packets for a decoder at the most.
const PACKETS: usize = 16;

/// The sound of all packets, each frame of it whole.
fn all(decoder: &mut Decoder, packets: &[&[u8]], channels: usize) -> Vec<bool> {
    let whole = channels * decoder.lead() / 2;
    let mut told = Vec::new();
    for packet in packets {
        let Ok(own) = decoder.frame(packet) else { break };
        assert_eq!(own.samples.len() % whole, 0);
        assert!(own.samples.iter().all(|own| own.abs() < 1e6));
        told.push(own.is_damaged);
    }
    told
}

fuzz_target!(|data: &[u8]| {
    // The first bytes say the format, the rest is packets.
    let Some((&[kind, rate, more, less, flags, high, short, long], rest)) =
        data.split_first_chunk()
    else {
        return;
    };
    let rates = [8000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 12_345];
    let is_first = kind & 1 == 0;
    let extra = if is_first { vec![0, 0, flags, high] } else { vec![0, 0, 0, 0, flags, high] };
    let align = usize::from(u16::from_be_bytes([short, long]));
    let channels = 1 + usize::from(kind >> 1 & 1);
    let format = Format {
        tag: if is_first { FIRST } else { SECOND },
        channels,
        rate: rates[usize::from(rate % 8)],
        bytes: u32::from(u16::from_be_bytes([more, less])),
        align,
        extra: &extra,
    };
    let Ok(mut decoder) = Decoder::new(&format) else { return };
    let packets: Vec<&[u8]> = rest.chunks(align).take(PACKETS).collect();
    let told = all(&mut decoder, &packets, channels);
    let _last = decoder.finish();
    decoder.reset();
    assert_eq!(all(&mut decoder, &packets, channels), told);
});
