//! Monkey's Audio of any bytes. Never a panic; what is damaged is silent up to the end; every sample has as many bits as is said, and a frame needs no other.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_ape::{Decoder, Samples};

/// How many samples there are, a sum of them, and from which piece on the frame is damaged.
fn heard(decoder: &mut Decoder, long: u32, frame: &[u8]) -> (usize, u64, Option<usize>) {
    let info = *decoder.info();
    let (mut count, mut sum, mut damaged) = (0, 0u64, None);
    decoder.begin(long);
    for number in 0.. {
        let Some(own) = decoder.next(frame).unwrap() else { break };
        assert!(own.places.is_empty() || own.places.len() == info.channels);
        if own.is_damaged && damaged.is_none() {
            damaged = Some(number);
        }
        assert_eq!(own.is_damaged, damaged.is_some());
        let mut add = |own: u32| sum = sum.wrapping_mul(0x0100_0000_01B3) ^ u64::from(own);
        count += match own.samples {
            Samples::Whole(all) => {
                let up = 32 - info.depth;
                assert!(all.iter().all(|own| own << up >> up == *own));
                assert!(!own.is_damaged || all.iter().all(|own| *own == 0));
                all.iter().for_each(|own| add(own.cast_unsigned()));
                all.len()
            }
            Samples::Real(all) => {
                all.iter().for_each(|own| add(own.to_bits()));
                all.len()
            }
        };
    }
    (count, sum, damaged)
}

fuzz_target!(|data: &[u8]| {
    // How long the frame is; the head; and the frame.
    let Some((long, rest)) = data.split_first_chunk::<4>() else { return };
    let long = u32::from_le_bytes(*long) % 9_000;
    let Some(version) = rest.get(4..6) else { return };
    let size = if u16::from_le_bytes([version[0], version[1]]) < 3980 { 32 } else { 76 };
    let Some((head, frame)) = rest.split_at_checked(size) else { return };
    let Ok(mut decoder) = Decoder::new(head) else { return };
    // (Many channels only take longer.)
    if decoder.info().channels > 8 {
        return;
    }
    let mut other = decoder.clone();
    let own = heard(&mut decoder, long, frame);
    assert_eq!(own.0, long.min(decoder.info().long) as usize * decoder.info().channels);
    // Another one before it, that is left.
    other.begin(long);
    let _left = other.next(&frame[..frame.len() / 2]).unwrap();
    // (Which way a file of 24 bits is counted may have been found out by that.)
    if decoder.info().depth != 24 {
        assert_eq!(heard(&mut other, long, frame), own);
    }
});
