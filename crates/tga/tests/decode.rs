//! What a TGA file says beyond what the reference reads: its corner, its alpha, its palette's first number; and what
//! it may be besides right.
#![expect(
    clippy::unwrap_used,
    reason = "a test: small files made here, where a failure is a test failure"
)]

mod common;

use common::{File, noise};
use paranoid_tga::{Channels, Error, Image, Limits, decode, decode_metered, probe};

fn read(data: &[u8]) -> Image {
    decode(data, Limits::default()).unwrap()
}

/// A grey picture of three by two: 1 to 6 as they are stored.
fn six(how: u8) -> File {
    File { kind: 3, size: (3, 2), bits: 8, how, palette: None, pixels: vec![1, 2, 3, 4, 5, 6] }
}

/// The end of a file of version 2.0 whose alpha is of this kind.
fn foot(data: &[u8], alpha: u8) -> Vec<u8> {
    let at = u32::try_from(data.len()).unwrap().to_le_bytes();
    [data, &[0; 494], &[alpha], &at, &[0; 4], b"TRUEVISION-XFILE.\0"].concat()
}

#[test]
fn a_picture_may_begin_at_any_corner() {
    for (how, expected) in [
        (0x00, [4, 5, 6, 1, 2, 3]),
        (0x10, [6, 5, 4, 3, 2, 1]),
        (0x20, [1, 2, 3, 4, 5, 6]),
        (0x30, [3, 2, 1, 6, 5, 4]),
    ] {
        for kind in [3, 11] {
            let image = read(&File { kind, ..six(how) }.bytes());
            assert!(image.complete && image.raster.samples() == expected, "{how:#x}");
        }
    }
}

#[test]
fn alpha_is_what_the_file_says_of_it() {
    let with = |how: u8, pixels: &[u8]| {
        let size = (u16::try_from(pixels.len() / 4).unwrap(), 1);
        File { kind: 2, size, bits: 32, how, palette: None, pixels: pixels.to_vec() }.bytes()
    };
    // (Blue, green, red, alpha.)
    let some = [10, 20, 30, 128, 1, 2, 3, 0];
    let straight = [30, 20, 10, 128, 3, 2, 1, 0];
    assert_eq!(read(&with(8, &some)).raster.samples(), straight);
    // Not counted in the header, it is taken for alpha all the same, unless all of it is 0.
    assert_eq!(read(&with(0, &some)).raster.samples(), straight);
    let clear = [10, 20, 30, 0, 1, 2, 3, 0];
    assert_eq!(read(&with(0, &clear)).raster.samples(), [30, 20, 10, 255, 3, 2, 1, 255]);
    assert_eq!(read(&with(8, &clear)).raster.samples(), [30, 20, 10, 0, 3, 2, 1, 0]);
    // A file's end may say that there is none, that there is, or that the colours are less by it already.
    for alpha in 0..3 {
        let image = read(&foot(&with(8, &some), alpha));
        assert_eq!(
            (image.raster.channels(), image.raster.samples()),
            (Channels::RGB, &[30, 20, 10, 3, 2, 1][..])
        );
    }
    assert_eq!(read(&foot(&with(0, &clear), 3)).raster.samples(), [30, 20, 10, 0, 3, 2, 1, 0]);
    assert_eq!(read(&foot(&with(8, &some), 4)).raster.samples(), [60, 40, 20, 128, 0, 0, 0, 0]);
    // One bit of it.
    let one = |how: u8| File {
        kind: 2,
        size: (2, 1),
        bits: 16,
        how,
        palette: None,
        pixels: vec![0x1F, 0x80, 0xE0, 0x03],
    };
    assert_eq!(read(&one(1).bytes()).raster.samples(), [0, 0, 255, 255, 0, 255, 0, 0]);
    assert_eq!(read(&one(0).bytes()).raster.samples(), [0, 0, 255, 0, 255, 0]);
    assert_eq!(read(&foot(&one(1).bytes(), 0)).raster.channels(), Channels::RGB);
    // Of 15 bits there is none.
    let fifteen = File { bits: 15, ..one(1) }.bytes();
    assert_eq!(read(&fifteen).raster.samples(), [0, 0, 255, 0, 255, 0]);
}

#[test]
fn a_palettes_numbers_may_begin_anywhere() {
    let colours = vec![1, 2, 3, 4, 5, 6];
    let file = File {
        kind: 1,
        size: (2, 1),
        bits: 8,
        how: 0,
        palette: Some((7, 24, colours.clone())),
        pixels: vec![8, 7],
    };
    let image = read(&file.bytes());
    assert!(image.complete && image.raster.samples() == [6, 5, 4, 3, 2, 1]);
    // One it does not have is nothing, and the picture is not whole.
    for pixels in [vec![9, 7], vec![6, 7]] {
        let image = read(&File { pixels, ..file.clone() }.bytes());
        assert!(!image.complete && image.raster.samples() == [0, 0, 0, 3, 2, 1]);
    }
    let palette = Some((300, 24, colours));
    let wide = File { bits: 16, palette, pixels: vec![0x2D, 1, 0x2C, 1], ..file };
    assert_eq!(read(&wide.bytes()).raster.samples(), [6, 5, 4, 3, 2, 1]);
}

#[test]
fn a_file_cut_short_is_shown_as_far_as_it_goes() {
    for packed in [0, 8] {
        let pixels = noise(40 * 30 * 3, 5);
        let file =
            File { kind: 2 | packed, size: (40, 30), bits: 24, how: 0x20, palette: None, pixels };
        let data = file.bytes();
        let whole = read(&data);
        assert!(whole.complete);
        for len in (23..data.len()).step_by(37) {
            let image = read(data.get(..len).unwrap());
            assert!(!image.complete, "{len} bytes");
            let known = (len - 23) / 3 * 9 / 10 * 3;
            let same = image.raster.samples().iter().zip(whole.raster.samples());
            assert!(same.take(known.saturating_sub(3)).all(|(a, b)| a == b), "{len} bytes");
        }
    }
    let empty = decode(six(0).bytes().get(..18).unwrap(), Limits::default()).unwrap();
    assert!(!empty.complete && empty.raster.samples() == [0; 6]);
}

#[test]
fn what_is_none_is_refused() {
    let good = six(0).bytes();
    assert_eq!(probe(&good, Limits::default()).unwrap().channels, Channels::GREY);
    for (at, v) in [
        (1, 2),
        (2, 0),
        (2, 4),
        (2, 1),
        (2, 32),
        (12, 0),
        (14, 0),
        (16, 7),
        (16, 24),
        (17, 0x40),
        (17, 0x80),
    ] {
        let mut data = good.clone();
        *data.get_mut(at).unwrap() = v;
        assert_eq!(
            probe(&data, Limits::default()).err(),
            Some(Error::Corrupt("no header a TGA has")),
            "{at}: {v}"
        );
    }
    assert_eq!(probe(good.get(..17).unwrap(), Limits::default()), Err(Error::Truncated));
}

#[test]
fn limits_are_applied_before_anything_is_made() {
    let data = six(0).bytes();
    let with = |max_side, max_pixels, max_work| {
        decode(&data, Limits { max_side, max_pixels, max_work }).map(|_| ())
    };
    let mut work = 0;
    decode_metered(&data, Limits::default(), &mut work).unwrap();
    let large = Err(Error::TooLarge { width: 3, height: 2 });
    assert_eq!(with(3, 6, work), Ok(()));
    assert_eq!((with(2, 6, work), with(3, 5, work)), (large, large));
    assert_eq!(with(3, 6, work - 1), Err(Error::WorkLimit));
    // One that is higher than it is wide.
    let tall = File { size: (2, 3), ..six(0) }.bytes();
    let side = |max_side| decode(&tall, Limits { max_side, ..Limits::default() }).is_ok();
    assert_eq!((side(1), side(2), side(3)), (false, false, true));
}

#[test]
fn a_place_that_is_nought_says_nothing_of_alpha() {
    // The end says that nothing is said, by a place of 0; and the byte that would be read from there is 0.
    let mut pixels = [1, 2, 3, 0].repeat(200);
    *pixels.get_mut(3).unwrap() = 128;
    let data = File { kind: 2, size: (200, 1), bits: 32, how: 8, palette: None, pixels }.bytes();
    assert_eq!(data.get(494), Some(&0));
    let data = [&data[..], &[0; 8], b"TRUEVISION-XFILE.\0"].concat();
    let image = read(&data);
    assert_eq!(image.raster.channels(), Channels::RGBA);
    assert_eq!(image.raster.samples().get(..4), Some(&[3, 2, 1, 128][..]));
}

#[test]
fn errors_say_what_they_are() {
    let large = Error::TooLarge { width: 71, height: 72 }.to_string();
    assert!(large.contains("71") && large.contains("72"), "{large}");
    assert!(Error::Corrupt("this").to_string().ends_with("this"));
    assert_ne!(Error::Truncated.to_string(), Error::WorkLimit.to_string());
}
