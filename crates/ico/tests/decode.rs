//! Which of an icon's pictures is taken, and what an icon may be besides right.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: small files made here, where a failure is a test failure"
)]

use paranoid_ico::{Error, Limits, decode, decode_entry, decode_metered, probe};

/// A bitmap of 32 bits all of one colour, `side` each way, as an icon has it.
fn bitmap(side: u32, mark: u8) -> Vec<u8> {
    let pixels = [mark, 0, 0, 255].repeat(usize::try_from(side * side).unwrap());
    let head = [40, side, side * 2, 32 << 16 | 1, 0, 0, 0, 0, 0, 0];
    [head.map(u32::to_le_bytes).concat(), pixels].concat()
}

/// An icon (1) or a cursor (2) of these pictures.
fn icon(kind: u8, pictures: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0, 0, kind, 0, u8::try_from(pictures.len()).unwrap(), 0];
    let mut at = 6 + 16 * pictures.len();
    for picture in pictures {
        // (Sizes that are not so, planes or where a cursor points, bits or that; its length and place.)
        out.extend([9, 9, 0, 0, 3, 0, 5, 0]);
        out.extend(u32::try_from(picture.len()).unwrap().to_le_bytes());
        out.extend(u32::try_from(at).unwrap().to_le_bytes());
        at += picture.len();
    }
    [out, pictures.concat()].concat()
}

/// The mark of the picture that is taken for a size.
fn taken(data: &[u8], wanted: Option<(u32, u32)>) -> u8 {
    let image = decode(data, wanted, Limits::default()).unwrap();
    assert!(image.complete);
    // (Blue is the third.)
    image.raster.samples()[2]
}

#[test]
fn the_picture_is_the_one_that_suits() {
    let data = icon(1, &[bitmap(4, 40), bitmap(16, 160), bitmap(8, 80), bitmap(16, 161)]);
    assert_eq!(taken(&data, None), 160);
    for (wanted, mark) in [(1, 40), (4, 40), (5, 80), (8, 80), (9, 160), (16, 160), (17, 160)] {
        assert_eq!(taken(&data, Some((wanted, wanted))), mark, "{wanted}");
    }
    // Both ways are to be covered.
    assert_eq!(taken(&data, Some((3, 7))), 80);
    let info = probe(&data, Limits::default()).unwrap();
    assert_eq!(info.entries.iter().map(|entry| entry.width).collect::<Vec<_>>(), [4, 16, 8, 16]);
    assert!(!info.cursor && info.entries[0].hot.is_none() && info.entries[0].bits == 32);
    let cursor = probe(&icon(2, &[bitmap(4, 1)]), Limits::default()).unwrap();
    assert!(cursor.cursor && cursor.entries[0].hot == Some((3, 5)));
}

#[test]
fn one_that_is_damaged_leaves_the_others() {
    // The largest is said to be a PNG, and is none.
    let broken = [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &[0, 0, 0, 99, 0, 0, 0, 99, 3]].concat();
    let data = icon(1, &[bitmap(4, 40), broken.clone(), bitmap(8, 80)]);
    assert_eq!(probe(&data, Limits::default()).unwrap().entries.len(), 3);
    assert_eq!(taken(&data, None), 80);
    // Nothing that is a picture is not listed.
    let data = icon(1, &[vec![1, 2, 3], bitmap(4, 40), vec![]]);
    assert_eq!(probe(&data, Limits::default()).unwrap().entries.len(), 1);
    assert_eq!(taken(&data, None), 40);
    // None that can be shown: what is wrong with the best.
    let none = decode(&icon(1, std::slice::from_ref(&broken)), None, Limits::default());
    assert!(matches!(none, Err(Error::Truncated | Error::Corrupt(_))), "{none:?}");
    // One too large is passed over as well.
    let limits = Limits { max_side: 10, ..Limits::default() };
    let data = icon(1, &[bitmap(16, 160), bitmap(8, 80)]);
    assert_eq!(decode(&data, None, limits).unwrap().raster.samples()[2], 80);
    let entry = probe(&data, limits).unwrap().entries[0];
    let large = Err(Error::TooLarge { width: 16, height: 16 });
    assert_eq!(decode_entry(&data, &entry, limits, &mut 0), large);
    // After several that cannot be shown no more are tried.
    let many = [vec![broken; 9], vec![bitmap(4, 40)]].concat();
    assert_eq!(probe(&icon(1, &many), Limits::default()).unwrap().entries.len(), 10);
    assert!(decode(&icon(1, &many), None, Limits::default()).is_err());
}

#[test]
fn an_icon_cut_short_is_shown_as_far_as_it_goes() {
    let data = icon(1, &[bitmap(8, 80), bitmap(4, 40)]);
    // Into the second, which is then not whole; the first is.
    let cut = &data[..data.len() - 20];
    let small = decode(cut, Some((4, 4)), Limits::default()).unwrap();
    assert!(!small.complete && small.raster.samples()[2] == 0);
    assert_eq!(small.raster.samples()[62], 40);
    assert_eq!(taken(cut, None), 80);
    // The largest cut off right after its header is no picture, and the smaller is taken; with one pixel it is.
    let last = icon(1, &[bitmap(4, 40), bitmap(8, 80)]);
    let end = last.len() - 8 * 8 * 4;
    assert_eq!(taken(&last[..end], None), 40);
    let one = decode(&last[..end + 4], None, Limits::default()).unwrap();
    assert!(!one.complete && one.raster.size().width() == 8);
    // When there is no other there is nothing to show.
    let alone = icon(1, &[bitmap(8, 80)]);
    let nothing = decode(&alone[..alone.len() - 8 * 8 * 4], None, Limits::default());
    assert_eq!(nothing, Err(Error::Truncated));
    for len in 0..data.len() {
        let image = decode(&data[..len], None, Limits::default());
        assert!(!image.is_ok_and(|image| image.complete) || len >= 38 + 40 + 256);
    }
}

#[test]
fn what_is_none_is_refused() {
    let good = icon(1, &[bitmap(1, 1)]);
    for (at, v) in [(0, 1), (1, 1), (2, 0), (2, 3), (3, 1), (4, 0)] {
        let mut data = good.clone();
        data[at] = v;
        assert!(matches!(probe(&data, Limits::default()), Err(Error::Corrupt(_))), "{at}: {v}");
    }
    for len in 0..22 {
        assert_eq!(probe(&good[..len], Limits::default()), Err(Error::Truncated), "{len} bytes");
    }
    assert!(matches!(probe(b"GIF8", Limits::default()), Err(Error::Corrupt(_))));
}

#[test]
fn work_is_paid_for_before_it_is_done() {
    let data = icon(1, &[bitmap(8, 80), bitmap(4, 40)]);
    let mut work = 0;
    decode_metered(&data, None, Limits::default(), &mut work).unwrap();
    assert!(work >= 128 + 64);
    let with = |max_work| decode(&data, None, Limits { max_work, ..Limits::default() });
    assert!(with(work).is_ok());
    // With less the smaller is still to be had; with next to nothing nothing is.
    assert_eq!(with(work - 1).unwrap().raster.samples()[2], 40);
    assert_eq!(with(200), Err(Error::WorkLimit));
    assert_eq!(with(100), Err(Error::WorkLimit));
}

/// Three by two pixels, all black.
const PNG: [u8; 68] = [
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 3, 0, 0, 0, 2, 8, 2, 0,
    0, 0, 18, 22, 241, 77, 0, 0, 0, 11, 73, 68, 65, 84, 120, 156, 99, 96, 192, 4, 0, 0, 20, 0, 1,
    125, 254, 30, 238, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

#[test]
fn a_png_in_an_icon_is_paid_for_as_well() {
    // A bitmap of four by four, and a PNG of three by two.
    let data = &icon(1, &[bitmap(4, 40), PNG.to_vec()])[..];
    let info = probe(data, Limits::default()).unwrap();
    assert_eq!(info.best(None), info.entries.first());
    assert_eq!(info.best(Some((3, 5))), info.entries.first());
    let png = info.entries.last().unwrap();
    assert_eq!((png.width, png.height, png.bits), (3, 2, 32));
    assert_eq!(info.best(Some((3, 2))), Some(png));
    let mut work = 0;
    let image = decode_entry(data, png, Limits::default(), &mut work).unwrap();
    assert!(image.complete);
    let with = |max_work| decode_entry(data, png, Limits { max_work, ..Limits::default() }, &mut 0);
    assert_eq!(with(work), Ok(image));
    assert_eq!(with(work - 1), Err(Error::WorkLimit));
}

#[test]
fn a_png_that_costs_too_much_leaves_the_smaller_picture() {
    // It says that it is 3000 pixels each way.
    let mut large = PNG.to_vec();
    large.splice(16..24, [0, 0, 11, 184, 0, 0, 11, 184]);
    large.splice(29..33, [254, 119, 98, 46]);
    let data = icon(1, &[large, bitmap(4, 40)]);
    let limits = Limits { max_work: 100_000, ..Limits::default() };
    let mut work = 0;
    let image = decode_metered(&data, None, limits, &mut work).unwrap();
    assert_eq!((image.raster.size().width(), image.raster.samples()[2]), (4, 40));
    assert!(work <= limits.max_work, "{work}");
}

#[test]
fn the_list_is_paid_for_and_holds_only_pictures() {
    let two = icon(1, &[bitmap(4, 40), bitmap(8, 80)]);
    let with = |max_work| probe(&two, Limits { max_work, ..Limits::default() }).map(|_| ());
    assert_eq!((with(128), with(127)), (Ok(()), Err(Error::WorkLimit)));
    // Never more work than there may be, wherever it ends.
    for max_work in 0..600 {
        let mut work = 0;
        let limits = Limits { max_work, ..Limits::default() };
        assert!(decode_metered(&two, None, limits, &mut work).is_ok() || work <= max_work);
        assert!(work <= max_work, "{work} of {max_work}");
    }
    // PNGs that say they are nothing wide, or nothing high.
    for (width, height) in [(0u8, 9u8), (9, 0)] {
        let sides = [0, 0, 0, width, 0, 0, 0, height];
        let nothing = [&b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..], &sides].concat();
        let info = probe(&icon(1, &[nothing, bitmap(4, 40)]), Limits::default()).unwrap();
        assert_eq!(info.entries.len(), 1);
    }
    // The beginning of a cursor is one too; that of something else is not.
    for (start, good) in
        [(&[0, 0, 2][..], true), (&[0, 0, 1, 0, 1], true), (&[0, 0, 3], false), (&[2], false)]
    {
        let expected =
            if good { Error::Truncated } else { Error::Corrupt("it does not begin as one") };
        assert_eq!(probe(start, Limits::default()), Err(expected), "{start:?}");
    }
}

#[test]
fn errors_say_what_they_are() {
    let large = Error::TooLarge { width: 71, height: 72 }.to_string();
    assert!(large.contains("71") && large.contains("72"), "{large}");
    assert!(Error::Corrupt("this").to_string().ends_with("this"));
    assert!(Error::Unsupported("that").to_string().ends_with("that"));
    assert_ne!(Error::Truncated.to_string(), Error::WorkLimit.to_string());
}
