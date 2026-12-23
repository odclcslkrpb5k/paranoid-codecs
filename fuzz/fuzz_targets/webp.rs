//! WebP on arbitrary bytes: probing, the picture, and every frame, under small limits. Never a panic; every
//! image has all its samples, and the same bytes give the same picture.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_webp::{Frames, Limits, decode, decode_metered, probe};

fuzz_target!(|data: &[u8]| {
    // Small limits: a fuzzer's inputs are small, and big images only cost time.
    let limits = Limits { max_side: 2048, max_pixels: 1 << 13, max_work: 1 << 24 };
    let info = probe(data, limits);
    let mut work = 0;
    let image = decode_metered(data, limits, &mut work);
    assert!(work <= limits.max_work);
    if let Ok(image) = &image {
        let info = info.as_ref().unwrap();
        let size = image.raster.size();
        assert_eq!((size.width(), size.height()), (info.width, info.height));
        assert_eq!(image.raster.channels().alpha(), info.alpha || info.animation.is_some());
        // With exactly the work it took it is the same, and with less it is refused.
        let enough = Limits { max_work: work, ..limits };
        assert_eq!(decode(data, enough).as_ref(), Ok(image));
        assert!(decode(data, Limits { max_work: work - 1, ..limits }).is_err());
    }
    let Ok(mut frames) = Frames::new(data, limits) else { return };
    let mut seen = 0u32;
    loop {
        match frames.next_frame() {
            Ok(Some(frame)) => {
                let size = frame.image.raster.size();
                assert!(frame.x + size.width() <= frames.size().0);
                assert!(frame.y + size.height() <= frames.size().1);
            }
            Ok(None) => break,
            Err(_) => {}
        }
        seen += 1;
        let most = info.as_ref().ok().and_then(|info| info.animation).map_or(1, |a| a.frames);
        assert!(seen <= most, "more frames than the probe counted");
    }
});
