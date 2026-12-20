//! LZW on arbitrary data in every variant: never a panic, never past the limit. The first byte
//! picks the variant (PDF with or without early change, GIF at each code size).
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_lzw::{Variant, decode};

fuzz_target!(|data: &[u8]| {
    let Some((&pick, input)) = data.split_first() else { return };
    let variant = match pick % 9 {
        0 => Variant::pdf(true),
        1 => Variant::pdf(false),
        n => Variant::gif(n).unwrap_or(Variant::pdf(true)),
    };
    let limit = 1 << 20;
    let out = decode(input, variant, limit);
    assert!(out.data.len() <= limit);
});
