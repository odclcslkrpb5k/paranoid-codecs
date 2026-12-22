//! What the decoder keeps of damaged data, what it refuses, and what it charges.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: built inputs, where a failure is a test failure"
)]

mod common;

use common::{Page, Style, encode, packed, page, styles};
use paranoid_ccitt::{Coding, Error, Image, Limits, Params, decode, decode_metered};
use proptest::prelude::*;

fn style(coding: Coding, end_of_line: bool) -> Style {
    let plain = |s: &Style| !s.byte_align && s.end_of_block && !s.lsb_first;
    let mut all = styles().into_iter().filter(plain);
    all.find(|s| s.coding == coding && s.end_of_line == end_of_line).unwrap()
}

/// Which rows of `image` are the page's.
fn right(image: &Image, page: &Page) -> Vec<bool> {
    image
        .data
        .chunks(image.stride)
        .zip(packed(page).chunks(image.stride))
        .map(|(a, b)| a == b)
        .collect()
}

#[test]
fn a_cut_page_keeps_every_row_before_the_cut() {
    for s in styles() {
        let page = page(4, 200, 20, 7);
        let (data, starts) = encode(&page, s);
        for cut in 0..data.len() {
            let before = starts.iter().skip(1).filter(|&&bit| bit <= cut * 8).count();
            for rows in [Some(20), None] {
                match decode(&data[..cut], s.params(200, rows), Limits::default()) {
                    Ok(image) => {
                        assert!(
                            right(&image, &page).iter().take(before).all(|&r| r),
                            "{s:?} cut {cut}"
                        );
                        assert!(image.rows as usize >= before);
                        let height = rows.unwrap_or(image.rows as usize);
                        assert_eq!(image.data.len(), height * image.stride);
                        let white = &image.data[image.rows as usize * image.stride..];
                        assert!(
                            white.iter().all(|&b| b == 0),
                            "{s:?} cut {cut}: the rest is white"
                        );
                        if rows.is_some() && before + 1 < 20 {
                            assert!(!image.complete, "{s:?} cut {cut}");
                        }
                    }
                    Err(e) => assert!(e == Error::Corrupt && before == 0, "{s:?} cut {cut}: {e}"),
                }
            }
        }
    }
}

#[test]
fn group_3_takes_hold_again_at_the_next_end_of_line() {
    // Print, whose rows differ, so that a row in the wrong place shows.
    let page = page(4, 2000, 40, 11);
    for coding in [Coding::Group3, Coding::Group3TwoD] {
        let s = style(coding, true);
        let (data, starts) = encode(&page, s);
        for hit in 8..30 {
            // Ones in the middle of the row: other runs, which do not add up to its width.
            let mut bad = data.clone();
            let at = usize::midpoint(starts[hit] + 12, starts[hit + 1]) / 8;
            bad[at..at + 2].fill(0xFF);
            let image = decode(&bad, s.params(2000, Some(40)), Limits::default()).unwrap();
            let right = right(&image, &page);
            // The rows before it are right, and every row from the next one coded alone. (Damage
            // that looks like an end of line does move the rest: nothing tells it from one.)
            assert!(right[..hit].iter().all(|&r| r), "{coding:?} {hit}");
            assert!(!image.complete, "{coding:?} {hit}");
            let next =
                if coding == Coding::Group3 { hit + 1 } else { (hit + 1).next_multiple_of(4) };
            assert!(right[next..].iter().all(|&r| r), "{coding:?} {hit}: {right:?}");
        }
    }
}

#[test]
fn group_4_ends_at_the_damage_and_keeps_what_came_before() {
    let page = page(4, 300, 40, 13);
    let s = style(Coding::Group4, false);
    let (data, starts) = encode(&page, s);
    let hit = 25;
    let mut bad = data.clone();
    // 24 bits that begin no code.
    let at = starts[hit].div_ceil(8);
    bad[at..at + 4].copy_from_slice(&[0, 0, 0, 0]);
    for rows in [Some(40), None] {
        let image = decode(&bad, s.params(300, rows), Limits::default()).unwrap();
        assert!(!image.complete);
        assert!(image.rows == 25 || image.rows == 26, "{}", image.rows);
        assert!(right(&image, &page)[..25].iter().all(|&r| r));
        assert_eq!(image.height, rows.map_or(image.rows, |rows| rows as u32));
    }
}

#[test]
fn an_end_of_block_before_the_last_row_is_the_end_and_no_damage() {
    let page = page(4, 100, 10, 3);
    for (coding, end_of_line) in [
        (Coding::Group3, true),
        (Coding::Group3, false),
        (Coding::Group3TwoD, true),
        (Coding::Group4, false),
    ] {
        let s = style(coding, end_of_line);
        let (mut data, _) = encode(&page, s);
        let len = data.len();
        // What follows the pattern is not the image's: JBIG2 has more there.
        data.extend_from_slice(b"what comes after");
        let image = decode(&data, s.params(100, Some(15)), Limits::default()).unwrap();
        assert_eq!((image.rows, image.height, image.complete), (10, 15, true), "{coding:?}");
        assert!(image.data[10 * image.stride..].iter().all(|&b| b == 0));
        assert_eq!(image.consumed, len, "{coding:?}");
        // The same where the rows are counted first, and the pattern after them.
        let image = decode(&data, s.params(100, Some(10)), Limits::default()).unwrap();
        assert_eq!((image.rows, image.complete, image.consumed), (10, true, len), "{coding:?}");
    }
}

#[test]
fn a_row_past_its_width_is_damage() {
    // Group 3, 10 pixels: white 7 (1111), black 2 (11), white 7: past the end.
    let params = Params {
        coding: Coding::Group3,
        columns: 10,
        rows: Some(1),
        byte_align: false,
        lsb_first: false,
    };
    let image = decode(&[0b1111_1111, 0b1100_0000], params, Limits::default()).unwrap();
    assert_eq!((image.data.as_slice(), image.complete), (&[0b0000_0001, 0b1000_0000][..], false));
    // Exactly the width is whole: white 7, black 3 (10).
    let image = decode(&[0b1111_1000], params, Limits::default()).unwrap();
    assert_eq!((image.data.as_slice(), image.complete), (&[0b0000_0001, 0b1100_0000][..], true));
    // Group 4: a first row whose element is left of the page (white, VL1 from the page's end is
    // pixel 9; then VL3 from the end again is left of that).
    let params = Params { coding: Coding::Group4, ..params };
    let image = decode(&[0b0100_0000, 0b1000_0000], params, Limits::default()).unwrap();
    assert!(!image.complete);
    assert_eq!(image.data, [0, 0]);
}

#[test]
fn nothing_decoded_is_an_error() {
    for coding in [Coding::Group3, Coding::Group3TwoD, Coding::Group4] {
        let params =
            Params { coding, columns: 100, rows: Some(10), byte_align: false, lsb_first: false };
        for data in [&[][..], &[0; 40], &[0, 0x80, 0, 0, 0x80], &[0, 0x10, 0x01]] {
            assert_eq!(
                decode(data, params, Limits::default()),
                Err(Error::Corrupt),
                "{coding:?} {data:?}"
            );
        }
        for (columns, rows) in [(0, Some(5)), (5, Some(0)), (0, None)] {
            let params = Params { columns, rows, ..params };
            assert_eq!(decode(&[0xFF; 9], params, Limits::default()), Err(Error::Corrupt));
        }
    }
}

#[test]
fn limits_hold_at_their_values_whether_or_not_the_height_is_known() {
    let page = page(4, 64, 30, 5);
    let s = style(Coding::Group4, false);
    let (data, _) = encode(&page, s);
    let with = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    for rows in [Some(30), None] {
        let run = |limits| decode(&data, s.params(64, rows), limits).map(|i| i.rows);
        assert_eq!(run(with(64, 64 * 30)), Ok(30));
        assert_eq!(
            run(with(63, 64 * 30)),
            Err(Error::TooLarge { width: 64, height: rows.unwrap_or(0) as u32 })
        );
        assert_eq!(run(with(64, 64 * 30 - 1)), Err(Error::TooLarge { width: 64, height: 30 }));
    }
    let tall = common::page(4, 8, 30, 5);
    let (data, _) = encode(&tall, s);
    for rows in [Some(30), None] {
        let run = |limits| decode(&data, s.params(8, rows), limits).map(|i| i.rows);
        assert_eq!(run(with(30, 1000)), Ok(30));
        assert_eq!(run(with(29, 1000)), Err(Error::TooLarge { width: 8, height: 30 }));
    }
}

#[test]
fn work_is_a_charge_for_each_row_and_each_bit() {
    // Ten rows equal to the white one above: a bit each, then the end of block.
    let params = Params {
        coding: Coding::Group4,
        columns: 3200,
        rows: None,
        byte_align: false,
        lsb_first: false,
    };
    let data = [0xFF, 0xC0, 0x04, 0x00, 0x40];
    let run = |max_work| {
        let mut work = 0;
        let result =
            decode_metered(&data, params, Limits { max_work, ..Limits::default() }, &mut work);
        (result.map(|i| (i.rows, i.complete, i.consumed)), work)
    };
    // A row: 16 and a unit for each 32 of its 400 bytes; a bit: 4.
    let expected = 10 * (16 + 12) + (10 + 24) * 4;
    assert_eq!(run(u64::MAX), (Ok((10, true, 5)), expected));
    assert_eq!(run(expected), (Ok((10, true, 5)), expected));
    assert_eq!(run(expected - 1), (Err(Error::WorkLimit), expected));
    // Reported when it stops early, too, at most a step past the allowance.
    assert_eq!(run(50), (Err(Error::WorkLimit), 2 * 28 + 4));
}

#[test]
fn errors_say_what_happened() {
    assert_eq!(Error::Corrupt.to_string(), "fax data of which nothing decodes");
    assert_eq!(
        Error::TooLarge { width: 2, height: 3 }.to_string(),
        "a 2×3 fax image is larger than the limits allow"
    );
    assert_eq!(Error::WorkLimit.to_string(), "the fax image needs more work than the limits allow");
    assert_eq!(Error::OutOfMemory.to_string(), "no memory for the fax image");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(600))]

    #[test]
    fn any_page_in_any_style_comes_back(
        kind in 0u32..6, width in 1usize..300, height in 1usize..12, seed in 0u32..1_000_000,
        n in 0usize..styles().len(), known in any::<bool>(),
    ) {
        let (page, s) = (page(kind, width, height, seed), styles()[n]);
        let (data, _) = encode(&page, s);
        let image = decode(&data, s.params(width, known.then_some(height)), Limits::default()).unwrap();
        prop_assert!(image.complete);
        prop_assert_eq!(image.data, packed(&page));
    }

    /// Damage and garbage: never a panic, always whole rows, and nothing past the width.
    #[test]
    fn whatever_the_data_the_image_has_its_shape(
        mut data in proptest::collection::vec(any::<u8>(), 0..400), page_too in any::<bool>(),
        width in 1u32..200, rows in proptest::option::of(1u32..60), n in 0usize..styles().len(),
        flips in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..6),
    ) {
        let s = styles()[n];
        if page_too {
            data = encode(&page(5, width as usize, 30, width), s).0;
        }
        let len = data.len().max(1);
        for (at, byte) in flips {
            if let Some(b) = data.get_mut(at % len) {
                *b = byte;
            }
        }
        let params = Params { rows, ..s.params(width as usize, None) };
        if let Ok(image) = decode(&data, params, Limits::default()) {
            prop_assert_eq!(image.stride, width.div_ceil(8) as usize);
            prop_assert_eq!(image.data.len(), image.stride * image.height as usize);
            prop_assert!(image.rows <= image.height && image.consumed <= data.len());
            let past = 0xFFu8.checked_shr(width % 8).filter(|_| width % 8 != 0).unwrap_or(0);
            for row in image.data.chunks(image.stride) {
                prop_assert_eq!(row[row.len() - 1] & past, 0);
            }
        }
    }
}

/// Bits, as text, to bytes, padded with zeros.
fn bytes(bits: &str) -> Vec<u8> {
    let bits: Vec<u8> = bits.bytes().filter(|&b| b != b' ').map(|b| b - b'0').collect();
    bits.chunks(8).map(|b| (0..8).fold(0, |v, i| v << 1 | b.get(i).unwrap_or(&0))).collect()
}

/// A code cut off by the end of the data is none, even where the zeros read past it would complete
/// one.
#[test]
fn a_code_the_data_ends_inside_is_damage() {
    let params = |coding, columns| Params {
        coding,
        columns,
        rows: Some(1),
        byte_align: false,
        lsb_first: false,
    };
    // White 4, black 2, then the first two bits of white 3 (1000).
    let data = bytes("1011 11 10");
    let image = decode(&data, params(Coding::Group3, 9), Limits::default()).unwrap();
    assert_eq!((image.data.as_slice(), image.complete), (&[0b0000_1100, 0][..], false));
    // The same runs whole, with the bits there.
    let image =
        decode(&bytes("1011 11 1000"), params(Coding::Group3, 9), Limits::default()).unwrap();
    assert!(image.complete);
    // Horizontal, white 2 and black 3 (10), whose last bit is missing.
    let data = bytes("001 0111 1");
    let image = decode(&data, params(Coding::Group4, 5), Limits::default()).unwrap();
    assert_eq!((image.data.as_slice(), image.complete), (&[0][..], false));
    let image =
        decode(&bytes("001 0111 10"), params(Coding::Group4, 5), Limits::default()).unwrap();
    assert_eq!((image.data.as_slice(), image.complete), (&[0b0011_1000][..], true));
    // Horizontal, past the width: white 2, black 4 (011) of 5 pixels.
    let image =
        decode(&bytes("001 0111 011"), params(Coding::Group4, 5), Limits::default()).unwrap();
    assert_eq!((image.data.as_slice(), image.complete), (&[0][..], false));
}

/// A row of which nothing decodes is a row lost where more can follow it, and no row where none can.
#[test]
fn an_empty_last_row_is_none_and_one_in_the_middle_keeps_its_place() {
    let params =
        |coding| Params { coding, columns: 4, rows: None, byte_align: false, lsb_first: false };
    let run = |coding, bits: &str| {
        let image = decode(&bytes(bits), params(coding), Limits::default()).unwrap();
        (image.rows, image.data, image.complete)
    };
    let black = "00110101 011"; // white 0, black 4
    let eol = "000000000001";
    // Group 4: a black row (horizontal, white 0, black 4), then what is no code.
    let g4 = format!("001 {black} 0000001 1111");
    assert_eq!(run(Coding::Group4, &g4), (1, vec![0xF0], false));
    // The same after a pixel of the next row (VR1 from its start: white 1): it is a row, in part.
    let g4 = format!("001 {black} 011 0000001 1111");
    assert_eq!(run(Coding::Group4, &g4), (2, vec![0xF0, 0], false));
    // Group 3: a row of no code between two black ones is lost, and the next is in its place.
    let g3 = format!("{eol} {black} {eol} 000000001 1 {eol} {black} {eol} {black}");
    assert_eq!(run(Coding::Group3, &g3), (4, vec![0xF0, 0, 0xF0, 0xF0], false));
    // At the end, with nothing after it, it is none.
    let g3 = format!("{eol} {black} {eol} {black} {eol} 000000001 1111");
    let (rows, data, complete) = run(Coding::Group3, &g3);
    assert_eq!((rows as usize, complete), (data.len(), false));
    assert_eq!(&data[..2], &[0xF0, 0xF0]);
}
