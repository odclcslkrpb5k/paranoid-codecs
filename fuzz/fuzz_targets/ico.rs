//! Icons on arbitrary bytes, under small limits: the picture for a size, and every one listed. Never a panic; every
//! picture is RGBA, and of the size the list gives it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_ico::{Limits, decode_entry, decode_metered, probe};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 24 };
    let mut work = 0;
    let image = decode_metered(data, Some((16, 16)), limits, &mut work);
    assert!(work <= limits.max_work);
    let Ok(info) = probe(data, limits) else {
        assert!(image.is_err());
        return;
    };
    for entry in info.entries.iter().take(4) {
        if let Ok(image) = decode_entry(data, entry, limits, &mut 0) {
            let size = image.raster.size();
            assert_eq!((size.width(), size.height()), (entry.width, entry.height));
            assert_eq!(image.raster.channels().count(), 4);
        }
    }
});
