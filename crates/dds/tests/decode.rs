//! `DirectDraw` surfaces made here: every kind of pixel, sizes, what else a file says, damage and limits.
#![expect(
    clippy::unwrap_used,
    reason = "a test: small files made here, where a failure is a test failure"
)]

mod common;

use common::{Said, file, noise};
use paranoid_dds::{Channels, Error, Limits, Look, decode, decode_light, decode_metered, probe};

/// One pixel, as it is shown.
fn shown(said: Said, pixel: &[u8]) -> Vec<u8> {
    let image = decode(&file(said, (1, 1), 1, pixel), Limits::default()).unwrap();
    assert!(image.complete, "{said:?}");
    image.raster.into_samples()
}

fn number(number: u32) -> Said {
    Said::Numbered(number, 0)
}

#[test]
fn bits_by_masks() {
    let of = |flags, bits, masks, pixel: u32| {
        let bytes = pixel.to_le_bytes();
        shown(Said::Bits(flags, bits, masks), &bytes[..usize::try_from(bits / 8).unwrap()])
    };
    let argb = [0xFF_0000, 0xFF00, 0xFF, 0xFF00_0000];
    assert_eq!(of(0x41, 32, argb, 0x8001_0203), [1, 2, 3, 0x80]);
    // (There is alpha only if it is said.)
    assert_eq!(of(0x40, 32, argb, 0x8001_0203), [1, 2, 3]);
    assert_eq!(of(0x40, 24, argb, 0x01_0203), [1, 2, 3]);
    assert_eq!(of(0x41, 16, [0xF00, 0xF0, 0xF, 0xF000], 0x8F01), [255, 0, 17, 136]);
    assert_eq!(of(0x41, 16, [0x7C00, 0x3E0, 0x1F, 0x8000], 0x83F0), [0, 255, 132, 255]);
    assert_eq!(of(0x40, 16, [0xF800, 0x7E0, 0x1F, 0], 0x8410), [132, 130, 132]);
    assert_eq!(of(0x2_0000, 8, [0xFF, 0, 0, 0], 7), [7, 7, 7]);
    assert_eq!(of(0x2_0001, 16, [0xFF, 0, 0, 0xFF00], 0x0907), [7, 7, 7, 9]);
    assert_eq!(of(2, 8, [0, 0, 0, 0xFF], 9), [0, 0, 0, 9]);
    let ten = [0x3FF, 0xF_FC00, 0x3FF0_0000, 0xC000_0000];
    assert_eq!(of(0x41, 32, ten, 0x4000_03FF | 512 << 10), [255, 128, 0, 85]);
    // Masks of any sort: with holes, on top of each other, all bits.
    assert_eq!(of(0x40, 32, [u32::MAX, 0x8000_0001, 0, 0], u32::MAX), [255, 255, 0]);
    // A palette comes before the pixels.
    let mut own = vec![0; 1024];
    own[8..12].copy_from_slice(&[10, 20, 30, 40]);
    own.push(2);
    let palette = Said::Bits(0x20, 8, [0; 4]);
    assert_eq!(shown(palette, &own), [10, 20, 30, 40]);
    // (Its fourth bytes are no alpha when they are all the same.)
    for v in [0, 255] {
        own.iter_mut().take(1024).skip(3).step_by(4).for_each(|slot| *slot = v);
        assert_eq!(shown(palette, &own), [10, 20, 30]);
    }
}

#[test]
fn numbers_of_every_kind() {
    let halves = |all: &[u16]| all.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    let floats = |all: &[f32]| all.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>();
    // Bytes, 16 bits, with a sign and without. (One is grey, two are red and green.)
    assert_eq!(shown(number(28), &[1, 2, 3, 4]), [1, 2, 3, 4]);
    assert_eq!(shown(number(87), &[1, 2, 3, 4]), [3, 2, 1, 4]);
    assert_eq!(shown(number(88), &[1, 2, 3, 4]), [3, 2, 1]);
    assert_eq!(shown(number(61), &[5]), [5; 3]);
    assert_eq!(shown(number(49), &[5, 6]), [5, 6, 0]);
    assert_eq!(shown(number(65), &[5]), [0, 0, 0, 5]);
    assert_eq!(shown(number(31), &[0, 127, 0x80, 0x81]), [128, 255, 0, 0]);
    assert_eq!(shown(number(51), &[127, 0]), [255, 128, 0]);
    assert_eq!(shown(number(11), &halves(&[0xFFFF, 0, 0x8080, 0x0101])), [255, 0, 128, 1]);
    assert_eq!(shown(number(56), &halves(&[0x4040])), [64; 3]);
    assert_eq!(shown(number(37), &halves(&[0x7FFF, 0x8000])), [255, 0, 0]);
    // Light: halves and floats.
    assert_eq!(shown(number(10), &halves(&[0x3800, 0x4000, 0, 0x3800])), [188, 255, 0, 128]);
    assert_eq!(shown(number(34), &halves(&[0x3800, 0x3C00])), [188, 255, 0]);
    assert_eq!(shown(number(54), &halves(&[0x7E00])), [0; 3]);
    assert_eq!(shown(number(2), &floats(&[0.5, 9.0, -1.0, 1.0])), [188, 255, 0, 255]);
    assert_eq!(shown(number(6), &floats(&[0.0, 1.0, 0.5])), [0, 255, 188]);
    assert_eq!(shown(number(41), &floats(&[0.5])), [188; 3]);
    for (name, bytes, expected) in [
        (111u32, halves(&[0x3800]), vec![188; 3]),
        (112, halves(&[0x3800, 0]), vec![188, 0, 0]),
        (113, halves(&[0x3800, 0, 0, 0x3C00]), vec![188, 0, 0, 255]),
        (114, floats(&[0.5]), vec![188; 3]),
        (115, floats(&[0.5, 0.0]), vec![188, 0, 0]),
        (116, floats(&[0.5, 0.0, 1.0, 0.0]), vec![188, 0, 255, 0]),
        (36, halves(&[0xFFFF, 0, 0, 0xFFFF]), vec![255, 0, 0, 255]),
        (110, halves(&[0x7FFF, 0x8001, 0, 0x7FFF]), vec![255, 0, 128, 255]),
    ] {
        assert_eq!(shown(Said::Named(name.to_le_bytes()), &bytes), expected, "{name}");
    }
    // Small floats: 1, 1/2 and 1/4. And three with one exponent: 1/2, 1 and none.
    let small: u32 = 15 << 6 | (14 << 6) << 11 | (13 << 5) << 22;
    assert_eq!(shown(number(26), &small.to_le_bytes()), [255, 188, 137]);
    let shared: u32 = 128 | 256 << 9 | 16 << 27;
    assert_eq!(shown(number(67), &shared.to_le_bytes()), [188, 255, 0]);
    let brighter: u32 = 511 | 31 << 27;
    let data = file(number(67), (1, 1), 1, &brighter.to_le_bytes());
    let (light, _) = decode_light(&data, 0, Limits::default()).unwrap();
    assert_eq!(light.samples(), [65_408.0, 0.0, 0.0]);
}

#[test]
fn alpha_is_what_the_file_says_it_is() {
    let pixel = [50, 100, 0, 100];
    assert_eq!(shown(Said::Numbered(28, 1), &pixel), [50, 100, 0, 100]);
    // Mixed with colours; none at all.
    assert_eq!(shown(Said::Numbered(28, 2), &pixel), [128, 255, 0, 100]);
    assert_eq!(shown(Said::Numbered(28, 3), &pixel), [50, 100, 0]);
    let half = [0.25f32, 0.5, 0.0, 0.5].map(f32::to_le_bytes).concat();
    assert_eq!(shown(Said::Numbered(2, 2), &half), [188, 255, 0, 128]);
    // (Where it is none or all, there is nothing to take out.)
    for (a, red) in [(0.0f32, 137), (1.0, 137), (0.25, 255)] {
        let own = [0.25, 0.0, 0.0, a].map(f32::to_le_bytes).concat();
        assert_eq!(shown(Said::Numbered(2, 2), &own)[0], red, "{a}");
    }
    // What is stored to be seen is light, too, when that is asked for.
    let data = file(number(28), (1, 1), 1, &[188, 255, 0, 51]);
    let (light, _) = decode_light(&data, 0, Limits::default()).unwrap();
    let near = light.samples().iter().zip([0.503, 1.0, 0.0, 0.2]);
    assert!(near.into_iter().all(|(a, b)| (a - b).abs() < 0.001), "{light:?}");
    // DXT2 and DXT4 have it so, in all else the same as DXT3 and DXT5.
    let square = [[0x88; 8], [0x10, 0x84, 0, 0, 0, 0, 0, 0]].concat();
    for (name, red) in [(b"DXT3", 132), (b"DXT2", 248)] {
        let data = file(Said::Named(*name), (4, 4), 1, &square);
        let image = decode(&data, Limits::default()).unwrap();
        assert_eq!(
            image.raster.samples()[..4],
            [red, if red == 132 { 130 } else { 244 }, red, 136]
        );
    }
}

#[test]
fn every_name_and_number_is_known() {
    let of = |said, len: usize| {
        let data = file(said, (4, 4), 1, &vec![0; len]);
        let info = probe(&data, Limits::default()).unwrap();
        assert!(decode(&data, Limits::default()).unwrap().complete, "{said:?}");
        // One byte less is not all of it: each is as large as it is.
        assert!(!decode(&data[..data.len() - 1], Limits::default()).unwrap().complete, "{said:?}");
        (info.alpha, info.light)
    };
    let (plain, clear, light) = ((false, false), (true, false), (false, true));
    for (number, len, expected) in [
        (2, 256, (true, true)),
        (13, 128, clear),
        (16, 128, light),
        (24, 64, clear),
        (26, 64, light),
        (35, 64, plain),
        (54, 32, light),
        (58, 32, plain),
        (63, 16, plain),
        (67, 64, light),
        (72, 8, clear),
        (83, 16, plain),
        (85, 32, plain),
        (86, 32, clear),
        (95, 16, light),
        (115, 32, clear),
        (191, 32, clear),
    ] {
        assert_eq!(of(Said::Numbered(number, 0), len), expected, "{number}");
    }
    for (name, len, expected) in [
        (b"DXT1", 8, clear),
        (b"DXT4", 16, clear),
        (b"DXT5", 16, clear),
        (b"ATI1", 8, plain),
        (b"BC4U", 8, plain),
        (b"BC4S", 8, plain),
        (b"BC5U", 16, plain),
        (b"BC5S", 16, plain),
    ] {
        assert_eq!(of(Said::Named(*name), len), expected, "{name:?}");
    }
    // (A name is one only where the file says there is one.)
    let mut data = file(Said::Bits(0x40, 32, [255, 255, 255, 0]), (1, 1), 1, &[7; 4]);
    data[84..88].copy_from_slice(b"DX10");
    assert_eq!(decode(&data, Limits::default()).unwrap().raster.samples(), [7; 3]);
}

#[test]
fn every_size_there_is() {
    // Sides of 5 and 3: 5 by 3, 2 by 1, 1 by 1. Each is of one level of grey.
    let grey = |v: u8, count: usize| vec![v; count];
    let pixels = [grey(10, 15), grey(20, 2), grey(30, 1)].concat();
    let data = file(number(61), (5, 3), 3, &pixels);
    let info = probe(&data, Limits::default()).unwrap();
    assert_eq!((info.width, info.height, info.levels), (5, 3, 3));
    assert_eq!((info.alpha, info.light), (false, false));
    let of = |level, limits| decode_metered(&data, level, Look::default(), limits, &mut 0);
    for (level, size, v) in [(0, (5, 3), 10), (1, (2, 1), 20), (2, (1, 1), 30), (9, (1, 1), 30)] {
        let image = of(level, Limits::default()).unwrap();
        let found = image.raster.size();
        assert_eq!((found.width(), found.height()), size);
        assert!(image.complete && image.raster.samples().iter().all(|&own| own == v), "{level}");
    }
    // Limits are for the one asked for.
    let small = Limits { max_side: 2, ..Limits::default() };
    assert_eq!(of(0, small), Err(Error::TooLarge { width: 5, height: 3 }));
    assert!(of(1, small).is_ok());
    // More sizes than there can be are as many as there can be.
    let many = file(number(61), (5, 3), 99, &pixels);
    assert_eq!(probe(&many, Limits::default()).unwrap().levels, 3);
    // In squares: 8 by 8 is four of them, and those of 4, 2 and 1 are one each.
    let square = |v: u8| [[v, v, 0, 0, 0, 0, 0, 0]; 1].concat();
    let pixels = [square(1).repeat(4), square(2), square(3), square(4)].concat();
    let data = file(number(80), (8, 8), 4, &pixels);
    for level in 0..4u8 {
        let image = decode_metered(&data, level.into(), Look::default(), Limits::default(), &mut 0);
        let image = image.unwrap();
        assert!(image.complete && image.raster.samples()[0] == level + 1, "{level}");
    }
    // Of a volume, all its layers come before the next size.
    let mut data = file(number(61), (2, 2), 2, &[grey(7, 12), grey(8, 1)].concat());
    data[24] = 3;
    data[114] = 0x20;
    let image = decode_metered(&data, 1, Look::default(), Limits::default(), &mut 0).unwrap();
    assert_eq!(image.raster.samples(), [8; 3]);
}

#[test]
fn a_damaged_file_is_shown_as_far_as_it_goes() {
    for (said, each) in
        [(number(28), 4), (number(98), 1), (number(71), 0), (Said::Named(*b"ATI2"), 1)]
    {
        let len = if each == 0 { 7 * 5 * 8 } else { 27 * 19 * each };
        let len = if each == 1 { 7 * 5 * 16 } else { len };
        let mut pixels = noise(len, 3);
        // (All are BC7's sixth way at most, so that there is something to be seen.)
        pixels.chunks_mut(16).for_each(|square| square[0] |= 0x20);
        let data = file(said, (27, 19), 1, &pixels);
        let start = data.len() - len;
        let whole = decode(&data, Limits::default()).unwrap();
        assert!(whole.complete);
        for cut in 0..data.len() {
            let found = decode(&data[..cut], Limits::default());
            if cut < start {
                assert_eq!(found, Err(Error::Truncated), "{cut}");
                continue;
            }
            let found = found.unwrap();
            assert!(!found.complete);
            let pairs = found.raster.samples().iter().zip(whole.raster.samples());
            assert!(pairs.into_iter().all(|(&a, &b)| a == b || a == 0), "{cut}");
        }
    }
}

#[test]
fn what_is_no_such_file_is_refused() {
    let refused = |data: &[u8]| decode(data, Limits::default()).unwrap_err();
    assert!(matches!(refused(b"DDX and more"), Error::Corrupt(_)));
    assert!(matches!(refused(&file(number(61), (0, 4), 1, &[])), Error::Corrupt(_)));
    for said in [
        number(3),
        number(0),
        number(192),
        Said::Named(*b"UYVY"),
        Said::Bits(0x200, 16, [0; 4]),
        Said::Bits(0x40, 0, [0; 4]),
        Said::Bits(0x40, 64, [0; 4]),
        Said::Bits(0x20, 16, [0; 4]),
    ] {
        assert!(
            matches!(refused(&file(said, (4, 4), 1, &[0; 99])), Error::Unsupported(_)),
            "{said:?}"
        );
    }
}

#[test]
fn limits_are_kept() {
    let data = file(number(98), (6, 9), 1, &noise(6 * 16, 1));
    let limits = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    let image = decode(&data, limits(9, 54)).unwrap();
    assert_eq!(image.raster.channels(), Channels::RGBA);
    for limits in [limits(8, 54), limits(9, 53)] {
        assert_eq!(decode(&data, limits), Err(Error::TooLarge { width: 6, height: 9 }));
        assert_eq!(probe(&data, limits), Err(Error::TooLarge { width: 6, height: 9 }));
    }
    let mut work = 0;
    decode_metered(&data, 0, Look::default(), Limits::default(), &mut work).unwrap();
    assert_eq!(work, 8 * 12 * 24);
    let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() });
    assert!(with(work).is_ok());
    assert_eq!(with(work - 1), Err(Error::WorkLimit));
}
