//! Speex of any bytes, of all bands. Never a panic; whole frames of numbers; as many as the head says where a packet is missing or damaged; and a
//! decoder that was reset is as good as new.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_speex::{Band, Decoder, Error};

fuzz_target!(|data: &[u8]| {
    let Some(([which, size], data)) = data.split_first_chunk::<2>() else { return };
    let band = [Band::Narrow, Band::Wide, Band::UltraWide][usize::from(which % 3)];
    let mut head = [0; 80];
    head[..8].copy_from_slice(b"Speex   ");
    head[40] = which % 3;
    head[48] = 1 + (which >> 2 & 1);
    head[64] = which >> 3 & 3;
    let is_plain = which >> 5 & 1 == 1;
    let mut decoder =
        if is_plain { Decoder::plain(band, head[48] == 2) } else { Decoder::new(&head).unwrap() };
    let each = decoder.samples() * decoder.channels();
    let mut play = |decoder: &mut Decoder| {
        let mut all = Vec::new();
        for packet in data.chunks(usize::from(*size) + 1).chain([&[][..]]) {
            match decoder.frame(packet) {
                Ok(own) => {
                    assert!(own.samples.len() % each == 0);
                    assert!(own.samples.iter().all(|own| own.is_finite()));
                    if own.is_damaged && !is_plain {
                        assert!(own.samples.len() == each * usize::from(head[64].max(1)));
                    }
                    all.extend(own.samples.iter().map(|own| own.to_bits()));
                }
                Err(why) => assert_eq!(why, Error::TooLong),
            }
        }
        all
    };
    let first = play(&mut decoder);
    decoder.reset();
    assert!(first == play(&mut decoder));
});
