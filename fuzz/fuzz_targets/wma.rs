//! Windows Media Audio of any bytes. Never a panic; every sample is a number, whole times come out, and what was reset is as good as new.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_wma::{Decoder, FIRST, Format, PRO, SECOND};

/// Packets for a decoder at the most.
const PACKETS: usize = 16;

/// Which packets of all are damaged, or have something that nobody knows; and how much sound each has.
fn all(decoder: &mut Decoder, packets: &[&[u8]]) -> Vec<(bool, bool, usize)> {
    // (Of versions 1 and 2 whole frames.)
    let whole = decoder.channels() * (decoder.lead() / 2).max(1);
    let mut told = Vec::new();
    for packet in packets {
        let Ok(own) = decoder.frame(packet) else { break };
        assert_eq!(own.samples.len() % whole, 0);
        assert!(own.samples.iter().all(|own| own.abs() < 1e6));
        told.push((own.is_damaged, own.is_partial, own.samples.len()));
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
    let rates = [8000, 11_025, 16_000, 22_050, 32_000, 44_100, 48_000, 12_345, 96_000, 192_000];
    let (tag, extra, channels) = match kind & 3 {
        0 => (FIRST, vec![0, 0, flags, high], 1 + usize::from(kind >> 2 & 1)),
        1 => (SECOND, vec![0, 0, 0, 0, flags, high], 1 + usize::from(kind >> 2 & 1)),
        _ => {
            let mut extra = vec![0; 18];
            // (Which speakers there are, how many bits a sample had, and what frames have.)
            (extra[0], extra[2], extra[14], extra[16]) = (less % 34, more, flags, high);
            (PRO, extra, 1 + usize::from(kind >> 2 & 7))
        }
    };
    let align = usize::from(u16::from_be_bytes([short, long]));
    let format = Format {
        tag,
        channels,
        rate: rates[usize::from(rate) % rates.len()],
        bytes: u32::from(u16::from_be_bytes([more, less])),
        align,
        extra: &extra,
    };
    let Ok(mut decoder) = Decoder::new(&format) else { return };
    let packets: Vec<&[u8]> = rest.chunks(align).take(PACKETS).collect();
    let told = all(&mut decoder, &packets);
    let _last = decoder.finish();
    decoder.reset();
    assert_eq!(all(&mut decoder, &packets), told);
});
