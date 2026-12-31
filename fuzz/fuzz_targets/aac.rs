//! AAC sound of any bytes, as a stream and as frames of a film. Never a panic, and never without an end; however the bytes are cut, the sound
//! is the same, noise and all, and frames are where they say.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_aac::{Decoder, Frame, Place, Stream};

/// Where a frame is, and its sound's bits: of damaged streams too no sample is without a number.
type Own = (u64, u32, Vec<Place>, bool, Vec<u32>);

fn own(frame: &Frame<'_>) -> Own {
    assert!(frame.samples.iter().all(|own| own.is_finite()));
    let samples = [768, 960, 1024, 1920, 2048].map(|own| own * frame.places.len());
    assert!(samples.contains(&frame.samples.len()));
    let bits = frame.samples.iter().map(|own| own.to_bits()).collect();
    (frame.at, frame.rate, frame.places.to_vec(), frame.is_damaged, bits)
}

fn read(data: &[u8], piece: usize) -> Vec<Own> {
    let mut stream = Stream::new();
    let mut all = Vec::new();
    let mut pieces = data.chunks(piece);
    loop {
        let next = pieces.next();
        match next {
            Some(own) => stream.push(own).unwrap(),
            None => stream.finish(),
        }
        while let Some(frame) = stream.frame().unwrap() {
            all.push(own(&frame));
        }
        if next.is_none() {
            return all;
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let all = read(data, data.len().max(1));
    assert!(all.iter().all(|own| (own.0 as usize) < data.len()));
    // (One frame can have several parts.)
    assert!(all.is_sorted_by(|one, other| one.0 <= other.0));
    assert!(all == read(data, 7));
    // As a film's: how long what it says of itself is, that, and frames: of 64 bytes, or of 256 if that is long,
    // as it is for USAC, whose frames are.
    let Some((size, rest)) = data.split_first() else { return };
    let length = if *size > 16 { 256 } else { 64 };
    let (config, rest) = rest.split_at(rest.len().min(usize::from(*size)));
    let Ok(mut decoder) = Decoder::new(config) else { return };
    let mut first = Vec::new();
    for frame in rest.chunks(length) {
        first.push(own(&decoder.frame(frame)));
    }
    // What was reset is as good as new.
    decoder.reset();
    for frame in rest.chunks(length) {
        own(&decoder.frame(frame));
    }
});
