//! MPEG-4 part 2 on arbitrary bytes, under small limits, cut into samples where headers come after pictures: forwards, and in
//! another order, which changes none. Also as Flash has it, if the first byte is an F; and as `RealVideo`, if it is an R: then come the length of what is
//! said of the film, that, and samples, each after its length in two bytes. Never a panic; the planes are as large as the film says.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_mpeg4::{Limits, Picture, Run};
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

/// The samples of a film: at most 10.
fn cut(data: &[u8], is_flash: bool) -> Vec<&[u8]> {
    let (mut all, mut from, mut had) = (Vec::new(), 0, false);
    for (at, own) in data.windows(4).enumerate() {
        if own[..2] != [0, 0] || (if is_flash { own[2] & 0xF8 != 0x80 } else { own[2] != 1 }) {
            continue;
        }
        // (Now and then two pictures stay together.)
        let is_picture = is_flash || own[3] == 0xB6;
        if had && (!is_picture || at % 4 > 0) {
            all.push(&data[from..at]);
            (from, had) = (at, false);
            if all.len() == 9 {
                break;
            }
        }
        had |= is_picture;
    }
    all.push(&data[from..]);
    all
}

/// What is said of a film of `RealVideo`, and its samples: at most 10.
fn real(data: &[u8]) -> Option<(&[u8], Vec<&[u8]>)> {
    let (long, rest) = data.split_first()?;
    let (setup, mut rest) = rest.split_at_checked((*long).into())?;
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
    if let Some(data) = data.strip_prefix(b"R") {
        let Some((setup, samples)) = real(data) else { return };
        let new = || Run::real(limits, setup);
        if let (Ok(run), Ok(other)) = (new(), new()) {
            read(limits, (run, other), &samples);
        }
        return;
    }
    let flash = data.strip_prefix(b"F");
    let samples = cut(flash.unwrap_or(data), flash.is_some());
    let new = if flash.is_some() { Run::flash } else { Run::new };
    read(limits, (new(limits), new(limits)), &samples);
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
