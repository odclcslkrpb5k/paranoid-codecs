//! Sound of RealMedia of any bytes: a head, and frames after it. Never a panic; as many samples as there are frames, all of them numbers; and a packet
//! that is cut between frames sounds as the whole one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_realaudio::{COOK, Decoder, FIRST, Format, SECOND, SIPRO};

/// The first byte says how long the head is after it, and the second how long a frame is.
const HEAD: usize = 2;

fuzz_target!(|data: &[u8]| {
    let Some((&[long, size], rest)) = data.split_first_chunk::<HEAD>() else { return };
    let _ = Format::read(rest);
    let Some((&[channels], rest)) = rest.split_first_chunk() else { return };
    let (setup, packet) = rest.split_at(usize::from(long).min(rest.len()));
    let size = usize::from(size) + 1;
    // (What nothing sets up is of the second version, or Sipro's, as its size says.)
    let codec = match (size, setup) {
        (20, []) if channels == 1 && packet.first().is_some_and(|own| own & 1 == 1) => FIRST,
        (38, []) => SECOND,
        (19 | 20 | 29 | 37, []) => SIPRO,
        _ => COOK,
    };
    let format = Format { codec, channels: channels.into(), rate: 44_100, size, setup };
    let Ok(mut decoder) = Decoder::new(&format) else { return };
    // (Four kilobytes are many frames.)
    let packet = &packet[..packet.len().min(4096)];
    let whole = decoder.frame(packet).unwrap().samples.to_vec();
    let frames = packet.chunks(size).count();
    assert!(frames == 0 && whole.is_empty() || whole.len() % (frames * decoder.channels()) == 0);
    decoder.reset();
    let mut parts = Vec::new();
    for own in packet.chunks(size) {
        parts.extend_from_slice(decoder.frame(own).unwrap().samples);
    }
    assert!(whole.iter().all(|own| own.is_finite()) && whole == parts);
});
