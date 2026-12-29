//! `WavPack` sound of any bytes. Never a panic, and what is not as its sums say is silent; every sample has as many bits as is said, and a frame needs
//! no other, but for what a filter makes of sound with one bit a sample.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_wavpack::{Decoder, Frame, Samples};

/// Frames for a decoder at the most.
const FRAMES: usize = 16;

fn check(frame: &Frame<'_>, left: usize) {
    let count = frame.places.len();
    let long = match frame.samples {
        Samples::Whole { depth, own } => {
            let up = 32 - depth.max(1);
            assert!(own.iter().all(|own| own << up >> up == *own));
            assert!(!frame.is_damaged || own.iter().all(|own| *own == 0));
            own.len()
        }
        Samples::Real(own) => {
            assert!(!frame.is_damaged || own.iter().all(|own| own.to_bits() == 0));
            own.len()
        }
    };
    assert!(count == 0 && long == 0 || long % count == 0);
    assert!(frame.bytes <= left);
}

/// Puts the sum of a block right that is of all its bytes, without which nothing that is changed would be read.
fn summed(data: &mut [u8]) {
    let mut at = 0;
    while let Some(own) = data.get_mut(at..).filter(|own| own.len() >= 38) {
        if !own.starts_with(b"wvpk") {
            break;
        }
        let size = 8 + u32::from_le_bytes([own[4], own[5], own[6], own[7]]) as usize;
        let Some(own) = own.get_mut(..size).filter(|own| own.len() >= 38) else { break };
        let (rest, end) = own.split_at_mut(size - 6);
        if end.starts_with(&[0x2F, 2]) {
            let sum = rest.as_chunks::<2>().0.iter().fold(u32::MAX, |sum, own| {
                sum.wrapping_mul(3).wrapping_add(u16::from_le_bytes(*own).into())
            });
            end[2..].copy_from_slice(&sum.to_le_bytes());
        }
        at += size;
    }
}

/// The same, as text: a number that is none is not equal to itself.
fn text(frame: &Frame<'_>) -> String {
    match frame.samples {
        Samples::Whole { own, .. } => format!("{own:?} {:?}", frame.places),
        Samples::Real(own) => {
            let own: Vec<_> = own.iter().map(|own| own.to_bits()).collect();
            format!("{own:?} {:?}", frame.places)
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((first, data)) = data.split_first() else { return };
    if *first == 0 {
        let mut decoder = Decoder::matroska();
        let own = decoder.frame(data).unwrap();
        check(&own, data.len());
        return;
    }
    let mut data = [&[*first], data].concat();
    if *first == b'w' {
        summed(&mut data);
    }
    let mut decoder = Decoder::new();
    let mut rest = &data[..];
    for _ in 0..FRAMES {
        let own = decoder.frame(rest).unwrap();
        check(&own, rest.len());
        if own.bytes == 0 {
            break;
        }
        let is_heard = !matches!(own.samples, Samples::Whole { own: [], .. } | Samples::Real([]));
        if is_heard && !own.is_damaged && !own.is_dsd && rest.len() < 3000 {
            // (A decoder that never saw another frame.)
            let mut other = Decoder::new();
            let same = other.frame(&rest[..own.bytes]).unwrap();
            assert!(!same.is_damaged && text(&same) == text(&own));
        }
        rest = &rest[own.bytes..];
    }
});
