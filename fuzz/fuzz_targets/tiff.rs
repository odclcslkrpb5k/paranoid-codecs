//! TIFF on arbitrary bytes: probing and decoding under small limits. Never a panic; a decoded image
//! has the probe's size and layout.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_tiff::{Limits, decode, decode_deep, exif, probe};

fuzz_target!(|data: &[u8]| {
    // Small limits: a fuzzer's inputs are small, and big images only cost time.
    let limits = Limits { max_side: 2048, max_pixels: 1 << 20, max_work: 1 << 27 };
    let info = probe(data, limits);
    let deep = decode_deep(data, limits, &mut 0);
    let _notes = exif(data, limits);
    let Ok(image) = decode(data, limits) else { return };
    assert!(deep.is_ok_and(|own| own.complete == image.complete), "the same page");
    let info = info.expect("what decodes can be probed");
    let size = image.raster.size();
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    let is_clear = image.raster.channels().alpha() || image.alpha.is_some();
    assert_eq!((image.colour, is_clear), (info.colour, info.alpha));
    assert!(image.alpha.is_none_or(|own| own.len() as u64 == size.pixels()));
});
