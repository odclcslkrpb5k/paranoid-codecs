//! `QDesign` Music: packets of any bytes make as much sound as they should, and the same whether they come at once or one by one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_qdm::{Decoder, Head, SECOND};

/// The first byte says how many channels and lines there are, and the second how many bits a second.
const HEAD: usize = 2;
/// Steps of the bits a second.
const STEP: u32 = 1000;
/// Bytes of a packet: as many as many films have.
const SIZE: usize = 278;
/// So many packets are heard.
const MOST: usize = 8;

fuzz_target!(|data: &[u8]| {
    // What a film says of itself: any bytes.
    if let Some(own) = Head::of(data) {
        assert!(own.channels <= 2 && own.samples <= 4096);
    }
    let Some((&[kind, bits], packets)) = data.split_first_chunk::<HEAD>() else { return };
    let (channels, lines) = (u32::from(kind & 1) + 1, 64u32 << (kind >> 1 & 3).min(2));
    let size = u32::try_from(SIZE).unwrap();
    let all = [1, channels, 44100, u32::from(bits) * STEP, lines * 16, lines, size];
    let setup: Vec<u8> = all.iter().flat_map(|own| own.to_be_bytes()).collect();
    let mut decoder = Decoder::new(SECOND, &setup).unwrap();
    let packets = &packets[..packets.len().min(MOST * SIZE)];
    let whole = decoder.frame(packets).unwrap().samples.to_vec();
    let one = decoder.head().samples * decoder.head().channels;
    assert_eq!(whole.len(), packets.chunks(SIZE).count() * one);
    assert!(whole.iter().all(|own| (-1.0..=1.0).contains(own)));
    decoder.reset();
    let mut parts = Vec::new();
    for own in packets.chunks(SIZE) {
        parts.extend_from_slice(decoder.frame(own).unwrap().samples);
    }
    assert!(whole == parts);
});
