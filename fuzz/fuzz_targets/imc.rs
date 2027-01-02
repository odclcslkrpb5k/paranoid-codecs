//! Intel Music Coder's and Indeo Audio's sound of any bytes. Never a panic; as many samples as there are whole blocks for all channels, all of them
//! numbers; and a packet that is cut between blocks sounds as the whole one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_imc::{BLOCK, Decoder, Kind, SAMPLES};

fuzz_target!(|data: &[u8]| {
    // The first byte says which format it is, how many channels it has, and how many samples a second.
    let Some((first, data)) = data.split_first() else { return };
    let kind = if first & 1 == 0 { Kind::Music } else { Kind::Indeo };
    let channels = 1 + usize::from(first >> 1 & 1);
    let rate = [0, 1, 8000, 11_025, 22_050, 44_100, 192_000, u32::MAX][usize::from(first >> 2 & 7)];
    let mut decoder = Decoder::new(kind, rate, channels as u16).unwrap();
    // Without the right head a block is silent: most are to have it.
    let mut data = data.to_vec();
    if first & 0x80 == 0 {
        for block in data.chunks_mut(BLOCK).filter(|block| block.len() > 1) {
            (block[1], block[0]) = (
                if kind == Kind::Music { 16 } else { 17 } | block[1] & 0x20,
                block[0] & 0x7F | (first & 1 ^ 1) << 7,
            );
        }
    }
    let size = BLOCK * channels;
    let whole = decoder.frame(&data).unwrap();
    assert!(whole.samples.len() == data.len() / size * channels * SAMPLES);
    assert!(whole.is_damaged || data.len().is_multiple_of(size));
    let whole = whole.samples.to_vec();
    decoder.reset();
    let mut parts = Vec::new();
    for own in data.chunks(size) {
        parts.extend_from_slice(decoder.frame(own).unwrap().samples);
    }
    assert!(whole.iter().all(|own| own.is_finite()) && whole == parts);
});
