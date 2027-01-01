//! `HuffYUV` as `FFmpeg` encodes it, compared with what it reads itself.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::disallowed_methods,
    reason = "a test: made films and a program known to be good, where a failure is a test failure"
)]

mod made;

use made::{film, read_in_avi, stored};
use paranoid_lossless::huffyuv::Decoder;
use paranoid_lossless::{Colours, Error, Limits, Picture, Samples};
use std::sync::atomic::AtomicBool;

fn all(setup: &[u8], samples: &[Vec<u8>]) -> Vec<Picture> {
    let decoder = Decoder::new(Limits::default(), setup).unwrap();
    let go = AtomicBool::new(false);
    samples.iter().map(|own| decoder.picture(own, &go).unwrap()).collect()
}

/// Whether all pictures are what `FFmpeg` reads.
fn compare(kind: &str, size: &str, how: &str) {
    let made = film(kind, size, how);
    let pictures = all(&made.setup, &made.samples);
    assert_eq!(pictures.len(), 4);
    assert!(pictures.iter().all(|own| own.complete), "{kind} {size} {how}");
    let own: Vec<u8> = pictures.iter().flat_map(stored).collect();
    assert!(own == made.theirs, "{kind} {size} {how}");
}

#[test]
fn every_way_to_guess() {
    for kind in ["yuv422p", "rgb24", "bgra"] {
        for how in ["left", "plane", "median"] {
            // (There is no median of red, green and blue.)
            if kind == "yuv422p" || how != "median" {
                compare(kind, "52x37", &format!("-c:v huffyuv -pred {how}"));
            }
        }
    }
    // Lines of two fields.
    compare("yuv422p", "32x300", "-c:v huffyuv -pred median -flags +ilme");
    compare("yuv422p", "32x300", "-c:v huffyuv -pred plane -flags +ilme");
    compare("bgra", "32x300", "-c:v huffyuv -pred plane -flags +ilme");
    // Films may leave open whether they do: then their height tells.
    for (size, how) in [("32x300", " -flags +ilme"), ("32x288", "")] {
        let mut made = film("yuv422p", size, &format!("-c:v huffyuv -pred median{how}"));
        // (Two bits of the third byte after Windows' description.)
        assert!(made.setup[42] & 0x30 > 0);
        made.setup[42] &= !0x30;
        let own: Vec<u8> = all(&made.setup, &made.samples).iter().flat_map(stored).collect();
        assert!(own == made.theirs, "{size}");
    }
}

#[test]
fn the_kinds_that_others_added() {
    for kind in [
        "yuv420p",
        "yuv410p",
        "yuv411p",
        "yuv440p",
        "yuv444p10",
        "yuv420p12",
        "yuv422p16",
        "gbrp",
        "gbrp10",
        "gbrp16",
        "gbrap",
        "yuva420p",
        "yuva422p16",
        "gray",
        "gray16",
    ] {
        for how in ["left", "plane", "median"] {
            compare(kind, "52x36", &format!("-c:v ffvhuff -pred {how}"));
        }
    }
    // Tables in each picture; and two fields.
    compare("yuv420p", "52x36", "-c:v ffvhuff -context 1 -pred median");
    compare("yuv444p10", "52x36", "-c:v ffvhuff -context 1");
    compare("yuv420p", "32x300", "-c:v ffvhuff -pred median -flags +ilme");
    compare("yuv420p", "32x300", "-c:v ffvhuff -pred plane -flags +ilme");
    compare("yuv444p10", "32x300", "-c:v ffvhuff -pred median -flags +ilme");
    compare("gbrp", "32x300", "-c:v ffvhuff -pred plane -flags +ilme");
}

/// Where the sides of a picture are no whole number of samples of its colours, the last column and row of these are not stored: `FFmpeg` leaves them
/// as they happen to be, and here they are the same as those next to them.
#[test]
fn colours_of_odd_sides() {
    for (kind, across, down) in [
        ("yuv410p", 2, 2),
        ("yuv411p", 2, 0),
        ("yuv440p", 0, 1),
        ("yuv420p10", 1, 1),
        ("yuv422p16", 1, 0),
        ("yuva420p", 1, 1),
    ] {
        for (how, size, wide, high) in [
            ("left", "61x47", 61, 47),
            ("plane", "61x47", 61, 47),
            ("median", "61x47", 61, 47),
            ("median", "62x47", 62, 47),
            ("plane", "3x3", 3, 3),
        ] {
            let made = film(kind, size, &format!("-c:v ffvhuff -pred {how}"));
            let mut theirs = &made.theirs[..];
            for picture in all(&made.setup, &made.samples) {
                assert!(picture.complete);
                for (number, plane) in picture.planes.iter().enumerate() {
                    let (samples, long): (Vec<u16>, usize) = match &plane.samples {
                        Samples::Eight(own) => (own.iter().map(|own| u16::from(*own)).collect(), 1),
                        Samples::More(own) => (own.clone(), 2),
                    };
                    let is_colour = matches!(number, 1 | 2);
                    let (columns, rows) =
                        if is_colour { (wide >> across, high >> down) } else { (wide, high) };
                    let (own, more) = theirs.split_at(samples.len() * long);
                    theirs = more;
                    for (at, sample) in samples.iter().enumerate() {
                        let (x, y) = (at % plane.width, at / plane.width);
                        let expected = if x < columns && y < rows {
                            own[at * long..][..long]
                                .iter()
                                .rev()
                                .fold(0, |all, own| all << 8 | u16::from(*own))
                        } else if columns == 0 || rows == 0 {
                            1 << (picture.info.depth - 1)
                        } else {
                            samples[y.min(rows - 1) * plane.width + x.min(columns - 1)]
                        };
                        assert_eq!(*sample, expected, "{kind} {how} {size}: {number}, {x}, {y}");
                    }
                }
            }
            assert!(theirs.is_empty(), "{kind} {how} {size}");
        }
    }
}

/// Of the first versions there is no encoder any more. But any bits are a picture of theirs: ours and `FFmpeg`'s are the same.
#[test]
fn the_first_versions_have_codes_of_their_own() {
    let mut now = 0x1234_5678_9ABC_DEF1u64;
    let mut noise = || {
        now ^= now << 13;
        now ^= now >> 7;
        now ^= now << 17;
        now.to_le_bytes()
    };
    let samples: Vec<Vec<u8>> =
        (0..24).map(|_| (0..2048).flat_map(|_| noise()).collect()).collect();
    for (bits, kind) in [
        (16, "yuv422p"),
        (17, "yuv422p"),
        (20, "yuv422p"),
        (24, "gbrp"),
        (26, "gbrp"),
        (27, "gbrp"),
    ] {
        let mut format = [0u8; 40];
        format[0] = 40;
        format[4] = 32;
        format[8] = 48;
        format[12] = 1;
        format[14] = bits;
        format[16..20].copy_from_slice(b"HFYU");
        let own = all(&format, &samples);
        assert!(own.iter().all(|own| own.complete));
        let own: Vec<u8> = own.iter().flat_map(stored).collect();
        assert!(own == read_in_avi(&samples, &format, kind), "{bits} bits");
    }
}

#[test]
fn what_is_missing_is_said() {
    let made = film("yuv422p", "52x37", "-c:v huffyuv -pred median");
    let decoder = Decoder::new(Limits::default(), &made.setup).unwrap();
    let go = AtomicBool::new(false);
    let (own, whole) = (&made.samples[0], decoder.picture(&made.samples[0], &go).unwrap());
    let part = decoder.picture(&own[..own.len() / 2], &go).unwrap();
    assert!(!part.complete);
    // As far as it goes, it is the same.
    let (part, all) = (stored(&part), stored(&whole));
    assert_eq!(part.len(), all.len());
    assert_eq!(part[..52 * 15], all[..52 * 15]);
    assert!(part != all, "nothing is missing");
    // Memory that is used again changes nothing, whatever was in it.
    let other = film("gray16", "30x20", "-c:v ffvhuff");
    let other = Decoder::new(Limits::default(), &other.setup)
        .unwrap()
        .picture(&other.samples[0], &go)
        .unwrap();
    assert!(decoder.picture_in(own, &go, Some(other)).unwrap() == whole, "of what was there");
    assert_eq!(decoder.picture(own, &AtomicBool::new(true)).unwrap_err(), Error::Stopped);
}

#[test]
fn limits_hold() {
    let made = film("yuv422p", "52x37", "-c:v huffyuv");
    let few = Limits { max_pixels: 52 * 37 - 1, ..Limits::default() };
    assert_eq!(
        Decoder::new(few, &made.setup).unwrap_err(),
        Error::TooLarge { width: 52, height: 37 }
    );
    let go = AtomicBool::new(false);
    let work = all(&made.setup, &made.samples[..1])[0].work;
    let with = |max_work| {
        let decoder = Decoder::new(Limits { max_work, ..Limits::default() }, &made.setup);
        decoder.and_then(|own| own.picture(&made.samples[0], &go)).map(|own| own.complete)
    };
    assert_eq!(with(work), Ok(true));
    assert_eq!(with(work - 1), Err(Error::WorkLimit));
    let info = Decoder::new(Limits::default(), &made.setup).unwrap().info();
    assert_eq!((info.colours, info.depth), (Colours::Yuv { across: 1, down: 0 }, 8));
}
