//! GIF on arbitrary bytes: probing, and every image with its RGBA, under small limits. Never a
//! panic; every image has one index a pixel, and no more decoded than it has.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_gif::{Frames, Limits, probe};

fuzz_target!(|data: &[u8]| {
    // Small limits: a fuzzer's inputs are small, and big images only cost time.
    let limits = Limits { max_side: 2048, max_pixels: 1 << 20, max_work: 1 << 28 };
    let Ok(info) = probe(data, limits) else { return };
    let Ok(mut frames) = Frames::new(data, limits) else { return };
    let mut seen = 0usize;
    loop {
        match frames.next_frame() {
            Ok(Some(frame)) => {
                let pixels = usize::from(frame.rect.width) * usize::from(frame.rect.height);
                assert_eq!(frame.indices.len(), pixels);
                assert!(frame.decoded <= pixels);
                if let Ok(rgba) = frame.rgba() {
                    assert_eq!(rgba.samples().len(), pixels * 4);
                }
                seen += 1;
            }
            Ok(None) => break,
            // A refused image (too large, an unknown code size) is passed over.
            Err(_) => seen += 1,
        }
        assert!(seen <= info.images, "more images than the probe counted");
    }
});
