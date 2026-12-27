//! DTS sound of any bytes. Never a panic, and never without an end; however the bytes are cut, the sound is the same, and frames are where
//! they say.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_dts::{Decoder, Place};

/// Where each frame is, its rate and speakers, what it says of itself, and its sound.
type Known = (u64, (u32, u32), Vec<Place>, (bool, bool), Vec<i32>);

fn read(data: &[u8], piece: usize) -> Vec<Known> {
    let mut decoder = Decoder::new().unwrap();
    let mut all = Vec::new();
    let mut pieces = data.chunks(piece);
    loop {
        let next = pieces.next();
        match next {
            Some(own) => decoder.push(own).unwrap(),
            None => decoder.finish(),
        }
        while let Some(own) = decoder.frame().unwrap() {
            assert!(own.places.is_sorted());
            assert!(own.samples.len().is_multiple_of(own.places.len().max(1)));
            assert!(!own.samples.is_empty() || own.is_damaged);
            assert!(!own.is_damaged || own.samples.iter().all(|own| *own == 0));
            let most = 1i32 << (own.depth - 1);
            assert!(own.samples.iter().all(|own| (-most..most).contains(own)));
            let says = (own.is_lossless, own.is_damaged);
            all.push((
                own.at,
                (own.rate, own.depth),
                own.places.to_vec(),
                says,
                own.samples.to_vec(),
            ));
        }
        if next.is_none() {
            return all;
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let all = read(data, data.len().max(1));
    assert!(all.iter().all(|own| (own.0 as usize) < data.len()));
    assert!(all.is_sorted_by(|one, other| one.0 < other.0));
    assert!(all == read(data, 97));
});
