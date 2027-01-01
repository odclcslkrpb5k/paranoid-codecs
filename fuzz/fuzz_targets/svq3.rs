//! Sorenson Video 3 on arbitrary bytes, under small limits: what is said of the film, and samples, each after its length in two bytes.
//! Forwards, and in another order, which changes none. Never a panic; the planes are as large as the film says.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_svq3::{Limits, Picture, Run};
use std::sync::atomic::AtomicBool;

fn check(picture: &Picture) {
    let (width, height) = (picture.info.width as usize, picture.info.height as usize);
    let half = |side: usize, halved: bool| if halved { side.div_ceil(2) } else { side };
    for (number, plane) in picture.planes.iter().enumerate() {
        let wide = half(width, number > 0);
        let high = half(height, number > 0);
        assert_eq!((plane.width, plane.height), (wide, high));
        assert_eq!(plane.samples.len(), wide * high);
    }
}

/// What is said of a film, and its samples: at most 10.
fn real(data: &[u8]) -> Option<(&[u8], Vec<&[u8]>)> {
    let (long, rest) = data.split_first_chunk::<2>()?;
    let (setup, mut rest) = rest.split_at_checked(u16::from_be_bytes(*long).into())?;
    let mut all = Vec::new();
    while let Some((long, own)) = rest.split_first_chunk::<2>().filter(|_| all.len() < 10) {
        let (own, after) = own.split_at(own.len().min(u16::from_be_bytes(*long).into()));
        all.push(own);
        rest = after;
    }
    Some((setup, all))
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 15, max_work: 1 << 20 };
    let Some((setup, samples)) = real(data) else { return };
    if let (Ok(run), Ok(other)) =
        (Run::new(limits, (40, 30), setup), Run::new(limits, (40, 30), setup))
    {
        read(limits, (run, other), &samples);
    }
});

fn read(limits: Limits, (mut run, mut other): (Run, Run), samples: &[&[u8]]) {
    for sample in samples {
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
}
