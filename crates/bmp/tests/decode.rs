//! What a bitmap may be besides right: cut short, too large, or none at all; and those in icons.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    reason = "a test: small files made here, where a failure is a test failure"
)]

mod common;

use common::{bitmap, file};
use paranoid_bmp::{
    Channels, Error, Image, Limits, decode, decode_icon, decode_metered, probe, probe_icon,
};

fn read(data: &[u8]) -> Image {
    decode(data, Limits::default()).unwrap()
}

/// Red, green, blue and white, blue first and with a byte to spare.
const COLOURS: [u8; 16] = [0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0];
const R: [u8; 3] = [255, 0, 0];
const G: [u8; 3] = [0, 255, 0];
const B: [u8; 3] = [0, 0, 255];
const NOTHING: [u8; 3] = [0; 3];

#[test]
fn runs_go_where_they_say() {
    let eight = |size: (i32, i32), runs: &[u8]| {
        let image = read(&file(size, 8, 1, &COLOURS, runs));
        (image.raster.samples().to_vec(), image.complete)
    };
    // Two green; to the next row; one blue by itself, one red, one white (and a byte to make four).
    let (pixels, whole) = eight((3, 2), &[2, 1, 0, 0, 0, 3, 2, 0, 3, 0, 0, 1]);
    assert!(whole);
    assert_eq!(pixels, [B, R, [255; 3], G, G, R].concat());
    // One right and one up; past the row's end is nowhere, and does not go on to the next.
    let (pixels, whole) = eight((2, 2), &[0, 2, 1, 1, 9, 1, 0, 1]);
    assert_eq!((pixels, whole), ([R, G, R, R].concat(), true));
    // Rows and rows, more than there are.
    let (pixels, whole) = eight((1, 2), &[1, 1, 0, 0, 1, 2, 0, 0, 1, 1, 0, 0]);
    assert_eq!((pixels, whole), ([B, G].concat(), true));
    // The end before the end: what comes after the row it is on is nothing.
    for cut in [&[1, 1, 0, 0, 1, 2][..], &[1, 1, 0, 0, 0, 4, 2]] {
        let (pixels, whole) = eight((2, 3), cut);
        assert_eq!((pixels, whole), ([NOTHING, NOTHING, B, R, G, R].concat(), false));
    }
    // Two to a byte, one after the other, and by themselves.
    let image = read(&file((5, 1), 4, 2, &COLOURS, &[3, 0x12, 0, 3, 0x21, 0x30, 0, 1]));
    assert_eq!(image.raster.samples(), [G, B, G, B, G].concat());
}

#[test]
fn a_file_cut_short_is_shown_as_far_as_it_goes() {
    // Rows from the bottom up, each of four bytes: 1 2, 3 4, 5 6 in three channels need eight.
    let pixels: Vec<u8> = (1..=24).collect();
    let data = file((2, 3), 24, 0, &[], &pixels);
    let whole = read(&data);
    assert!(whole.complete);
    assert_eq!(whole.raster.samples()[..6], [19, 18, 17, 22, 21, 20]);
    for missing in 1..=24 {
        let image = read(&data[..data.len() - missing]);
        assert!(!image.complete, "{missing} missing");
        let known = (24 - missing) / 8;
        let from = (3 - known) * 6;
        assert_eq!(image.raster.samples()[from..], whole.raster.samples()[from..]);
        let above = (3usize - known).saturating_sub(1) * 6;
        assert!(image.raster.samples()[..above].iter().all(|&v| v == 0), "{missing} missing");
    }
    // Every one of BMP Suite's good files, anywhere at all.
    for name in ["pal4rle", "pal8os2", "rgb32bf", "pal8v5", "rgb16-565pal"] {
        let data = std::fs::read(format!("/opt/bmpsuite/g/{name}.bmp")).unwrap();
        for len in (0..data.len()).step_by(data.len() / 300 + 1) {
            assert!(!decode(&data[..len], Limits::default()).is_ok_and(|image| image.complete));
        }
    }
}

#[test]
fn colours_may_be_any_bits() {
    let of = |masks: [u32; 3], pixel: u32| {
        let masks = masks.map(u32::to_le_bytes).concat();
        read(&file((1, 1), 32, 3, &masks, &pixel.to_le_bytes())).raster.samples().to_vec()
    };
    assert_eq!(of([0xFF, 0xFF00, 0xFF_0000], 0x0003_0201), [1, 2, 3]);
    assert_eq!(of([0xFFFF_0000, 0xFFFF, 0], 0x8000_FFFF), [128, 255, 0]);
    assert_eq!(of([0xFFFF_FFFF, 1, 0x8000_0000], 0x7FFF_FFFF), [127, 255, 0]);
    // A number the palette does not have is black, and the picture not whole.
    let image = read(&file((2, 1), 8, 0, &COLOURS, &[1, 4, 0, 0]));
    assert_eq!((image.raster.samples(), image.complete), (&[G, NOTHING].concat()[..], false));
}

#[test]
fn a_palette_ends_where_the_pixels_begin() {
    // It says 0, for all 256 colours, and has room for four: the fifth is not the first pixels.
    let mut data = file((4, 2), 8, 0, &COLOURS, &[0, 1, 2, 3, 4, 3, 2, 1]);
    data.splice(46..50, [0; 4]);
    let image = read(&data);
    let expected = [NOTHING, [255; 3], B, G, R, G, B, [255; 3]].concat();
    assert_eq!((image.raster.samples(), image.complete), (&expected[..], false));
}

#[test]
fn a_bitmap_in_an_icon_has_a_mask_or_alpha() {
    let icon = |data: &[u8]| decode_icon(data, Limits::default(), &mut 0).unwrap();
    // Two by two, numbers and then a mask, both from the bottom up: the first below and the last above clear.
    let inside = [1, 2, 0, 0, 0, 3, 0, 0, 0x80, 0, 0, 0, 0x40, 0, 0, 0];
    let data = bitmap((2, 4), 8, 0, &COLOURS, &inside);
    assert_eq!(probe_icon(&data), Ok((2, 2, 8)));
    let image = icon(&data);
    assert!(image.complete && image.raster.channels() == Channels::RGBA);
    let expected = [255, 0, 0, 255, 255, 255, 255, 0, 0, 255, 0, 0, 0, 0, 255, 255];
    assert_eq!(image.raster.samples(), expected);
    // Without the mask nothing is clear.
    let image = icon(&data[..data.len() - 8]);
    assert!(image.complete && image.raster.samples().iter().skip(3).step_by(4).all(|&a| a == 255));
    // A fourth byte is alpha, and then the mask is not looked at; but not when all of it is 0.
    let four = [1, 2, 3, 0, 4, 5, 6, 9, 0x80, 0, 0, 0];
    assert_eq!(icon(&bitmap((2, 2), 32, 0, &[], &four)).raster.samples(), [3, 2, 1, 0, 6, 5, 4, 9]);
    let none = [1, 2, 3, 0, 4, 5, 6, 0, 0x80, 0, 0, 0];
    assert_eq!(
        icon(&bitmap((2, 2), 32, 0, &[], &none)).raster.samples(),
        [3, 2, 1, 0, 6, 5, 4, 255]
    );
    // In a file it is nothing.
    assert_eq!(read(&file((2, 1), 32, 0, &[], &four)).raster.samples(), [3, 2, 1, 6, 5, 4]);
}

#[test]
fn what_is_none_is_refused() {
    let good = file((2, 1), 24, 0, &[], &[0; 8]);
    let is = |data: &[u8]| probe(data, Limits::default());
    let info = is(&good).unwrap();
    assert_eq!((info.width, info.height, info.alpha, info.bits), (2, 1, false, 24));
    for (at, v) in [
        (0, b'x'),
        (1, b'x'),
        (14, 41 + 40),
        (14, 11),
        (18, 0),
        (21, 0x80),
        (22, 0),
        (28, 5),
        (28, 0),
        (30, 1),
        (30, 9),
    ] {
        let mut data = good.clone();
        data[at] = v;
        assert!(matches!(is(&data), Err(Error::Corrupt(_))), "{at}: {v}");
    }
    for len in 0..54 {
        assert_eq!(is(&good[..len]), Err(Error::Truncated), "{len} bytes");
    }
}

#[test]
fn limits_are_applied_before_anything_is_made() {
    let data = file((20, -10), 24, 0, &[], &[]);
    let with = |max_side, max_pixels, max_work| {
        decode(&data, Limits { max_side, max_pixels, max_work }).map(|_| ())
    };
    let mut work = 0;
    decode_metered(&data, Limits::default(), &mut work).unwrap();
    let large = Err(Error::TooLarge { width: 20, height: 10 });
    assert_eq!(with(20, 200, work), Ok(()));
    assert_eq!((with(19, 200, work), with(20, 199, work)), (large, large));
    assert_eq!(with(20, 200, work - 1), Err(Error::WorkLimit));
    // One that is higher than it is wide.
    let tall = file((2, 3), 24, 0, &[], &[]);
    let side = |max_side| decode(&tall, Limits { max_side, ..Limits::default() }).is_ok();
    assert_eq!((side(1), side(2), side(3)), (false, false, true));
    let icon = decode_icon(
        &bitmap((20, 20), 24, 0, &[], &[0; 4]),
        Limits { max_work: work / 2, ..Limits::default() },
        &mut 0,
    );
    assert_eq!(icon, Err(Error::WorkLimit));
}

#[test]
fn alpha_that_is_nought_all_over_is_none() {
    let masks = [0xFF_0000u32, 0xFF00, 0xFF, 0xFF00_0000].map(u32::to_le_bytes).concat();
    let of = |pixels: &[u8]| read(&file((2, 1), 32, 6, &masks, pixels)).raster.samples().to_vec();
    assert_eq!(of(&[1, 2, 3, 0, 4, 5, 6, 0]), [3, 2, 1, 255, 6, 5, 4, 255]);
    assert_eq!(of(&[1, 2, 3, 0, 4, 5, 6, 1]), [3, 2, 1, 0, 6, 5, 4, 1]);
    // An icon's fourth byte is no alpha when it is a colour.
    let masks = [0xFF00_0000u32, 0xFF00_0000, 0xFF00].map(u32::to_le_bytes).concat();
    let data = bitmap((1, 2), 32, 3, &masks, &[1, 2, 3, 4, 0, 0, 0, 0]);
    let icon = decode_icon(&data, Limits::default(), &mut 0).unwrap();
    assert_eq!(icon.raster.samples(), [4, 4, 2, 255]);
}

#[test]
fn runs_are_whole_when_their_rows_are() {
    // The last row ends, and nothing says that this is the end.
    let runs = [2, 1, 0, 0, 2, 2, 0, 0];
    assert!(read(&file((2, 2), 8, 1, &COLOURS, &runs)).complete);
    assert!(!read(&file((2, 2), 8, 1, &COLOURS, &runs[..6])).complete);
    // Without any palette there is no colour to show.
    assert!(!read(&file((2, 2), 8, 1, &[], &runs)).complete);
    // What OS/2 calls runs of 24 bits is a JPEG to Windows.
    let jpeg = decode(&file((1, 1), 24, 4, &[], &[1, 2, 3, 0]), Limits::default());
    assert_eq!(jpeg, Err(Error::Unsupported("a JPEG or a PNG inside")));
}

#[test]
fn errors_say_what_they_are() {
    let large = Error::TooLarge { width: 71, height: 72 }.to_string();
    assert!(large.contains("71") && large.contains("72"), "{large}");
    assert!(Error::Corrupt("this").to_string().ends_with("this"));
    assert!(Error::Unsupported("that").to_string().ends_with("that"));
    assert_ne!(Error::Truncated.to_string(), Error::WorkLimit.to_string());
}
