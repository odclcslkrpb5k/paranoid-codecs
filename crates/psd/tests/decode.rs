//! Photoshop files made here: every mode and depth, what else a file says, damage and limits.
#![expect(
    clippy::unwrap_used,
    reason = "a test: small files made here, where a failure is a test failure"
)]

mod common;

use common::{File, PLAIN, noise};
use paranoid_psd::{
    Channels, Error, Image, Limits, Mode, decode, decode_metered, probe, thumbnail,
};

fn read(file: &File) -> Image {
    let image = decode(&file.bytes(), Limits::default()).unwrap();
    assert!(image.complete);
    image
}

fn samples(file: &File) -> Vec<u8> {
    read(file).raster.samples().to_vec()
}

/// Channels of one row, each of these bytes.
fn row(mode: u16, depth: u16, width: u32, channels: &[&[u8]]) -> File {
    let channels = channels.iter().map(|one| one.to_vec()).collect();
    File { mode, depth, size: (width, 1), channels, ..PLAIN }
}

#[test]
fn every_mode_has_its_colours() {
    // Black and white: a bit is ink, and rows are of whole bytes.
    let file = File { size: (10, 2), ..row(0, 1, 10, &[&[0xA0, 0x40, 0, 0x80]]) };
    let expected = [[0, 255, 0], [255; 3]].concat();
    let image = samples(&file);
    assert_eq!(image[..3], expected[..3]);
    assert_eq!((image[9], image[18], image[10]), (0, 0, 255));
    // Grey, and grey for several inks.
    for mode in [1, 8] {
        assert_eq!(samples(&row(mode, 8, 3, &[&[0, 9, 255]])), [0, 9, 255]);
    }
    // A palette: all reds, all greens, all blues.
    let mut palette = vec![0; 768];
    (palette[2], palette[256 + 2], palette[512 + 2]) = (10, 20, 30);
    let file = File { palette, ..row(2, 8, 2, &[&[2, 0]]) };
    assert_eq!(samples(&file), [10, 20, 30, 0, 0, 0]);
    let file = File { resources: vec![(0x417, vec![0, 2])], ..file };
    assert_eq!(samples(&file), [10, 20, 30, 0, 0, 0, 0, 255]);
    // Inks, as how much of each is not there.
    let inks: [&[u8]; 4] = [&[255, 0, 255], &[255, 255, 100], &[255, 255, 0], &[255, 255, 51]];
    assert_eq!(samples(&row(4, 8, 3, &inks)), [255, 255, 255, 0, 255, 255, 51, 20, 0]);
    // Inks of any kind: one is grey, three are colours, more are as those of a print.
    assert_eq!(samples(&row(7, 8, 1, &[&[7]])), [7]);
    assert_eq!(samples(&row(7, 8, 1, &[&[7], &[8], &[9]])), [7, 8, 9]);
    assert_eq!(samples(&row(7, 8, 1, &[&[7], &[8], &[9], &[255], &[3]])), [7, 8, 9]);
    // Lab: white, black, half grey, and sRGB's own red, green and blue (as lcms has them).
    let lab: [&[u8]; 3] = [
        &[255, 0, 137, 138, 224, 75],
        &[128, 128, 128, 209, 49, 196],
        &[128, 128, 128, 198, 209, 16],
    ];
    let near = [[255; 3], [0; 3], [128; 3], [255, 0, 0], [0, 255, 0], [0, 0, 255]].concat();
    let found = samples(&row(9, 8, 6, &lab));
    assert!(found.iter().zip(&near).all(|(a, b)| a.abs_diff(*b) <= 10), "{found:?}");
}

#[test]
fn samples_of_every_depth() {
    // 16 bits to the nearest of 8; 32 bits are light, and may be more than white, or no number.
    let file = row(1, 16, 4, &[&[0, 0, 0xFF, 0xFF, 0x80, 0x80, 0, 0x81]]);
    assert_eq!(samples(&file), [0, 255, 128, 1]);
    let light = [0.0f32, 1.0, 0.5, 7.0, -1.0, 0.002, f32::NAN].map(f32::to_be_bytes).concat();
    assert_eq!(samples(&row(1, 32, 7, &[&light])), [0, 255, 188, 255, 0, 7, 0]);
}

#[test]
fn alpha_is_the_pictures_own_when_the_file_says_so() {
    let file =
        row(3, 8, 3, &[&[255, 100, 178], &[255, 255, 127], &[255, 255, 200], &[0, 255, 128]]);
    // A selection someone kept is not alpha.
    for layers in [0, 1, 7] {
        let image = read(&File { layers, ..file.clone() });
        assert_eq!(image.raster.channels(), Channels::RGB);
        assert_eq!(image.raster.samples()[3..], [100, 255, 255, 178, 127, 200]);
    }
    for (layers, apart, large) in
        [(-1, false, false), (-3, false, true), (-1, true, false), (-2, true, true)]
    {
        let image = read(&File { large, layers, apart, ..file.clone() });
        assert_eq!(image.raster.channels(), Channels::RGBA, "{layers} {apart} {large}");
        // Without the white that is mixed in: 178 of half is 102, and 127 nothing.
        let expected = [255, 255, 255, 0, 100, 255, 255, 255, 102, 0, 145, 128];
        assert_eq!(image.raster.samples(), expected);
    }
    // In grey, in inks and in Lab as well.
    let grey = File { layers: -1, ..row(1, 8, 1, &[&[178], &[128]]) };
    assert_eq!(samples(&grey), [102, 128]);
    let inks = File { layers: -1, ..row(4, 8, 1, &[&[178], &[255], &[255], &[255], &[128]]) };
    assert_eq!(samples(&inks), [102, 255, 255, 128]);
    let lab = File { layers: -1, ..row(9, 8, 1, &[&[255], &[128], &[128], &[255]]) };
    assert_eq!(read(&lab).raster.samples().len(), 4);
}

#[test]
fn packed_rows_are_unpacked() {
    for (large, depth, mode, count) in
        [(false, 8u16, 3, 3), (true, 8, 3, 4), (true, 16, 1, 1), (false, 16, 4, 4)]
    {
        let len = 200 * 9 * usize::from(depth / 8);
        let channels: Vec<Vec<u8>> = (0..count).map(|i| noise(len, i + 1)).collect();
        let plain = File { large, depth, mode, size: (200, 9), channels, ..PLAIN };
        let packed = File { packed: true, ..plain.clone() };
        assert!(packed.bytes().len() < plain.bytes().len());
        assert_eq!(samples(&packed), samples(&plain), "{large} {depth} {mode}");
    }
}

#[test]
fn what_else_a_file_says_is_given() {
    let jpeg = [&[0, 0, 0, 1][..], &[0; 24], &[0xFF, 0xD8, 0xFF, 1]].concat();
    let resources = vec![
        (0x3ED, vec![1, 2, 3]),
        (0x40F, b"profile".to_vec()),
        (0x40C, jpeg),
        (0x421, vec![0, 0, 0, 1, 1]),
    ];
    let file = File { resources, layers: -1, ..row(3, 8, 1, &[&[1], &[2], &[3], &[255]]) };
    let info = probe(&file.bytes(), Limits::default()).unwrap();
    assert_eq!((info.width, info.height, info.mode, info.depth), (1, 1, Mode::Rgb, 8));
    assert!(info.alpha && info.picture);
    assert_eq!(info.icc.as_deref(), Some(&b"profile"[..]));
    assert_eq!(thumbnail(&file.bytes()), Some(&[0xFF, 0xD8, 0xFF, 1][..]));
    // Saved without the picture of all layers: what is there is nothing.
    let without = File { resources: vec![(0x421, vec![0, 0, 0, 1, 0])], ..file.clone() };
    assert!(!probe(&without.bytes(), Limits::default()).unwrap().picture);
    assert_eq!(decode(&without.bytes(), Limits::default()), Err(Error::NoPicture));
    assert_eq!(thumbnail(&without.bytes()), None);
}

#[test]
fn a_file_cut_short_is_shown_as_far_as_it_goes() {
    // Where greens and blues are not there it is grey, by the colour before.
    let file =
        File { size: (2, 2), ..row(3, 8, 2, &[&[10, 20, 30, 40], &[50, 60, 70, 80], &[90; 4]]) };
    let data = file.bytes();
    let cut = |missing: usize| {
        let image = decode(&data[..data.len() - missing], Limits::default()).unwrap();
        assert!(!image.complete);
        image.raster.samples().to_vec()
    };
    assert_eq!(cut(4), [10, 50, 50, 20, 60, 60, 30, 70, 70, 40, 80, 80]);
    assert_eq!(cut(6), [10, 50, 50, 20, 60, 60, 30, 30, 30, 40, 40, 40]);
    assert_eq!(cut(11), [10, 10, 10, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    // Anywhere, and changed anywhere: an answer each time, and never a whole one of a part.
    let noisy = (0..4).map(|i| noise(60, i + 1)).collect();
    let resources = vec![(0x40F, vec![1; 9]), (0x40C, vec![0; 30])];
    for (packed, large) in [(false, false), (true, false), (true, true)] {
        let channels: Vec<Vec<u8>> = Clone::clone(&noisy);
        let resources = resources.clone();
        let file = File { size: (12, 5), layers: -1, packed, large, channels, resources, ..PLAIN };
        let good = file.bytes();
        for i in 0..good.len() {
            let whole = decode(&good[..i], Limits::default()).is_ok_and(|image| image.complete);
            assert!(!whole, "{i} of {}", good.len());
            for v in [0, 1, 0x7F, 0x80, 0xFF] {
                let mut data = good.clone();
                data[i] = v;
                let limits = Limits { max_pixels: 1 << 16, ..Limits::default() };
                let _whatever = (decode(&data, limits), probe(&data, limits), thumbnail(&data));
            }
        }
    }
}

#[test]
fn what_is_none_is_refused() {
    let good = row(3, 8, 1, &[&[1], &[2], &[3]]).bytes();
    let is = |data: &[u8]| probe(data, Limits::default()).err();
    assert_eq!(is(&good), None);
    for (at, v) in [
        (0, b'x'),
        (13, 2),
        (12, 1),
        (17, 0),
        (21, 0),
        (23, 9),
        (23, 1),
        (25, 5),
        (25, 0),
        (25, 10),
    ] {
        let mut data = good.clone();
        data[at] = v;
        assert!(matches!(is(&data), Some(Error::Corrupt(_))), "{at}: {v}");
    }
    let mut data = good.clone();
    data[5] = 3;
    assert!(matches!(is(&data), Some(Error::Unsupported(_))));
    for len in 0..26 {
        assert_eq!(is(&good[..len]), Some(Error::Truncated), "{len}");
    }
    assert!(matches!(is(b"GIF89a"), Some(Error::Corrupt(_))));
    // Packed as only layers are.
    let mut data = good.clone();
    let at = data.len() - 4;
    data[at] = 2;
    assert!(matches!(decode(&data, Limits::default()), Err(Error::Unsupported(_))));
}

#[test]
fn limits_are_applied_before_anything_is_made() {
    let data = File { size: (20, 10), ..row(1, 8, 20, &[&[7; 200]]) }.bytes();
    let with = |max_side, max_pixels, max_work| {
        decode(&data, Limits { max_side, max_pixels, max_work }).map(|_| ())
    };
    let mut work = 0;
    decode_metered(&data, Limits::default(), &mut work).unwrap();
    let large = Err(Error::TooLarge { width: 20, height: 10 });
    assert_eq!(with(20, 200, work), Ok(()));
    assert_eq!((with(19, 200, work), with(20, 199, work)), (large, large));
    assert_eq!(with(20, 200, work - 1), Err(Error::WorkLimit));
    let tall = File { size: (10, 20), ..row(1, 8, 10, &[&[7; 200]]) }.bytes();
    let side = |max_side| decode(&tall, Limits { max_side, ..Limits::default() }).is_ok();
    assert_eq!((side(10), side(19), side(20)), (false, false, true));
}

#[test]
fn errors_say_what_they_are() {
    let large = Error::TooLarge { width: 71, height: 72 }.to_string();
    assert!(large.contains("71") && large.contains("72"), "{large}");
    assert!(Error::Corrupt("this").to_string().ends_with("this"));
    assert!(Error::Unsupported("that").to_string().ends_with("that"));
    assert_ne!(Error::NoPicture.to_string(), Error::WorkLimit.to_string());
}
