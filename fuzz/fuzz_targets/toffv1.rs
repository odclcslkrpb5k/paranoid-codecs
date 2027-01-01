//! Pictures of arbitrary samples, of every kind and cut in every way: what is written is read as it was, and on threads the same is written. The first six bytes say what
//! the picture is.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_lossless as read;
use paranoid_toffv1::{Colours, Encoder, Info, Plane, Samples, Ways};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

fuzz_target!(|data: &[u8]| {
    let Some((&[width, height, kind, depth, across, down], input)) = data.split_first_chunk::<6>()
    else {
        return;
    };
    let colours = match kind % 8 {
        0 => Colours::Grey,
        1 | 2 => Colours::Rgb,
        _ => Colours::Yuv { across: kind / 16 % 5, down: kind / 8 % 2 },
    };
    let (width, height) = (u32::from(width) % 80 + 1, u32::from(height) % 40 + 1);
    let depth = u32::from(depth) % 9 + 8;
    let info = Info { width, height, depth, colours, has_alpha: kind / 128 > 0 };
    let slices = (across % 7 > 0).then(|| (u32::from(across) % 7, u32::from(down) % 6 + 1));
    let Ok(encoder) = Encoder::new(info, &Ways { slices }) else { return };
    // (What there is, again and again.)
    let mut next = input.iter().chain([&0]).cycle();
    let mut byte = || *next.next().unwrap();
    let most = u16::MAX >> (16 - depth);
    let all: Vec<Vec<u16>> = (0..info.planes())
        .map(|own| info.side(own))
        .map(|own| {
            (0..own.0 * own.1).map(|_| u16::from_le_bytes([byte(), byte()]) & most).collect()
        })
        .collect();
    let eight: Vec<Vec<u8>> =
        all.iter().map(|own| own.iter().map(|own| own.to_le_bytes()[0]).collect()).collect();
    let planes: Vec<Plane> = (0..info.planes())
        .map(|own| Plane {
            pitch: info.side(own).0,
            samples: if depth == 8 {
                Samples::Eight(&eight[own])
            } else {
                Samples::More(&all[own])
            },
        })
        .collect();
    let go = AtomicBool::new(false);
    let sample = encoder.picture(&planes, &go).unwrap();
    let said = Some(encoder.description());
    let mut run = read::ffv1::Run::new(read::Limits::default(), (width, height), said).unwrap();
    assert!(run.push(&sample).unwrap().sound);
    let own = run.picture(0, |_| &sample, &go).unwrap().unwrap();
    assert!(own.complete && own.planes.len() == all.len());
    for (own, want) in own.planes.iter().zip(&all) {
        match &own.samples {
            read::Samples::Eight(own) => {
                assert!(own.iter().map(|own| u16::from(*own)).eq(want.iter().copied()))
            }
            read::Samples::More(own) => assert!(own == want),
        }
    }
    let encoder = encoder.on_threads(NonZeroUsize::new(3).unwrap());
    assert!(encoder.picture(&planes, &go).unwrap() == sample);
});
