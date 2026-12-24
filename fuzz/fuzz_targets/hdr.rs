//! Radiance pictures on arbitrary bytes, under small limits. Never a panic; the light and the picture to show are as
//! large as the probe says, and as whole as each other.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_hdr::{Limits, Look, decode_light, decode_metered, probe};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 19 };
    let info = probe(data, limits);
    let mut work = 0;
    let look = Look { exposure: 1.0, soft: true };
    let Ok(image) = decode_metered(data, look, limits, &mut work) else { return };
    let (info, size) = (info.unwrap(), image.raster.size());
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    assert!(work <= limits.max_work);
    let (light, complete) = decode_light(data, limits).unwrap();
    assert_eq!((light.size(), complete), (size, image.complete));
    assert_eq!(light.raster(look).unwrap(), image.raster);
});
