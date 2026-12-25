//! GIMP's files on arbitrary bytes, under small limits. Never a panic; every picture has all its samples, and what the
//! probe says of it; on three threads the same as on one.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_xcf::{Limits, decode_metered, decode_metered_threads, probe};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 19 };
    let info = probe(data, limits);
    let mut work = 0;
    let found = decode_metered(data, limits, &mut work);
    let (mut other, three) = (0, std::num::NonZeroUsize::new(3).unwrap());
    // (One in eight: with the sanitizer to begin threads takes five times as long as all the rest.)
    if data.len() % 8 == 0 {
        assert_eq!(decode_metered_threads(data, limits, &mut other, three), found);
        assert_eq!(other, work);
    }
    let Ok(image) = found else { return };
    let (info, size) = (info.unwrap(), image.raster.size());
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    assert!(work <= limits.max_work);
});
