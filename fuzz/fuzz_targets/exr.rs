//! `OpenEXR` files on arbitrary bytes, under small limits. Never a panic; the light and the picture to show are as large as
//! the probe says, and as whole as each other.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_exr::{Limits, Look, decode_light, decode_metered, probe};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 20 };
    let info = probe(data, limits);
    let mut work = 0;
    let look = Look { exposure: 1.0, soft: true };
    let found = decode_metered(data, look, limits, &mut work);
    assert!(work <= limits.max_work);
    let Ok(image) = found else { return };
    let (info, size) = (info.unwrap(), image.raster.size());
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    assert_eq!(image.raster.channels().alpha(), info.alpha);
    let (light, complete) = decode_light(data, limits).unwrap();
    assert_eq!((light.size(), light.channels()), (size, image.raster.channels()));
    assert_eq!(complete, image.complete);
});
