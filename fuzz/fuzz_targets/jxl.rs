//! JPEG XL files on arbitrary bytes, under small limits. Never a panic; the picture is as large as the probe says, as it
//! is stored, to be shown and as light, and no smaller than is wanted; and those that follow it are as large.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_jxl::{
    Error, Frames, Limits, Way, count, decode, decode_light, decode_metered, metadata, probe,
    profile,
};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 24 };
    let info = probe(data, limits);
    let _profile = profile(data, limits);
    let _notes = metadata(data, limits);
    let mut work = 0;
    let found = decode_metered(data, Way::Stored, None, limits, &mut work);
    assert!(work <= limits.max_work);
    // (Asked for until there are no more: an end is to come whatever goes wrong.)
    if let Ok(mut frames) = Frames::new(data, Way::Stored, limits) {
        let (mut seen, mut limited) = (0u32, false);
        loop {
            match frames.next_frame() {
                Ok(Some(frame)) => {
                    let (info, size) = (info.as_ref().unwrap(), frame.image.raster.size());
                    assert_eq!((size.width(), size.height()), (info.width, info.height));
                    if seen == 0
                        && let Ok(first) = &found
                    {
                        assert_eq!(first, &frame.image);
                    }
                }
                Ok(None) => break,
                Err(Error::TooLarge { .. } | Error::WorkLimit | Error::OutOfMemory) => {
                    limited = true
                }
                Err(_) => {}
            }
            seen += 1;
        }
        assert!(frames.spent() <= limits.max_work);
        if let Ok(all) = count(data, limits) {
            // (One more may be an error: where a picture should begin and does not.)
            assert!(all > 0 && (limited || all == seen || all + 1 == seen), "{all} {seen}");
        }
    }
    let Ok(image) = found else { return };
    let (info, size) = (info.unwrap(), image.raster.size());
    assert_eq!((size.width(), size.height()), (info.width, info.height));
    assert_eq!(image.raster.channels().count() < 3, info.grey);
    if let Ok(shown) = decode_metered(data, Way::default(), None, limits, &mut work) {
        assert_eq!((shown.raster.size(), shown.missing), (size, image.missing));
    }
    for by in [2, 4, 9] {
        let wanted = (info.width.div_ceil(by), info.height.div_ceil(by));
        if let Ok(small) = decode(data, Some(wanted), limits) {
            let small = small.raster.size();
            assert!(small.width() >= wanted.0 && small.height() >= wanted.1);
            assert!(small.width() <= info.width && small.height() <= info.height);
        }
    }
    if let Ok((light, missing)) = decode_light(data, limits) {
        assert_eq!(
            (light.size(), light.channels(), missing),
            (size, image.raster.channels(), image.missing)
        );
        assert!(light.samples().iter().all(|v| v.is_finite()));
    }
});
