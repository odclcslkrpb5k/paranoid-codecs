//! AV1 frames on arbitrary bytes, under small limits. Never a panic; the planes are as large as the probe says, and no
//! sample has more bits than there are.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_av1::{Limits, decode_metered, probe};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 13, max_work: 1 << 21 };
    let info = probe(data, limits);
    let mut work = 0;
    let found = decode_metered(data, limits, &mut work);
    assert!(work <= limits.max_work);
    let Ok(picture) = found else { return };
    let info = info.unwrap();
    assert_eq!(
        (picture.width, picture.height, picture.format),
        (info.width, info.height, info.format)
    );
    let (width, height) = (info.width as usize, info.height as usize);
    assert_eq!(picture.planes.len(), if info.format.grey { 1 } else { 3 });
    for (number, plane) in picture.planes.iter().enumerate() {
        let half =
            |side: usize, halved: bool| if number > 0 && halved { side.div_ceil(2) } else { side };
        assert_eq!(
            (plane.width, plane.height),
            (half(width, info.format.halved.0), half(height, info.format.halved.1))
        );
        assert_eq!(plane.samples.len(), plane.width * plane.height);
        assert!(plane.samples.iter().all(|&v| v < 1 << info.format.depth));
    }
});
