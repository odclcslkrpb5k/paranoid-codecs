//! FLAC sound of any bytes. Never a panic, and what is not as its checksums say is silent; every sample has as many bits as is said, and a frame
//! needs no other.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_flac::{Decoder, Frame};

/// Frames for a decoder at the most.
const FRAMES: usize = 24;

fn check(frame: &Frame<'_>, left: usize) {
    let count = frame.places.len();
    assert!(count == 0 && frame.samples.is_empty() || frame.samples.len() % count == 0);
    assert!(frame.bytes <= left && (frame.bytes == 0) == frame.is_damaged);
    if frame.is_damaged {
        assert!(frame.first.is_none() && frame.samples.iter().all(|own| *own == 0));
    } else {
        let up = 32 - frame.depth;
        assert!(frame.samples.iter().all(|own| own << up >> up == *own));
    }
}

fuzz_target!(|data: &[u8]| {
    let mut decoder = Decoder::new(data).unwrap_or_else(|_| Decoder::plain());
    let mut other = decoder.clone();
    let mut rest = data;
    for _ in 0..FRAMES {
        // Where one may begin.
        let Some(at) = rest.windows(2).position(|own| own[0] == 0xFF && own[1] & 0xFE == 0xF8)
        else {
            break;
        };
        rest = &rest[at..];
        let own = decoder.frame(rest).unwrap();
        check(&own, rest.len());
        if !own.is_damaged {
            // (A decoder that never saw another frame.)
            assert!(other.clone().frame(&rest[..own.bytes]).unwrap() == own);
        }
        let _same = other.frame(&[]);
        rest = &rest[own.bytes.max(1)..];
    }
});
