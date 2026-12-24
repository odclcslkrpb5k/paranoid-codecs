//! JPEG XL files on arbitrary bytes, under small limits. Never a panic; the picture is as large as the probe says, as it
//! is stored, to be shown and as light, and no smaller than is wanted.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_jxl::{Limits, Way, decode, decode_light, decode_metered, probe, profile};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 24 };
    let info = probe(data, limits);
    let _profile = profile(data, limits);
    let mut work = 0;
    let found = decode_metered(data, Way::Stored, None, limits, &mut work);
    assert!(work <= limits.max_work);
    let Ok(image) = found else { return };
    let (info, size) = (info.unwrap(), image.raster.size());
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    assert_eq!(image.raster.channels().count() < 3, info.grey);
    if let Ok(shown) = decode_metered(data, Way::default(), None, limits, &mut work) {
        assert_eq!((shown.raster.size(), shown.missing), (size, image.missing));
    }
    let wanted = (info.width.div_ceil(9), info.height.div_ceil(9));
    if let Ok(small) = decode(data, Some(wanted), limits) {
        let small = small.raster.size();
        assert!(small.width() >= wanted.0 && small.height() >= wanted.1);
        assert!(small.width() <= info.width && small.height() <= info.height);
    }
    if let Ok((light, missing)) = decode_light(data, limits) {
        assert_eq!(
            (light.size(), light.channels(), missing),
            (size, image.raster.channels(), image.missing)
        );
        assert!(light.samples().iter().all(|v| v.is_finite()));
    }
});
