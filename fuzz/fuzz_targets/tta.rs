//! TTA sound of any bytes. Never a panic, and what is not as its sum says is silent; every sample has as many bits as is said, and a frame needs no
//! other.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_tta::{Decoder, Info};

fuzz_target!(|data: &[u8]| {
    // What the sound is, how long it is told to be, and whether the sum is put right; and then a frame.
    let Some(([what, long, is_right], frame)) = data.split_first_chunk::<3>() else { return };
    let _never = Decoder::new(data);
    let info = Info {
        channels: usize::from(what & 7) + 1,
        rate: [8000, 48_000, 768_000, 3][usize::from(what >> 3 & 3)],
        depth: [8, 12, 16, 20, 24, 9, 15, 23][usize::from(what >> 5)],
    };
    let Ok(mut decoder) = Decoder::of(info) else { return };
    let mut frame = frame.to_vec();
    if is_right & 1 == 1 {
        let sum = !frame.iter().fold(u32::MAX, |sum, own| {
            (0..8).fold(sum ^ u32::from(*own), |sum, _| {
                sum >> 1 ^ if sum & 1 == 1 { 0xEDB8_8320 } else { 0 }
            })
        });
        frame.extend(sum.to_le_bytes());
    }
    let long = (*long > 0).then_some(u32::from(*long) * 99);
    let mut other = decoder.clone();
    let own = decoder.frame(&frame, long).unwrap();
    assert_eq!(own.places.len(), info.channels);
    assert_eq!(own.samples.len() % info.channels, 0);
    if own.is_damaged {
        assert!(own.samples.iter().all(|own| *own == 0));
    }
    let up = 32 - info.depth;
    assert!(own.samples.iter().all(|own| own << up >> up == *own));
    let _others = other.frame(&frame[..frame.len() / 2], None).unwrap();
    assert!(other.frame(&frame, long).unwrap() == own);
});
