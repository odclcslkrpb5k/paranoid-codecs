//! CineForm of any bytes, under small limits. Never a panic; planes are as large as the picture says; samples have no more bits than is said; and on threads, in
//! memory that was used before, it is the same.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_cineform::{Decoder, Kind, Limits, Room};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

/// A picture with four planes.
const MOST: &[u8] = include_bytes!("../seeds/cineform/gbrap12le.bin");

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 16, max_work: 1 << 24 };
    let go = AtomicBool::new(false);
    let decoder = Decoder::new(limits);
    let info = decoder.info(data);
    // (Of a larger picture with all planes there can be, of which nothing may be left.)
    let mut room = Room::default();
    if let Ok(mut before) = decoder.picture(MOST, 0, &go) {
        before.planes.iter_mut().flat_map(|own| &mut own.samples).for_each(|own| *own = 0xABCD);
        room.take(before);
    }
    for which in [0, 1] {
        let own = decoder.picture(data, which, &go);
        if let Ok(own) = &own {
            assert_eq!(info.as_ref(), Ok(&own.info));
            let (width, height) = (own.info.width as usize, own.info.height as usize);
            for (number, plane) in own.planes.iter().enumerate() {
                let (wide, high) = match own.info.kind {
                    Kind::Half | Kind::Rgb if number == 3 => (0, 0),
                    Kind::Half if number > 0 => (width.div_ceil(2), height),
                    Kind::Sensor => (width / 2, height / 2),
                    Kind::Half | Kind::Rgb | Kind::Rgba => (width, height),
                };
                assert_eq!((plane.width, plane.height), (wide, high));
                assert_eq!(plane.samples.len(), wide * high);
                assert!(plane.samples.iter().all(|sample| sample >> own.info.depth == 0));
            }
        }
        let threaded = decoder.on_threads(NonZeroUsize::new(3).unwrap());
        let other = threaded.picture_in(data, which, &go, &mut room);
        assert!(own == other);
        if let Ok(other) = other {
            room.take(other);
        }
    }
});
