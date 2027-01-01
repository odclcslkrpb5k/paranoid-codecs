//! PNG on arbitrary bytes: probing, decoding, and every APNG frame, under small limits. Never a
//! panic; a decoded image has the probe's size and layout, and every frame fits its canvas.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_png::{Frames, Limits, decode, decode_deep, probe};

fuzz_target!(|data: &[u8]| {
    // Small limits: a fuzzer's inputs are small, and big images only cost time.
    let limits = Limits { max_side: 2048, max_pixels: 1 << 20, max_work: 1 << 28 };
    let Ok(info) = probe(data, limits) else { return };
    if let Ok(image) = decode(data, limits) {
        let size = image.raster.size();
        assert_eq!((size.width(), size.height()), (info.width, info.height));
        assert_eq!(image.raster.channels(), info.channels());
    }
    if let Ok(image) = decode_deep(data, limits, &mut 0) {
        assert_eq!(image.deep.channels(), info.channels());
    }
    let Ok(mut frames) = Frames::new(data, limits) else { return };
    while let Ok(Some(frame)) = frames.next_frame() {
        let size = frame.image.raster.size();
        assert!(u64::from(frame.x) + u64::from(size.width()) <= u64::from(info.width));
        assert!(u64::from(frame.y) + u64::from(size.height()) <= u64::from(info.height));
    }
});
