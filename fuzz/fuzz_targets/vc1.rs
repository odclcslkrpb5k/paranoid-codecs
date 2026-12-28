//! VC-1 on arbitrary bytes, under small limits: a film of the simple or the main profile, told in samples, or one of the advanced,
//! cut where pictures begin. Forwards, and in another order, which changes none. Never a panic; the planes are as large as said.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_vc1::{Limits, Picture, Run};
use std::sync::atomic::AtomicBool;

fn check(picture: &Picture) {
    let (width, height) = (picture.info.width as usize, picture.info.height as usize);
    let [first, ..] = &picture.planes;
    // (Some are stored half as wide or high as they are to be seen.)
    let (is_thin, is_low) = (first.width != width, first.height != height);
    let width = if is_thin { width.div_ceil(2) } else { width };
    let height = if is_low { height.div_ceil(2) } else { height };
    for (number, plane) in picture.planes.iter().enumerate() {
        let half = |side: usize| if number > 0 { side.div_ceil(2) } else { side };
        assert_eq!((plane.width, plane.height), (half(width), half(height)));
        assert_eq!(plane.samples.len(), plane.width * plane.height);
    }
}

/// The samples of a film of the advanced profile: at most 10.
fn cut(data: &[u8]) -> Vec<&[u8]> {
    let (mut all, mut from, mut had) = (Vec::new(), 0, false);
    for (at, own) in data.windows(4).enumerate() {
        if own[..3] != [0, 0, 1] {
            continue;
        }
        if had && matches!(own[3], 0x0D..=0x0F) {
            all.push(&data[from..at]);
            (from, had) = (at, false);
            if all.len() == 9 {
                break;
            }
        }
        had |= own[3] == 0x0D;
    }
    all.push(&data[from..]);
    all
}

/// And of one of the others: two bytes say how long each is.
fn told(mut data: &[u8]) -> Vec<&[u8]> {
    let mut all = Vec::new();
    while let Some(([a, b], rest)) = data.split_first_chunk() {
        let len = usize::from(u16::from_le_bytes([*a, *b])).min(rest.len());
        let (own, rest) = rest.split_at(len);
        all.push(own);
        data = rest;
        if all.len() == 10 {
            break;
        }
    }
    all
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 15, max_work: 1 << 21 };
    let mut run = Run::new(limits);
    let mut other = Run::new(limits);
    let samples = match data {
        [0, rest @ ..] => cut(rest),
        [_, a, b, c, d, width, height, rest @ ..] => {
            let size = (u32::from(*width) + 1, u32::from(*height) + 1);
            let own = run.setup_simple(&[*a, *b, *c, *d], size);
            assert!(own == other.setup_simple(&[*a, *b, *c, *d], size));
            told(rest)
        }
        _ => return,
    };
    for sample in &samples {
        let said = run.push(sample);
        assert!(run.spent() <= limits.max_work);
        assert!(said == other.push(sample));
    }
    let go = AtomicBool::new(false);
    let mut pictures = Vec::new();
    for at in 0..samples.len() {
        assert!(run.place(at).is_none_or(|own| own < samples.len()));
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
