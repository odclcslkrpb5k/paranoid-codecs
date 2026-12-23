//! SVG on arbitrary bytes: never a panic, no more work than allowed, and the same picture twice.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_svg::{Error, Library, Limits, Size, probe, render};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_work: 1 << 22, max_layers: 3, max_depth: 40, ..Limits::default() };
    let Some(size) = Size::new(48, 32) else { return };
    // (Made by crates/svg/tests/text.rs; three bytes are the font target's own.)
    let font = include_bytes!("../seeds/font/box");
    let mut fonts = Library::new();
    fonts.add(&font[3..]).unwrap();
    let colours = include_bytes!("../seeds/font/colours");
    fonts.add(&colours[3..]).unwrap();
    fonts.set_default("Box").unwrap();
    let mut work = 0;
    let image = render(data, size, &fonts, limits, &mut work);
    // (Reading may go past the limit by one step, and the end is made whatever is left.)
    assert!(work < (1 << 22) + (1 << 20) + data.len() as u64 * 64, "{work}");
    assert_ne!(image, Err(Error::OutOfMemory));
    let info = probe(data, limits, &mut 0);
    match image {
        Ok(image) => {
            assert_eq!(image.raster.size(), size);
            let info = info.unwrap();
            assert!(info.width > 0.0 && info.height > 0.0);
            assert_eq!(render(data, size, &fonts, limits, &mut 0), Ok(image));
        }
        Err(Error::NotSvg | Error::NoSize | Error::Encoding) => assert!(info.is_err()),
        Err(_) => {}
    }
});
