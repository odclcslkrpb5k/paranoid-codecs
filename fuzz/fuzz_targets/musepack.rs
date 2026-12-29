//! Musepack of any bytes. Never a panic; as many samples as a packet is said to have, all of them numbers; and after a reset the same sound.
//! The first byte says how long the head is, and the second how long each packet; the rest is the head and the packets.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_musepack::{Decoder, FRAME};

/// How many frames are read of a packet: they may have 16,384 of a few bytes each.
const MOST: usize = 5;

fuzz_target!(|data: &[u8]| {
    let [head, size, data @ ..] = data else { return };
    let Some((head, data)) = data.split_at_checked(usize::from(*head)) else { return };
    let Ok(mut decoder) = Decoder::new(head) else { return };
    let info = *decoder.info();
    let mut hear = |is_landed: bool| {
        if is_landed {
            decoder.land()
        } else {
            decoder.reset()
        }
        let mut all = Vec::new();
        for packet in data.chunks(usize::from(*size).max(1) * 8).take(4) {
            let long = info.long.min((FRAME * MOST) as u32 - 5);
            decoder.begin(long);
            let from = all.len();
            while let Some(own) = decoder.next(packet) {
                all.extend_from_slice(own.samples);
            }
            assert!(all.len() - from == long as usize * info.channels);
        }
        assert!(all.iter().all(|own| own.is_finite()));
        all
    };
    let first = hear(false);
    let _any = hear(true);
    assert!(hear(false) == first);
});
