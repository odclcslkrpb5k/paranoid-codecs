//! APV of any bytes, under small limits: every frame of a sample. Never a panic; planes are as large as the picture says; samples have no more bits than is said; and on threads,
//! in memory that was used before, it is the same.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_apv::{Decoder, Kind, Limits, Room, units};
use std::num::NonZeroUsize;
use std::sync::atomic::AtomicBool;

/// A picture with four planes.
const MOST: &[u8] = include_bytes!("../seeds/apv/four.bin");

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 2048, max_pixels: 1 << 16, max_work: 1 << 23 };
    let go = AtomicBool::new(false);
    let decoder = Decoder::new(limits);
    if let Ok(own) = decoder.picture(data, &go) {
        assert_eq!(decoder.info(data), Ok(own.info));
    }
    // (Of a larger picture with all planes there can be, of which nothing may be left.)
    let mut room = Room::default();
    if let Ok(mut before) = decoder.picture(MOST, &go) {
        before.planes.iter_mut().flat_map(|own| &mut own.samples).for_each(|own| *own = 0xABCD);
        room.take(before);
    }
    for unit in units(data).into_iter().flatten().take(4) {
        for (_, note) in unit.notes() {
            assert!(note.len() <= unit.data.len());
        }
        let own = decoder.frame(&unit, &go, &mut Room::default());
        if let Ok(own) = &own {
            let (width, height) = (own.info.width as usize, own.info.height as usize);
            for (number, plane) in own.planes.iter().enumerate() {
                let (wide, high) = match own.info.kind {
                    kind if number >= kind.planes() => (0, 0),
                    Kind::Half if number > 0 => (width / 2, height),
                    _ => (width, height),
                };
                assert_eq!((plane.width, plane.height), (wide, high));
                assert_eq!(plane.samples.len(), wide * high);
                assert!(
                    plane.samples.iter().all(|own_one| u32::from(*own_one) >> own.info.depth == 0)
                );
            }
        }
        let threaded = decoder.on_threads(NonZeroUsize::new(3).unwrap());
        let other = threaded.frame(&unit, &go, &mut room);
        assert!(own == other);
        if let Ok(other) = other {
            room.take(other);
        }
    }
});
