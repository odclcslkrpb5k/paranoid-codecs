//! AVIF files on arbitrary bytes, under small limits. Never a panic; the picture is as large as the probe says, as it is
//! stored, to be shown and as light.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_avif::{Limits, Way, decode_light, decode_metered, probe, profile};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 12, max_work: 1 << 21 };
    let info = probe(data, limits);
    let mut work = 0;
    let found = decode_metered(data, Way::Stored, limits, &mut work);
    assert!(work <= limits.max_work);
    let Ok(image) = found else { return };
    let (info, size) = (info.unwrap(), image.raster.size());
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    assert_eq!(image.raster.channels().count() < 3, info.grey);
    profile(data, limits).unwrap();
    if let Ok(shown) = decode_metered(data, Way::default(), limits, &mut work) {
        assert_eq!((shown.raster.size(), shown.complete), (size, image.complete));
    }
    if let Ok((light, complete)) = decode_light(data, limits) {
        assert_eq!(
            (light.size(), light.channels(), complete),
            (size, image.raster.channels(), image.complete)
        );
        assert!(light.samples().iter().all(|v| v.is_finite()));
    }
});
