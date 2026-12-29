//! Nellymoser's sound of any bytes. Never a panic; as many samples as there are whole blocks, all of them numbers; and a packet that is cut between
//! blocks sounds as the whole one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_nellymoser::{BLOCK, Decoder, SAMPLES};

fuzz_target!(|data: &[u8]| {
    let mut decoder = Decoder::new().unwrap();
    let whole = decoder.frame(data).unwrap();
    assert!(whole.samples.len() == data.len() / BLOCK * SAMPLES);
    assert!(whole.is_damaged != data.len().is_multiple_of(BLOCK));
    let whole = whole.samples.to_vec();
    decoder.reset();
    let mut parts = Vec::new();
    for own in data.chunks(BLOCK) {
        parts.extend_from_slice(decoder.frame(own).unwrap().samples);
    }
    assert!(whole.iter().all(|own| own.is_finite()) && whole == parts);
});
