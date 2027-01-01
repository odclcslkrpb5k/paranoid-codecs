//! Pictures of arbitrary samples: what is written is read, and both kinds of file are the same picture; so too of planes. The first three bytes say how large it is, and how.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_jpeg::{Limits, Scale, Transform};
use paranoid_tojpeg::{Colours, Facts, Picture, Plane, Planes, Ways, encode, encode_planes};

fuzz_target!(|data: &[u8]| {
    let Some((&[width, pick, quality], input)) = data.split_first_chunk::<3>() else { return };
    let (width, channels) = (usize::from(width) + 1, if pick & 1 == 0 { 1u8 } else { 3 });
    let colours = [Colours::Full, Colours::HalfAcross, Colours::Half][usize::from(pick / 2 % 3)];
    let size = width * usize::from(channels);
    let height = input.len() / size;
    if height == 0 {
        return;
    }
    let picture = Picture {
        width: u32::try_from(width).unwrap(),
        height: u32::try_from(height).unwrap(),
        channels,
        samples: &input[..size * height],
    };
    let [one, two] = [false, true].map(|is_progressive| {
        let ways = Ways { quality, colours, is_progressive };
        let file = encode(&picture, &ways, &Facts::default()).unwrap();
        let own =
            paranoid_jpeg::decode(&file, Scale::Full, Transform::Auto, false, Limits::default())
                .unwrap();
        assert!(own.complete);
        own.raster.into_samples()
    });
    assert!(one == two);
    // The same samples as planes, all of them as wide apart as light is.
    let plane = Plane { samples: picture.samples, pitch: size };
    let planes = Planes {
        width: u32::try_from(size).unwrap(),
        height: picture.height,
        planes: &[plane; 3][..usize::from(channels)],
        colours,
        is_full: quality & 1 == 0,
    };
    let [one, two] = [false, true].map(|is_progressive| {
        let ways = Ways { quality, colours, is_progressive };
        let file = encode_planes(&planes, &ways, &Facts::default()).unwrap();
        let own =
            paranoid_jpeg::decode(&file, Scale::Full, Transform::Auto, false, Limits::default())
                .unwrap();
        assert!(own.complete);
        own.raster.into_samples()
    });
    assert!(one == two);
});
