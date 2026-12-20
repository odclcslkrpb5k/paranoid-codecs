//! JPEG on arbitrary bytes: probing, and decoding at every scale under small limits. Never a
//! panic; an image that decodes has the size its scale promises.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_jpeg::{Limits, Scale, Transform, decode, probe};

fuzz_target!(|data: &[u8]| {
    // Small limits: a fuzzer's inputs are small, and big frames only cost time.
    let limits = Limits { max_side: 2048, max_pixels: 1 << 20, max_block_visits: 1 << 20 };
    let Ok(info) = probe(data, limits) else { return };
    for scale in [Scale::Eighth, Scale::Quarter, Scale::Half, Scale::Full] {
        if let Ok(image) = decode(data, scale, Transform::Auto, false, limits) {
            let (w, h) = scale.output_size(info.width, info.height);
            let size = image.raster.size();
            assert_eq!((size.width(), size.height()), (w, h));
        }
    }
});
