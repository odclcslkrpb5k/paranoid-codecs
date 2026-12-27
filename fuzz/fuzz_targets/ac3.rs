//! Dolby Digital sound of any bytes. Never a panic, and never without an end; however the bytes are cut, the sound is the same, noise and
//! all, and frames are where they say.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_ac3::{Decoder, Place};

/// Where each frame is, and its sound's bits: of damaged streams too no sample is without a number.
fn read(data: &[u8], piece: usize) -> Vec<(u64, u32, Vec<Place>, bool, Vec<u32>)> {
    let mut decoder = Decoder::new();
    let mut all = Vec::new();
    let mut pieces = data.chunks(piece);
    loop {
        let next = pieces.next();
        match next {
            Some(own) => decoder.push(own).unwrap(),
            None => decoder.finish(),
        }
        while let Some(own) = decoder.frame() {
            assert!(own.samples.iter().all(|own| own.is_finite()));
            assert!(own.places.is_sorted() && own.samples.len() % (256 * own.places.len()) == 0);
            let bits = own.samples.iter().map(|own| own.to_bits()).collect();
            all.push((own.at, own.rate, own.places.to_vec(), own.is_damaged, bits));
        }
        if next.is_none() {
            return all;
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let all = read(data, data.len().max(1));
    assert!(all.iter().all(|own| (own.0 as usize) < data.len()));
    // (No frame is shorter than its header.)
    assert!(all.is_sorted_by(|one, other| one.0 + 6 <= other.0));
    assert!(all == read(data, 7));
});
