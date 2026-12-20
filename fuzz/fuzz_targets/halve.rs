//! Halving and the pyramid on arbitrary rasters: never a panic, and each halving rounds the size
//! up.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_pixels::{Channels, Pyramid, Raster, Size, halve};

fuzz_target!(|data: &[u8]| {
    let [w, h, layout, tw, th, samples @ ..] = data else { return };
    let (w, h) = (u32::from(*w % 64).max(1), u32::from(*h % 64).max(1));
    let Some(channels) = Channels::new(layout % 4 + 1, layout & 0x80 != 0 && layout % 4 > 0) else {
        return;
    };
    let Some(size) = Size::new(w, h) else { return };
    let Ok(len) = paranoid_pixels::sample_len(size, channels) else { return };
    let mut px = samples.to_vec();
    px.resize(len, 0);
    let Ok(raster) = Raster::new(size, channels, px) else { return };
    if let Some(half) = halve(&raster) {
        assert_eq!(half.size().width(), w.div_ceil(2));
        assert_eq!(half.size().height(), h.div_ceil(2));
    }
    let mut pyramid = Pyramid::new(raster);
    if let Some(target) = Size::new(u32::from(*tw).max(1), u32::from(*th).max(1)) {
        let _ = pyramid.level_for(target);
    }
});
