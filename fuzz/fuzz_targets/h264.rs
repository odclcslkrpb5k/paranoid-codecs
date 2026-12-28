//! H.264 on arbitrary bytes, under small limits, cut into samples as a bare stream is, or (after 0xFF) in pieces with their length, the
//! first being what a container has apart: pictures forwards, and in another order, on threads and read ahead, which changes none.
//! Never a panic; the planes are as large as the film says.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_h264::{Limits, Picture, Run, Samples, cut};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

fn check(picture: &Picture) {
    let info = &picture.info;
    let (width, height) = (info.width as usize, info.height as usize);
    for (number, plane) in picture.planes.iter().enumerate() {
        let is_light = number == 0;
        let (wide, high) = match info.chroma {
            _ if is_light => (width, height),
            0 => (0, 0),
            1 => (width.div_ceil(2), height.div_ceil(2)),
            2 => (width.div_ceil(2), height),
            _ => (width, height),
        };
        assert_eq!((plane.width, plane.height), (wide, high));
        let most = (1u32 << info.depths[usize::from(!is_light)]) - 1;
        let long = match &plane.samples {
            Samples::Narrow(own) => own.len(),
            Samples::Wide(own) => {
                assert!(own.iter().all(|own| u32::from(*own) <= most));
                own.len()
            }
        };
        assert_eq!(long, wide * high);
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
const MOST: usize = 10;

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 17, max_work: 1 << 21 };
    let threads = NonZeroUsize::new(if data.len() % 4 == 0 { 3 } else { 1 }).unwrap();
    let mut run = Run::new(limits);
    let mut other = Run::new(limits).on_threads(threads);
    other.read_ahead(data.len() % 3);
    let mut samples: Vec<&[u8]> = match data.split_first() {
        Some((0xFF, rest)) => {
            let mut all = pieces(rest);
            if !all.is_empty() {
                let head = all.remove(0);
                assert!(run.setup(head) == other.setup(head));
            }
            all
        }
        _ => cut(data).unwrap().into_iter().map(|own| &data[own]).collect(),
    };
    samples.truncate(MOST);
    for sample in &samples {
        let said = run.push(sample);
        assert!(run.spent() <= limits.max_work);
        assert!(said == other.push(sample));
    }
    for (at, sample) in samples.iter().enumerate() {
        for own in run.coded(at, sample).into_iter().flatten() {
            for slice in &own.slices {
                assert!(slice.at.end <= sample.len() && slice.lists[0].len() <= 32);
                assert!(slice.lists.iter().flatten().all(|own| own.sample <= at));
            }
        }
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
        let get = |at: usize| samples.get(at).copied().unwrap_or_default();
        // (Every other one where it was decoded.)
        let own = if at % 2 == 0 {
            other.picture_by(at, get, &go, near)
        } else {
            let still = other.still(at, get, &go, near, |_| {});
            still.and_then(|own| own.map(|own| own.picture()).transpose())
        };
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
