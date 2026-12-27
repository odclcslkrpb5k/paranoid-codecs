//! HEVC pictures on arbitrary bytes, as a stream, under small limits. Never a panic; the planes are as large as the picture
//! says, and no sample has more bits than there are.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_hevc::{Limits, Samples, decode_metered, probe, units};

fuzz_target!(|data: &[u8]| {
    let limits = Limits { max_side: 4096, max_pixels: 1 << 14, max_work: 1 << 22 };
    let units: Vec<&[u8]> = units(data).collect();
    let info = probe(&units, limits);
    let mut work = 0;
    let found = decode_metered(&units, limits, &mut work);
    assert!(work <= limits.max_work);
    let Ok(picture) = found else { return };
    let format = picture.format;
    let info = info.expect("a picture that says nothing of itself");
    assert_eq!((info.width, info.height, info.format), (picture.width, picture.height, format));
    assert_eq!(picture.planes.len(), if format.grey { 1 } else { 3 });
    let (width, height) = (picture.width as usize, picture.height as usize);
    for (number, plane) in picture.planes.iter().enumerate() {
        let half =
            |side: usize, halved: bool| if number > 0 && halved { side.div_ceil(2) } else { side };
        assert_eq!(
            (plane.width, plane.height),
            (half(width, format.halved.0), half(height, format.halved.1))
        );
        assert_eq!(plane.samples.len(), plane.width * plane.height);
        let depth = if number > 0 { format.colour_depth } else { format.depth };
        if let Samples::Wide(own) = &plane.samples {
            assert!(own.iter().all(|&v| v < 1 << depth));
        }
    }
});
