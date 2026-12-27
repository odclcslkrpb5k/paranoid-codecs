//! MPEG-1 and MPEG-2 on arbitrary bytes, under small limits, cut into samples where headers come after slices: pictures forwards, and
//! in another order, on threads, which changes none. Never a panic; the planes are as large as the film says.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_mpeg2::{Chroma, Limits, Picture, Run};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

fn check(picture: &Picture) {
    let (width, height) = (picture.info.width as usize, picture.info.height as usize);
    let half = |side: usize, halved: bool| if halved { side.div_ceil(2) } else { side };
    for (number, plane) in picture.planes.iter().enumerate() {
        let wide = half(width, number > 0 && picture.info.chroma != Chroma::Full);
        let high = half(height, number > 0 && picture.info.chroma == Chroma::Quarter);
        assert_eq!((plane.width, plane.height), (wide, high));
        assert_eq!(plane.samples.len(), wide * high);
    }
}

/// The samples of a film: at most 10.
fn cut(data: &[u8]) -> Vec<&[u8]> {
    let (mut all, mut from, mut had) = (Vec::new(), 0, false);
    for (at, own) in data.windows(4).enumerate() {
        if own[..3] != [0, 0, 1] {
            continue;
        }
        let is_slice = (1..=0xAF).contains(&own[3]);
        if had && !is_slice {
            all.push(&data[from..at]);
            from = at;
            if all.len() == 9 {
                break;
            }
        }
        had = is_slice;
    }
    all.push(&data[from..]);
    all
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 15, max_work: 1 << 20 };
    let samples = cut(data);
    let threads = NonZeroUsize::new(if data.len() % 8 == 0 { 3 } else { 1 }).unwrap();
    let mut run = Run::new(limits);
    let mut other = Run::new(limits).on_threads(threads);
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
            check(own);
        }
        pictures.push(own);
    }
    // The last first, and those near it kept. (Where there was no limit in the way, all are the same, damaged or not.)
    for at in (0..samples.len()).rev() {
        let near = |own: usize| 100 - own.abs_diff(at) as u64;
        let own = other.picture_by(at, |at| samples[at], &go, near);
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
