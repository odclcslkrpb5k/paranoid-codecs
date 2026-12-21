//! What the decoder reports and refuses: probing, damage, limits, the work meter, RGBA.
#![expect(
    clippy::arithmetic_side_effects,
    reason = "a test: built inputs, where a failure is a test failure"
)]

mod common;

use common::{Image, gif, image_bytes, indices, lzw, palette, sub_blocks};
use paranoid_gif::{Dispose, Error, Frames, Limits, probe};
use proptest::prelude::*;

fn image(width: u16, height: u16, interlace: bool, seed: u32) -> Image {
    Image {
        left: 0,
        top: 0,
        width,
        height,
        interlace,
        local: None,
        control: None,
        min_code_size: 4,
        indices: indices(usize::from(width) * usize::from(height), 16, seed),
        sub_block: 255,
        reset: true,
    }
}

fn one(image: &Image) -> Vec<u8> {
    gif(
        (image.width, image.height),
        Some((3, palette(16, 1))),
        0,
        None,
        std::slice::from_ref(image),
    )
}

fn first(data: &[u8]) -> Result<Option<paranoid_gif::Frame>, Error> {
    Frames::new(data, Limits::default())?.next_frame()
}

#[test]
fn probe_reads_the_screen_and_counts_the_images() {
    let mut images = vec![image(4, 3, false, 1), image(2, 2, true, 2)];
    images[1].left = 1;
    images[1].top = 1;
    let data = gif((6, 5), Some((3, palette(16, 1))), 7, Some(4), &images);
    let info = probe(&data, Limits::default()).unwrap();
    assert_eq!((info.width, info.height, info.background), (6, 5, 7));
    assert_eq!(info.global_palette, Some(palette(16, 1)));
    assert_eq!(info.images, 2);
    assert_eq!(info.loops, Some(4));
    let rect = info.first.unwrap();
    assert_eq!((rect.left, rect.top, rect.width, rect.height), (0, 0, 4, 3));
    // A loop count after the first image is found too, by the probe and as frames pass it.
    let mut late = gif((6, 5), None, 0, None, &images[..1]);
    late.pop();
    late.extend([0x21, 0xFF, 11]);
    late.extend(b"ANIMEXTS1.0");
    late.extend([3, 1, 0, 0, 0, 0x3B]);
    assert_eq!(probe(&late, Limits::default()).unwrap().loops, Some(0));
    let mut frames = Frames::new(&late, Limits::default()).unwrap();
    assert_eq!(frames.loops(), None);
    while frames.next_frame().unwrap().is_some() {}
    assert_eq!(frames.loops(), Some(0));
}

#[test]
fn what_is_not_a_gif_is_refused_by_name() {
    let good = one(&image(3, 3, false, 1));
    assert_eq!(probe(&good[..4], Limits::default()), Err(Error::Truncated));
    assert_eq!(probe(&good[..9], Limits::default()), Err(Error::Truncated));
    assert!(matches!(probe(b"\x89PNG\r\n\x1a\n...", Limits::default()), Err(Error::Corrupt(_))));
    assert!(matches!(
        probe(b"GIF90a\x01\0\x01\0\0\0\0", Limits::default()),
        Err(Error::Corrupt(_))
    ));
    // LZW code sizes GIF does not have.
    for size in [0, 1, 9, 12] {
        let mut data = good.clone();
        let at = data.iter().position(|&b| b == 0x2C).unwrap() + 10;
        data[at] = size;
        assert!(matches!(first(&data), Err(Error::Unsupported(_))), "code size {size}");
    }
    // A stray byte between blocks ends the images; what came before stands.
    let mut data = good.clone();
    let end = data.len() - 1;
    data[end] = 0x99;
    data.extend(image_bytes(&image(3, 3, false, 2)));
    let mut frames = Frames::new(&data, Limits::default()).unwrap();
    assert!(frames.next_frame().unwrap().unwrap().complete());
    assert_eq!(frames.next_frame(), Ok(None));
}

#[test]
fn limits_refuse_before_decoding() {
    let big = image(300, 200, false, 3);
    let data = one(&big);
    let tight = Limits { max_side: 299, ..Limits::default() };
    assert_eq!(probe(&data, tight), Err(Error::TooLarge { width: 300, height: 200 }));
    let tight = Limits { max_pixels: 59_999, ..Limits::default() };
    assert_eq!(Frames::new(&data, tight).err(), Some(Error::TooLarge { width: 300, height: 200 }));
    // An image larger than its screen is held to the limits on its own.
    let screen = gif((10, 10), Some((3, palette(16, 1))), 0, None, &[big]);
    let tight = Limits { max_pixels: 100, ..Limits::default() };
    let mut frames = Frames::new(&screen, tight).unwrap();
    assert_eq!(frames.next_frame(), Err(Error::TooLarge { width: 300, height: 200 }));
}

#[test]
fn work_is_charged_before_each_image() {
    let data = one(&image(64, 64, false, 4));
    let mut frames = Frames::new(&data, Limits::default()).unwrap();
    let walked = frames.spent();
    let frame = frames.next_frame().unwrap().unwrap();
    let all = frames.spent();
    // At least two units a pixel, and the image's data.
    assert!(all - walked >= 64 * 64 * 2, "{walked} {all}");
    // Pixels are paid for, not only data: one colour compresses to almost nothing, yet each of
    // its 65 536 pixels is charged.
    let mut flat = image(256, 256, false, 5);
    flat.indices = vec![3; 256 * 256];
    let flat = one(&flat);
    let mut frames = Frames::new(&flat, Limits::default()).unwrap();
    let walked = frames.spent();
    assert!(frames.next_frame().unwrap().is_some());
    assert!(frames.spent() - walked >= 256 * 256 * 2, "{walked} {}", frames.spent());
    // Exactly that allowance decodes it; one unit less refuses it, before decoding.
    let limits = Limits { max_work: all, ..Limits::default() };
    assert_eq!(Frames::new(&data, limits).unwrap().next_frame().unwrap(), Some(frame));
    let limits = Limits { max_work: all - 1, ..Limits::default() };
    let mut short = Frames::new(&data, limits).unwrap();
    assert_eq!(short.next_frame(), Err(Error::WorkLimit));
    assert_eq!(short.spent(), all);
    // The probe pays only for the walk.
    let limits = Limits { max_work: all / 2, ..Limits::default() };
    assert!(probe(&data, limits).is_ok());
}

#[test]
fn damaged_data_decodes_to_where_it_breaks_and_says_so() {
    for interlace in [false, true] {
        let img = image(20, 16, interlace, 5);
        let good = one(&img);
        let whole = first(&good).unwrap().unwrap();
        assert!(whole.complete());
        assert_eq!(whole.indices, img.indices);

        // The file ends inside the image data.
        let cut = first(&good[..good.len() / 2 + 20]).unwrap().unwrap();
        assert!(!cut.complete() && cut.decoded > 0, "{}", cut.decoded);
        let rgba = cut.rgba().unwrap();
        let rows = common::stored_rows(16, interlace);
        for (stored, &row) in rows.iter().enumerate() {
            for x in 0..20 {
                let decoded = stored * 20 + x < cut.decoded;
                let px = &rgba.samples()[(row * 20 + x) * 4..][..4];
                if decoded {
                    assert_eq!(cut.indices[row * 20 + x], img.indices[row * 20 + x]);
                    assert_eq!(px[3], 255);
                } else {
                    assert_eq!(px, [0, 0, 0, 0], "row {row}, x {x}: never decoded");
                }
            }
        }

        // A code that names nothing: the pixels before it stand.
        let stored: Vec<u8> =
            rows.iter().flat_map(|&r| img.indices[r * 20..(r + 1) * 20].to_vec()).collect();
        let mut codes = lzw(&stored[..100], 4, true);
        codes.truncate(codes.len() - 2);
        codes.extend([0xFF, 0xFF, 0xFF]);
        let mut data = good[..good.iter().position(|&b| b == 0x2C).unwrap() + 10].to_vec();
        data.push(4);
        data.extend(sub_blocks(&codes, 255));
        data.push(0x3B);
        let bad = first(&data).unwrap().unwrap();
        assert!(!bad.complete());
        assert!(bad.decoded >= 90 && bad.decoded <= 100, "{}", bad.decoded);
    }
    // More data than pixels: the rest is ignored, as giflib does.
    let img = image(5, 5, false, 6);
    let mut extra = img.clone();
    extra.indices.extend(indices(40, 16, 7));
    extra.height = 13;
    let mut data = one(&extra);
    let at = data.iter().position(|&b| b == 0x2C).unwrap() + 7;
    data[at] = 5;
    let frame = first(&data).unwrap().unwrap();
    assert!(frame.complete());
    assert_eq!(frame.indices, img.indices);
    assert_eq!(common::giflib(&data).unwrap().images[0].indices, img.indices);
}

#[test]
fn rgba_shows_palette_colours_and_transparency() {
    let mut img = image(4, 1, false, 8);
    img.indices = vec![0, 1, 2, 3];
    img.local = Some((0, vec![[10, 20, 30], [40, 50, 60]]));
    img.min_code_size = 2;
    img.control = Some((2, true, 25, Some(1)));
    let frame = first(&one(&img)).unwrap().unwrap();
    assert_eq!((frame.dispose, frame.user_input, frame.delay), (Dispose::Background, true, 25));
    let rgba = frame.rgba().unwrap();
    // Index 1 is transparent; 2 and 3 lie past the two-entry palette: opaque black.
    assert_eq!(rgba.samples(), [10, 20, 30, 255, 0, 0, 0, 0, 0, 0, 0, 255, 0, 0, 0, 255]);
    // A zero-sized image has no RGBA.
    let mut empty = image(1, 1, false, 9);
    empty.width = 0;
    empty.indices.clear();
    let frame = first(&one(&empty)).unwrap().unwrap();
    assert!(matches!(frame.rgba(), Err(Error::Corrupt(_))));
}

#[test]
fn every_error_has_a_message() {
    let errors = [
        Error::Truncated,
        Error::Unsupported("u"),
        Error::Corrupt("c"),
        Error::TooLarge { width: 3, height: 4 },
        Error::WorkLimit,
        Error::OutOfMemory,
    ];
    let messages: std::collections::BTreeSet<String> =
        errors.iter().map(ToString::to_string).collect();
    assert_eq!(messages.len(), errors.len());
    assert!(Error::TooLarge { width: 3, height: 4 }.to_string().contains("3×4"));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(300))]

    #[test]
    fn a_damaged_gif_never_panics(
        which in 0usize..3,
        flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 1..12),
    ) {
        let images = [image(9, 7, false, 1), image(16, 9, true, 2), image(1, 1, false, 3)];
        let mut data = one(&images[which]);
        let len = data.len();
        for (at, byte) in flips {
            data[at % len] = byte;
        }
        let limits = Limits { max_side: 4096, max_pixels: 1 << 20, max_work: 1 << 26 };
        let _probe = probe(&data, limits);
        if let Ok(mut frames) = Frames::new(&data, limits) {
            for _ in 0..8 {
                match frames.next_frame() {
                    Ok(Some(frame)) => {
                        let pixels = usize::from(frame.rect.width) * usize::from(frame.rect.height);
                        prop_assert_eq!(frame.indices.len(), pixels);
                        prop_assert!(frame.decoded <= pixels);
                        let _rgba = frame.rgba();
                    }
                    Ok(None) => break,
                    Err(_) => {}
                }
            }
        }
    }
}

#[test]
fn limits_hold_at_their_boundaries_and_the_walk_is_paid_for() {
    let data = one(&image(40, 30, false, 1));
    assert!(probe(&data, Limits { max_side: 40, max_pixels: 1200, ..Limits::default() }).is_ok());
    let mut frames =
        Frames::new(&data, Limits { max_side: 40, max_pixels: 1200, ..Limits::default() }).unwrap();
    assert!(frames.next_frame().unwrap().is_some());
    let tall = one(&image(30, 40, false, 1));
    assert!(probe(&tall, Limits { max_side: 40, ..Limits::default() }).is_ok());
    assert_eq!(
        probe(&tall, Limits { max_side: 39, ..Limits::default() }),
        Err(Error::TooLarge { width: 30, height: 40 })
    );
    assert_eq!(
        probe(&data, Limits { max_pixels: 1199, ..Limits::default() }),
        Err(Error::TooLarge { width: 40, height: 30 })
    );
    assert_eq!(probe(&data, Limits { max_work: 10, ..Limits::default() }), Err(Error::WorkLimit));
    // A transparent flag that is off leaves no transparent index, whatever the index byte says.
    let mut img = image(2, 1, false, 2);
    img.control = Some((0, false, 0, None));
    let mut data = one(&img);
    let gce = data.windows(3).position(|w| w == [0x21, 0xF9, 4]).unwrap();
    data[gce + 6] = 5;
    let frame = first(&data).unwrap().unwrap();
    assert_eq!((frame.transparent, frame.user_input), (None, false));
}

#[test]
fn data_ended_without_its_end_code_stops_at_the_terminator() {
    // Codes for a few pixels, no end code, the terminator, then a second image: the first image
    // has only its own pixels; the second is whole.
    let img = image(10, 10, false, 3);
    let codes = lzw(&img.indices[..30], 4, true);
    let mut data = one(&img);
    let at = data.iter().position(|&b| b == 0x2C).unwrap() + 10;
    data.truncate(at);
    data.push(4);
    data.extend(sub_blocks(&codes[..codes.len() - 2], 255));
    data.extend(image_bytes(&image(10, 10, false, 4)));
    data.push(0x3B);
    let mut frames = Frames::new(&data, Limits::default()).unwrap();
    let cut = frames.next_frame().unwrap().unwrap();
    assert!(cut.decoded < 30, "{}", cut.decoded);
    let next = frames.next_frame().unwrap().unwrap();
    assert!(next.complete());
}

#[test]
fn a_descriptor_cut_short_ends_the_images_as_the_probe_counts_them() {
    // Found by fuzzing: a descriptor announcing a 16-entry local palette, then the end.
    let data =
        b"GIF89a\x03\x00\x09\x00\xf1\x00\x00\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\
                 \x2c\x8d\x3f\x1b\x01\x22\x4c\x28\x51\xe3\x46\x80\x28\x00\x3b";
    assert_eq!(probe(data, Limits::default()).unwrap().images, 0);
    let mut frames = Frames::new(data, Limits::default()).unwrap();
    assert_eq!(frames.next_frame(), Ok(None));
    assert_eq!(frames.next_frame(), Ok(None));
}

#[test]
fn an_image_counts_once_its_descriptor_is_whole() {
    // Found by fuzzing: a whole descriptor, then the end before the LZW code size. The probe
    // counts it and the frames yield it, with nothing decoded.
    let data =
        b"GIF89a\x03\x00\x09\x00\xf1\x00\x00\x00\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\
                 \x2c\x01\x00\x01\x00\x02\x00\x02\x00\x00";
    assert_eq!(probe(data, Limits::default()).unwrap().images, 1);
    let mut frames = Frames::new(data, Limits::default()).unwrap();
    let frame = frames.next_frame().unwrap().unwrap();
    assert_eq!((frame.decoded, frame.indices.len()), (0, 4));
    assert_eq!(frames.next_frame(), Ok(None));
}

#[test]
fn a_refused_image_is_passed_over_whole_and_the_next_follows() {
    // Found by fuzzing: an image refused (too large) used to leave the reader inside its data,
    // so the frames and the probe parted ways. Both now walk each image whole first.
    let mut big = image(50, 50, false, 1);
    big.min_code_size = 4;
    let small = image(3, 3, false, 2);
    let data = gif((3, 3), Some((3, palette(16, 1))), 0, None, &[big, small.clone()]);
    let limits = Limits { max_pixels: 100, max_side: 64, ..Limits::default() };
    assert_eq!(probe(&data, Limits::default()).unwrap().images, 2);
    let mut frames = Frames::new(&data, limits).unwrap();
    assert_eq!(frames.next_frame(), Err(Error::TooLarge { width: 50, height: 50 }));
    let next = frames.next_frame().unwrap().unwrap();
    assert_eq!(next.indices, small.indices);
    assert_eq!(frames.next_frame(), Ok(None));
}

#[test]
fn frames_can_own_their_data_and_live_as_long_as_they_like() {
    // As Cartouche plays an animation: the frames boxed beside nothing, owning an Arc of the
    // file, driven one call at a time.
    let images = [image(5, 4, false, 1), image(3, 2, true, 2)];
    let bytes = gif((5, 4), Some((3, palette(16, 1))), 0, Some(0), &images);
    let mut borrowed = Frames::new(bytes.as_slice(), Limits::default()).unwrap();
    let owned: std::sync::Arc<[u8]> = bytes.clone().into();
    let mut frames = Frames::new(owned, Limits::default()).unwrap();
    let mut next: Box<dyn FnMut() -> Option<paranoid_gif::Frame> + Send + 'static> =
        Box::new(move || frames.next_frame().unwrap());
    for _ in 0..2 {
        assert_eq!(next(), borrowed.next_frame().unwrap());
    }
    assert_eq!(next(), None);
}

#[test]
fn an_image_of_no_pixels_is_a_frame_with_its_control() {
    let mut empty = image(1, 1, false, 9);
    empty.width = 0;
    empty.indices.clear();
    empty.control = Some((2, false, 70, None));
    let frame = first(&one(&empty)).unwrap().unwrap();
    assert_eq!((frame.rect.width, frame.delay, frame.dispose), (0, 70, Dispose::Background));
    assert!(frame.indices.is_empty() && frame.complete());
}
