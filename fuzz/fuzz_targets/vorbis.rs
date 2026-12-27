//! Vorbis sound of any bytes. Never a panic; every sample is a number, there are as many as the packets are long, and what was reset is as good
//! as new.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_vorbis::{Decoder, Frame};

/// Packets for a decoder at the most.
const PACKETS: usize = 24;

fn own(frame: &Frame<'_>, count: usize, long: usize) -> (bool, Vec<u32>) {
    assert_eq!((frame.places.len(), frame.samples.len()), (count, long * count));
    assert!(frame.samples.iter().all(|own| own.abs() < 1e6));
    (frame.is_damaged, frame.samples.iter().map(|own| own.to_bits()).collect())
}

/// Pieces, each after two bytes of how long it is.
fn pieces(mut rest: &[u8]) -> Vec<&[u8]> {
    let mut all = Vec::new();
    while let Some((size, more)) = rest.split_first_chunk() {
        let size = usize::from(u16::from_be_bytes(*size)).min(more.len());
        let (own, more) = more.split_at(size);
        all.push(own);
        rest = more;
    }
    all
}

/// The sound of all packets.
fn all(decoder: &mut Decoder, packets: &[&[u8]]) -> Vec<(bool, Vec<u32>)> {
    let count = decoder.places().len();
    let mut before: Option<usize> = None;
    let mut sound = Vec::new();
    for packet in packets {
        let long = decoder.length(packet);
        // (One that is none is as long as the one before; the first one then has some length that is not told.)
        let after = long.or(before);
        let wanted = before.map_or(0, |own| (own + after.unwrap_or(own)) / 2);
        let frame = decoder.frame(packet);
        assert_eq!(frame.is_damaged, long.is_none());
        sound.push(own(&frame, count, wanted));
        if after.is_none() {
            decoder.reset();
        }
        before = after;
    }
    sound
}

fuzz_target!(|data: &[u8]| {
    // The head as some programs hand it on, which begins as the packets go on; or as files have it.
    let mut pieces = pieces(data);
    pieces.truncate(PACKETS + 3);
    let _head = Decoder::new(data);
    let [first, _, third, packets @ ..] = pieces.as_slice() else { return };
    let Ok(mut decoder) = Decoder::of(first, third) else { return };
    let sound = all(&mut decoder, packets);
    decoder.reset();
    assert!(all(&mut decoder, packets) == sound);
});
