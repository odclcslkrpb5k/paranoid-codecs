//! ATRAC of any bytes. Never a panic; as many samples as there are frames, all of them numbers; a packet that is cut between frames sounds as the whole
//! one; and after a reset all is as at the beginning.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_atrac::{Decoder, Format, ONE, PLUS, REAL, THREE};

/// The first byte says what it is, and the second how many channels there are.
const HEAD: usize = 2;
/// Sizes of a channel's frame go in steps of so many bytes.
const STEP: usize = 32;
/// So many bytes of a packet are heard: a good many frames.
const MOST: usize = 4096;

fuzz_target!(|data: &[u8]| {
    let Some((&[kind, channels], packet)) = data.split_first_chunk::<HEAD>() else { return };
    let channels = usize::from(channels & 15);
    // (Two bits for the codec, one for channels in pairs, and the rest for the size.)
    let (codec, is_pair) = ([ONE, THREE, REAL, PLUS][usize::from(kind & 3)], kind & 4 != 0);
    let share = if codec == ONE { 212 } else { (usize::from(kind >> 3) + 1) * STEP };
    let mut setup = [0u8; 14];
    setup[6] = u8::from(is_pair);
    [setup[8], setup[9]] = if is_pair { [0, 0x12] } else { [0, 2] };
    let format = Format { codec, channels, size: share * channels, setup: &setup };
    let Ok(mut decoder) = Decoder::new(&format) else { return };
    let packet = &packet[..packet.len().min(MOST)];
    let whole = decoder.frame(packet).unwrap().samples.to_vec();
    let frames = packet.chunks(decoder.size()).count();
    assert_eq!(whole.len(), frames * decoder.samples() * channels);
    decoder.reset();
    let mut parts = Vec::new();
    for own in packet.chunks(decoder.size()) {
        parts.extend_from_slice(decoder.frame(own).unwrap().samples);
    }
    assert!(whole.iter().all(|own| own.is_finite()) && whole == parts);
});
