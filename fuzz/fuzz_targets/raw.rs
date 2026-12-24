//! Raw files of arbitrary bytes, under small limits: what is in one, and its pictures. Never a panic, nor more work
//! than allowed; every preview lies in the file, the largest first, and is of the size it is said to be.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_raw::{Limits, decode_metered, probe};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 24 };
    let mut work = 0;
    let image = decode_metered(data, Some((16, 16)), limits, &mut work);
    assert!(work <= limits.max_work);
    let Ok(info) = probe(data, limits) else {
        assert!(image.is_err());
        return;
    };
    assert!((1..=8).contains(&info.orientation) && info.previews.len() <= 32);
    let area =
        |i: usize| info.previews.get(i).map_or(0, |p| u64::from(p.width) * u64::from(p.height));
    for (i, one) in info.previews.iter().enumerate() {
        assert!(one.jpeg(data).starts_with(&[0xFF, 0xD8]) && area(i) >= area(i + 1));
    }
    if let Ok(image) = image {
        let best = info.best(Some((16, 16))).unwrap();
        let size = image.raster.size();
        assert_eq!((size.width(), size.height()), (best.width, best.height));
    }
});
