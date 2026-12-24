//! `DirectDraw` surfaces on arbitrary bytes, under small limits. Never a panic; the light and the picture to show are as
//! large as the probe says, and as whole as each other, in every size.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_dds::{Limits, Look, decode_light, decode_metered, probe};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 20 };
    let info = probe(data, limits);
    let look = Look { exposure: 1.0, soft: true };
    for level in [0, 1, 5] {
        let mut work = 0;
        let found = decode_metered(data, level, look, limits, &mut work);
        assert!(work <= limits.max_work);
        let Ok(image) = found else { continue };
        let size = image.raster.size();
        if let (0, Ok(info)) = (level, info) {
            assert_eq!((size.width(), size.height()), (info.width, info.height));
            assert_eq!(image.raster.channels().alpha(), info.alpha);
        }
        let (light, complete) = decode_light(data, level, limits).unwrap();
        assert_eq!((light.size(), light.channels()), (size, image.raster.channels()));
        assert_eq!(complete, image.complete);
    }
});
