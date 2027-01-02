//! Indeo 3 on arbitrary bytes, under small limits: samples, each after its length in two bytes. They get a head whose sum is right,
//! as nothing would be read otherwise; but where the length has its highest bit they are as they are.
//! Forwards, and in another order, which changes none. Never a panic; the planes are as large as the sample says.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_indeo3::{Limits, Picture, Run};
use std::sync::atomic::AtomicBool;

fn check(picture: &Picture) {
    let (width, height) = (picture.info.width as usize, picture.info.height as usize);
    let less = |side: usize, is_less: bool| if is_less { side.div_ceil(4) } else { side };
    for (number, plane) in picture.planes.iter().enumerate() {
        let wide = less(width, number > 0);
        let high = less(height, number > 0);
        assert_eq!((plane.width, plane.height), (wide, high));
        assert_eq!(plane.samples.len(), wide * high);
    }
}

/// The samples of a film: at most 10.
fn real(data: &[u8]) -> Vec<Vec<u8>> {
    let (mut rest, mut all) = (data, Vec::new());
    while let Some((long, own)) = rest.split_first_chunk::<2>().filter(|_| all.len() < 10) {
        let long = u16::from_be_bytes(*long);
        let (own, after) = own.split_at(own.len().min((long & 0x7FFF).into()));
        let mut sample = Vec::new();
        if long & 0x8000 == 0 {
            let (number, size) = (all.len() as u32, own.len() as u32);
            for part in [number, 0, number ^ size ^ 0x4652_4D48, size] {
                sample.extend(part.to_le_bytes());
            }
        }
        sample.extend(own);
        all.push(sample);
        rest = after;
    }
    all
}

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 15, max_work: 1 << 20 };
    read(limits, (Run::new(limits), Run::new(limits)), &real(data));
});

fn read(limits: Limits, (mut run, mut other): (Run, Run), samples: &[Vec<u8>]) {
    for sample in samples {
        let said = run.push(sample);
        assert!(run.spent() <= limits.max_work);
        assert!(said == other.push(sample));
    }
    let go = AtomicBool::new(false);
    let mut pictures = Vec::new();
    for at in 0..samples.len() {
        let own = run.picture(at, |at| &samples[at][..], &go);
        assert!(run.spent() <= limits.max_work && run.held() <= limits.max_pixels);
        if let Ok(Some(own)) = &own {
            check(own);
        }
        pictures.push(own);
    }
    // The last first, and those near it kept. (Where there was no limit in the way, all are the same, damaged or not.)
    for at in (0..samples.len()).rev() {
        let near = |own: usize| 100 - own.abs_diff(at) as u64;
        let own = other.picture_by(at, |at| &samples[at][..], &go, near);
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
