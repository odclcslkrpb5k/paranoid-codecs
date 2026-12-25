//! HEIC files on arbitrary bytes, under small limits. Never a panic; the picture is as large as the probe says, as it is
//! stored, to be shown and as light, unless some of it is missing; and on three threads it, or the error, and the work are the same.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_heic::{
    Limits, Way, decode_light, decode_metered, decode_metered_threads, probe, profile,
};
use std::num::NonZeroUsize;

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 12, max_work: 1 << 21 };
    let info = probe(data, limits);
    let mut work = 0;
    let found = decode_metered(data, Way::Stored, limits, &mut work);
    assert!(work <= limits.max_work);
    let (three, mut spent) = (NonZeroUsize::new(3).unwrap(), 0);
    let shared = decode_metered_threads(data, Way::Stored, limits, &mut spent, three);
    assert!(shared == found && spent == work, "{spent} {work}");
    let Ok(image) = found else { return };
    let (info, size) = (info.unwrap(), image.raster.size());
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    assert_eq!(image.raster.channels().count() < 3, info.grey);
    profile(data, limits).unwrap();
    if let Ok(shown) = decode_metered(data, Way::default(), limits, &mut work) {
        assert_eq!((shown.raster.size(), shown.missing), (size, image.missing));
    }
    if let Ok((light, missing)) = decode_light(data, limits) {
        assert_eq!(
            (light.size(), light.channels(), missing),
            (size, image.raster.channels(), image.missing)
        );
        assert!(light.samples().iter().all(|v| v.is_finite()));
    }
});
