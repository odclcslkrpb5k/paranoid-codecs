//! Shorten sound of any bytes. Never a panic, never without an end, and no sample that has more bits than is said; and however many bytes are given at
//! once, the sound is the same.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_shorten::{Decoder, Error, Step};

/// All sound, given so many bytes more each time.
fn sound(data: &[u8], more: usize) -> Option<(Vec<i32>, bool)> {
    let mut to = more.min(data.len());
    let mut decoder = loop {
        match Decoder::new(&data[..to]) {
            Err(Error::Short) if to < data.len() => to = data.len().min(to + more),
            Err(_) => return None,
            Ok(own) => break own,
        }
    };
    let most = if decoder.info().depth == 8 { 128 } else { 32_768 };
    let mut all = Vec::new();
    loop {
        let from = decoder.at() as usize;
        assert!(from <= data.len());
        let end = to.max(from);
        match decoder.step(&data[from..end], end == data.len()) {
            Step::Sound(own) => {
                assert!(!own.samples.is_empty() && own.samples.len() % own.places.len() == 0);
                assert!(own.samples.iter().all(|own| (-most..most).contains(own)));
                all.extend_from_slice(own.samples);
                // (Some bits can be very much silence.)
                if all.len() > 1 << 22 {
                    return Some((all, false));
                }
            }
            Step::More => {
                assert!(end < data.len());
                to = data.len().min(end + more);
            }
            Step::End { is_whole } => return Some((all, is_whole)),
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((more, data)) = data.split_first() else { return };
    let whole = sound(data, data.len().max(1));
    assert!(whole == sound(data, 1 + usize::from(*more) * 7));
});
