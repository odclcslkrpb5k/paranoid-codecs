//! DNxHD and DNxHR of any bytes, under small limits. Never a panic; planes are as large as the picture says; samples have no more bits than is said; and on threads
//! it is the same.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_dnxhd::{Chroma, Decoder, Limits};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 16, max_work: 1 << 24 };
    let go = AtomicBool::new(false);
    let decoder = Decoder::new(limits);
    let info = decoder.info(data);
    let own = decoder.picture(data, &go);
    if let Ok(own) = &own {
        assert_eq!(info.as_ref(), Ok(&own.info));
        let (width, height) = (own.info.width as usize, own.info.height as usize);
        for (number, plane) in own.planes.iter().enumerate() {
            let (wide, high) = match own.info.chroma {
                _ if number == 0 => (width, height),
                Chroma::Full => (width, height),
                Chroma::Half => (width.div_ceil(2), height),
                Chroma::Quarter => (width.div_ceil(2), height.div_ceil(2)),
            };
            assert_eq!((plane.width, plane.height), (wide, high));
            assert_eq!(plane.samples.len(), wide * high);
            assert!(plane.samples.iter().all(|own_sample| own_sample >> own.info.depth == 0));
        }
        assert_eq!(own.alpha.is_some(), own.info.alpha.is_some());
        assert!(own.alpha.iter().all(|own| own.samples.len() == width * height));
    }
    // (In memory that was used before, too.)
    let room = own.as_ref().ok().cloned().map(|mut room| {
        room.planes.iter_mut().chain(&mut room.alpha).for_each(|own| own.samples.fill(77));
        room
    });
    let threads = NonZeroUsize::new(3).unwrap();
    assert!(own == Decoder::new(limits).on_threads(threads).picture_in(data, &go, room));
});
