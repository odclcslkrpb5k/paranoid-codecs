//! AAC sound of any bytes, as a stream and as frames of a film. Never a panic, and never without an end; however the bytes are cut, the sound
//! is the same, noise and all, and frames are where they say.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_aac::{Decoder, Frame, Place, Stream};

/// Where a frame is, and its sound's bits: of damaged streams too no sample is without a number.
type Own = (u64, u32, Vec<Place>, bool, Vec<u32>);

fn own(frame: &Frame<'_>) -> Own {
    assert!(frame.samples.iter().all(|own| own.is_finite()));
    let samples = [768, 960, 1024, 1920, 2048, 4096].map(|own| own * frame.places.len());
    assert!(samples.contains(&frame.samples.len()));
    let bits = frame.samples.iter().map(|own| own.to_bits()).collect();
    (frame.at, frame.rate, frame.places.to_vec(), frame.is_damaged, bits)
}

/// Frames that each have their size before them, in two bytes.
fn sized(mut rest: &[u8]) -> Vec<&[u8]> {
    let mut all = Vec::new();
    while let Some((size, more)) = rest.split_first_chunk::<2>() {
        let (own, more) = more.split_at(more.len().min(usize::from(u16::from_le_bytes(*size))));
        all.push(own);
        rest = more;
    }
    all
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
    // As a film's: how long what it says of itself is, that, and frames: of 64 bytes; or, if that is long as it is for USAC,
    // each after its own size, as in the tests' streams.
    let Some((size, rest)) = data.split_first() else { return };
    let (config, rest) = rest.split_at(rest.len().min(usize::from(*size)));
    let Ok(mut decoder) = Decoder::new(config) else { return };
    let frames = if *size > 16 { sized(rest) } else { rest.chunks(64).collect() };
    let first: Vec<Own> = frames.iter().map(|frame| own(&decoder.frame(frame))).collect();
    // What was reset is as good as new.
    decoder.reset();
    let again: Vec<Own> = frames.iter().map(|frame| own(&decoder.frame(frame))).collect();
    // (Of USAC, whose frames that stand alone say all there is to say; others keep what headers said.)
    if config.first() == Some(&0xf9) {
        assert!(
            first.iter().zip(&again).all(|(one, other)| (one.3, &one.4) == (other.3, &other.4))
        );
    }
});
