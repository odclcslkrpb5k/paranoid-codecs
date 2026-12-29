//! Films of Theora on arbitrary bytes, under small limits, in pieces with their length, of which two are their head: pictures forwards, and in another order,
//! which changes none. Never a panic; the planes are as large as the film says.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_theora::{Limits, Picture, Run};
use std::sync::atomic::AtomicBool;

fn check(picture: &Picture, halves: (bool, bool)) {
    let (width, height) = (picture.width as usize, picture.height as usize);
    assert_eq!(picture.planes.len(), 3);
    for (number, plane) in picture.planes.iter().enumerate() {
        // (With an odd offset there may be one more.)
        let all = |side: usize, is_half: bool| {
            if number > 0 && is_half { side.div_ceil(2)..=side / 2 + 1 } else { side..=side }
        };
        assert!(all(width, halves.0).contains(&plane.width));
        assert!(all(height, halves.1).contains(&plane.height));
        assert_eq!(plane.samples.len(), plane.width * plane.height);
    }
}

/// Pieces, each with its length in two bytes before it.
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
const MOST: usize = 6;

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 16, max_work: 1 << 21 };
    let all = pieces(data);
    let [first, third, samples @ ..] = &all[..] else { return };
    let Ok(mut run) = Run::of(first, third, limits) else { return };
    let Ok(mut other) = Run::of(first, third, limits) else { return };
    let halves = run.head().halves;
    let mut samples = samples.to_vec();
    samples.truncate(MOST);
    for sample in &samples {
        let said = run.push(sample);
        assert!(run.spent() <= limits.max_work);
        assert!(said == other.push(sample));
    }
    let go = AtomicBool::new(false);
    let mut pictures = Vec::new();
    for at in 0..samples.len() {
        let own = run.picture(at, |at| samples[at], &go);
        assert!(run.spent() <= limits.max_work && run.held() <= limits.max_pixels);
        if let Ok(Some(own)) = &own {
            check(own, halves);
        }
        pictures.push(own);
    }
    // The last first, and those near it kept. (Where there was no limit in the way, all are the same, damaged or not.)
    for at in (0..samples.len()).rev() {
        let near = |own: usize| 100 - own.abs_diff(at) as u64;
        let own =
            other.picture_by(at, |at| samples.get(at).copied().unwrap_or_default(), &go, near);
        assert!(other.spent() <= limits.max_work && other.held() <= limits.max_pixels);
        if at % 4 == 3 {
            other.let_go_by(limits.max_pixels / 2, near);
            assert!(other.held() <= limits.max_pixels / 2);
        }
        if let (Ok(own), Ok(first)) = (&own, &pictures[at]) {
            assert!(own == first, "another picture in another order");
        }
    }
});
