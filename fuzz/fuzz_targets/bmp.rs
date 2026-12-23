//! BMP on arbitrary bytes, under small limits. Never a panic; every picture has all its samples, and what the
//! probe says of it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_bmp::{Limits, decode_icon, decode_metered, probe};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 16, max_work: 1 << 20 };
    // (The same bytes as an icon has them.)
    let _icon = decode_icon(data, limits, &mut 0);
    let info = probe(data, limits);
    let mut work = 0;
    let Ok(image) = decode_metered(data, limits, &mut work) else { return };
    let (info, size) = (info.unwrap(), image.raster.size());
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    assert_eq!(image.raster.channels().alpha(), info.alpha);
    assert!(work <= limits.max_work);
});
