//! `QDesign` Music: packets of any bytes make as much sound as they should, and the same whether they come at once or one by one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_qdm::{Decoder, FIRST_FORMAT, Head, SECOND};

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
        assert!(own.channels <= 2 && own.samples <= 8192);
    }
    let Some((&[kind, bits], packets)) = data.split_first_chunk::<HEAD>() else { return };
    let (channels, lines) = (u32::from(kind & 1) + 1, 64u32 << (kind >> 1 & 3).min(2));
    let size = u32::try_from(SIZE).unwrap();
    // (The fourth bit says which format it is. The first has as many lines as its samples a second want.)
    let is_first = kind & 8 != 0;
    let (rate, steps, codec) =
        if is_first { (lines * 172, 32, FIRST_FORMAT) } else { (44100, 16, SECOND) };
    let all = [1, channels, rate, u32::from(bits) * STEP, lines * steps, lines, size];
    let setup: Vec<u8> = all.iter().flat_map(|own| own.to_be_bytes()).collect();
    let mut decoder = Decoder::new(codec, &setup).unwrap();
    let packets = &packets[..packets.len().min(MOST * SIZE)];
    // (Hardly any packet by lot has the sum that the first format wants: they are given it.)
    let mut packets = packets.to_vec();
    for own in packets.chunks_exact_mut(SIZE).filter(|_| is_first) {
        let sum = own[6..].iter().fold(226u16, |sum, own| sum.wrapping_add((*own).into()));
        own[..4].copy_from_slice(b"QMC\x01");
        own[4..6].copy_from_slice(&sum.to_le_bytes());
    }
    let packets = &packets[..];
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
