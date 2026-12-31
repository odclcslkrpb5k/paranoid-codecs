//! Films that lose nothing, on arbitrary bytes, under small limits. The first byte says which codec, the next how long the description is, and one the sides; then
//! come the description and samples, each with its length. Pictures of FFV1 forwards, and in another order, which changes none. Never a panic.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_lossless::{Limits, Picture, Samples, ffv1, huffyuv};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

/// Samples, each with its length in two bytes before it.
fn pieces(mut data: &[u8]) -> Vec<&[u8]> {
    let mut all = Vec::new();
    while let Some((head, rest)) = data.split_first_chunk::<2>() {
        let long = usize::from(u16::from_be_bytes(*head)).min(rest.len());
        let (own, rest) = rest.split_at(long);
        all.push(own);
        data = rest;
    }
    all
}

/// The most samples of a film that are looked at.
const MOST: usize = 5;
/// Small, so that a run tries many inputs.
const LIMITS: Limits = Limits { max_side: 256, max_pixels: 1 << 16, max_work: 1 << 23 };

fn check(own: &Picture, limits: &Limits) {
    assert!(own.work <= limits.max_work);
    for plane in &own.planes {
        let long = match &plane.samples {
            Samples::Eight(own) => own.len(),
            Samples::More(samples) => {
                assert!(samples.iter().all(|sample| u32::from(*sample) >> own.info.depth == 0));
                samples.len()
            }
        };
        assert_eq!(long, plane.width * plane.height);
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&[which, long, sides], data)) = data.split_first_chunk() else { return };
    let Some((setup, data)) = data.split_at_checked(usize::from(long) * 4) else { return };
    let go = AtomicBool::new(false);
    let mut samples = pieces(data);
    samples.truncate(MOST);
    if which & 1 == 0 {
        let Ok(decoder) = huffyuv::Decoder::new(LIMITS, setup) else { return };
        let mut room = None;
        for sample in samples {
            if let Ok(own) = decoder.picture_in(sample, &go, room.take()) {
                check(&own, &LIMITS);
                assert_eq!(own.info, decoder.info());
                room = Some(own);
            }
        }
        return;
    }
    let size = (u32::from(sides >> 4) * 5 + 1, u32::from(sides & 15) * 3 + 1);
    let setup = (long > 0).then_some(setup);
    let new = || ffv1::Run::new(LIMITS, size, setup);
    let (Ok(mut run), Ok(other)) = (new(), new()) else { return };
    let mut other = other.on_threads(NonZeroUsize::new(2).unwrap());
    for sample in &samples {
        let said = run.push(sample);
        assert!(run.spent() <= LIMITS.max_work);
        assert!(said == other.push(sample));
    }
    let mut pictures = Vec::new();
    for at in 0..samples.len() {
        let own = run.picture(at, |at| samples[at], &go);
        assert!(run.spent() <= LIMITS.max_work && run.held() <= LIMITS.max_pixels);
        if let Ok(Some(own)) = &own {
            check(own, &LIMITS);
            assert_eq!(Some(own.info), run.info(at));
            assert!(run.said(at).sound || !own.complete);
        }
        pictures.push(own);
    }
    // The last first, and those near it kept. (Where there was no limit in the way, all are the same, damaged or not.)
    for at in (0..samples.len()).rev() {
        let near = |own: usize| 100 - own.abs_diff(at) as u64;
        let own = other.picture_by(at, |at| samples[at], &go, near);
        assert!(other.spent() <= LIMITS.max_work && other.held() <= LIMITS.max_pixels);
        if at % 4 == 3 {
            other.let_go_by(LIMITS.max_pixels / 2, near);
            assert!(other.held() <= LIMITS.max_pixels / 2);
        }
        if let (Ok(Some(own)), Ok(Some(first))) = (&own, &pictures[at]) {
            assert!(
                (&own.planes, own.complete) == (&first.planes, first.complete),
                "another picture in another order"
            );
        }
    }
});
