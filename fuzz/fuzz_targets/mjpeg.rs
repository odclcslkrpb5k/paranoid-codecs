//! Motion JPEG of any bytes, under small limits: the first two tell the film's size. Never a panic; planes are as large as the picture says; what is known
//! before decoding is what comes; and in memory that was used before it is the same.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_mjpeg::{Colours, Decoder, First, Limits};
use std::sync::atomic::AtomicBool;

fuzz_target!(|data: &[u8]| {
    let [wide, high, sample @ ..] = data else { return };
    let limits = Limits { max_side: 1024, max_pixels: 1 << 16, max_work: 1 << 26 };
    let go = AtomicBool::new(false);
    let mut decoder = Decoder::new(limits).in_film(u32::from(*wide) * 4, u32::from(*high) * 2);
    if *high % 2 == 1 {
        decoder = decoder.with_first(First::Bottom);
    }
    let info = decoder.info(sample);
    let own = decoder.picture(sample, &go);
    if let Ok(own) = &own {
        assert_eq!(info.as_ref(), Ok(&own.info));
        assert!(own.work <= limits.max_work + (1 << 16));
        let (width, height) = (own.info.width, own.info.height);
        assert_eq!(own.planes.len(), if own.info.colours == Colours::Grey { 1 } else { 3 });
        let first = own.alpha.iter().chain(own.planes.first()).map(|own| (own, (1, 1)));
        let others = own.planes.iter().skip(1).map(|plane| (plane, own.info.each));
        for (plane, each) in first.chain(others) {
            let size = (width.div_ceil(each.0) as usize, height.div_ceil(each.1) as usize);
            assert_eq!((plane.width(), plane.height()), size);
            assert!((0..size.1).all(|y| plane.line(y).len() == size.0));
        }
        assert_eq!(own.alpha.is_some(), own.info.has_alpha);
    }
    let again = decoder.picture_in(sample, &go, own.as_ref().ok().cloned());
    assert_eq!(own, again);
});
