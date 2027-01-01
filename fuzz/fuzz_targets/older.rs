//! MS-MPEG4 and Windows Media Video 7 and 8 on arbitrary bytes, under small limits: the version, a size, four bytes of setup, and samples, each after its
//! length. Forwards and backwards, which changes none. Never a panic; the planes are as large as said.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_vc1::Limits;
use paranoid_vc1::older::{Run, Version};
use std::sync::atomic::AtomicBool;

fuzz_target!(|data: &[u8]| {
    let [version, width, height, a, b, c, d, rest @ ..] = data else { return };
    let version = match version % 5 {
        0 => Version::First,
        1 => Version::Second,
        2 => Version::Third,
        3 => Version::Seven,
        _ => Version::Eight,
    };
    let size = (u32::from(*width) + 1, u32::from(*height) + 1);
    let limits = Limits { max_side: 256, max_pixels: 1 << 17, max_work: 1 << 21 };
    let Ok(mut run) = Run::new(version, size, &[*a, *b, *c, *d], limits) else { return };
    let (mut rest, mut samples) = (rest, Vec::new());
    while let Some(([a, b], more)) = rest.split_first_chunk() {
        let (own, more) = more.split_at(usize::from(u16::from_le_bytes([*a, *b])).min(more.len()));
        samples.push(own);
        rest = more;
        if samples.len() == 10 {
            break;
        }
    }
    for own in &samples {
        let _said = run.push(own);
        assert!(run.spent() <= limits.max_work);
    }
    let go = AtomicBool::new(false);
    let mut pictures = Vec::new();
    for at in 0..samples.len() {
        let own = run.picture(at, |at| samples[at], &go);
        assert!(run.spent() <= limits.max_work && run.held() <= limits.max_pixels);
        if let Ok(Some(own)) = &own {
            for (number, plane) in own.planes.iter().enumerate() {
                let half = |side: u32| if number > 0 { side.div_ceil(2) } else { side } as usize;
                assert_eq!((plane.width, plane.height), (half(size.0), half(size.1)));
                assert_eq!(plane.samples.len(), plane.width * plane.height);
            }
        }
        pictures.push(own);
    }
    for at in (0..samples.len()).rev() {
        let own = run.picture(at, |at| samples[at], &go);
        // (Where there was no limit in the way, all are the same, damaged or not.)
        if let (Ok(own), Ok(before)) = (&own, &pictures[at]) {
            assert!(own == before);
        }
    }
});
