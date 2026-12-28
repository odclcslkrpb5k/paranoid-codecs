//! AMR of any bytes, narrow and wide. Never a panic; as many samples as there are frames; a packet that is cut between frames sounds as the whole one;
//! and a decoder that was reset is as good as new.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_amr::{Decoder, Error, MOST};

fuzz_target!(|data: &[u8]| {
    let Some((which, packet)) = data.split_first() else { return };
    let mut decoder = Decoder::new(if which % 2 == 0 { *b"samr" } else { *b"sawb" }).unwrap();
    let mut parts = Vec::new();
    let mut is_damaged = false;
    let mut rest = packet;
    while let Some(first) = rest.first().filter(|_| parts.len() < MOST * decoder.samples()) {
        let long = decoder.long(*first).unwrap_or(rest.len());
        let (own, next) = rest.split_at(long.min(rest.len()));
        let own = decoder.frame(own).unwrap();
        parts.extend_from_slice(own.samples);
        is_damaged |= own.is_damaged;
        rest = next;
    }
    assert_eq!(parts.len() % decoder.samples(), 0);
    decoder.reset();
    match decoder.frame(packet) {
        Ok(own) => assert!(own.samples == parts && own.is_damaged == is_damaged),
        Err(why) => assert!(why == Error::TooLong && !rest.is_empty()),
    }
});
