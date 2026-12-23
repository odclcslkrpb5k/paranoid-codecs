//! What a QOI file may be besides right: cut short, too large, or none at all.

use paranoid_qoi::{Error, Limits, decode, decode_metered, probe};

fn file(width: u32, height: u32, channels: u8, space: u8, inside: &[u8]) -> Vec<u8> {
    let head = [&b"qoif"[..], &width.to_be_bytes(), &height.to_be_bytes(), &[channels, space]];
    [head.concat(), inside.to_vec(), vec![0, 0, 0, 0, 0, 0, 0, 1]].concat()
}

#[test]
fn a_file_cut_short_is_shown_as_far_as_it_goes() {
    // Four pixels, each by its red, green and blue; and one by all four.
    let colours = [0xFE, 1, 2, 3, 0xFE, 4, 5, 6, 0xFF, 7, 8, 9, 10, 0xFE, 11, 12, 13];
    let whole = decode(&file(2, 2, 4, 0, &colours), Limits::default()).unwrap();
    assert!(whole.complete);
    let expected = [1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 10, 11, 12, 13, 10];
    assert_eq!(whole.raster.samples(), expected);
    for (len, known) in [(0, 0), (3, 0), (4, 1), (7, 1), (8, 2), (12, 2), (13, 3), (16, 3)] {
        // With the end that a file has, and without.
        let data = file(2, 2, 4, 0, &colours[..len]);
        for data in [&data[..], &data[..data.len() - 8]] {
            let image = decode(data, Limits::default()).unwrap();
            assert!(!image.complete, "{len} bytes");
            assert_eq!(image.raster.samples()[..known * 4], expected[..known * 4]);
            assert!(image.raster.samples()[known * 4..].iter().all(|&v| v == 0), "{len} bytes");
        }
    }
    // All pixels without the end are all pixels; and a run may be longer than there is room for.
    let data = file(2, 2, 4, 0, &colours);
    assert!(decode(&data[..data.len() - 8], Limits::default()).unwrap().complete);
    let run = decode(&file(2, 2, 3, 1, &[0xFD]), Limits::default()).unwrap();
    assert!(run.complete && run.raster.samples() == [0; 12]);
}

#[test]
fn what_is_none_is_refused() {
    let is = |data: &[u8]| probe(data, Limits::default());
    assert!(is(&file(2, 3, 3, 1, &[])).is_ok_and(|info| info.linear && !info.alpha));
    for (channels, space) in [(2, 0), (5, 0), (3, 2)] {
        assert!(matches!(is(&file(2, 2, channels, space, &[])), Err(Error::Corrupt(_))));
    }
    assert!(matches!(is(&file(0, 2, 3, 0, &[])), Err(Error::Corrupt(_))));
    assert!(matches!(is(&file(2, 0, 3, 0, &[])), Err(Error::Corrupt(_))));
    assert!(matches!(is(b"qoix and more than enough"), Err(Error::Corrupt(_))));
    let data = file(2, 2, 3, 0, &[]);
    for len in 0..14 {
        assert_eq!(is(&data[..len]), Err(Error::Truncated), "{len} bytes");
    }
}

#[test]
fn limits_are_applied_before_anything_is_made() {
    let data = file(20, 10, 3, 0, &[]);
    let with = |max_side, max_pixels, max_work| {
        decode(&data, Limits { max_side, max_pixels, max_work }).map(|_| ())
    };
    let mut work = 0;
    decode_metered(&data, Limits::default(), &mut work).unwrap();
    assert!(work >= 200);
    let large = Err(Error::TooLarge { width: 20, height: 10 });
    assert_eq!(with(20, 200, work), Ok(()));
    assert_eq!((with(19, 200, work), with(20, 199, work)), (large, large));
    assert_eq!(with(20, 200, work - 1), Err(Error::WorkLimit));
    // The largest a header can say.
    let all = Limits { max_side: u32::MAX, max_pixels: u64::MAX, max_work: 1 << 40 };
    assert_eq!(decode(&file(u32::MAX, u32::MAX, 4, 0, &[]), all), Err(Error::WorkLimit));
}
