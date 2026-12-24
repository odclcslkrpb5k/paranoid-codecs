//! Radiance pictures made here: which way they go, what else a file says, damage and limits.
mod common;

use common::{Packing, file, light};
use paranoid_hdr::{Error, Light, Limits, Look, decode, decode_light, decode_metered, probe};

/// Greys of these levels, which are 1/128 each. (Three of 1 would be no pixel, so they are twice 1/256.)
fn greys(levels: &[u8]) -> Vec<[u8; 4]> {
    levels.iter().map(|&v| [v * 2, v * 2, v * 2, 128]).collect()
}

fn reds(light: &Light) -> Vec<f32> {
    light.samples().iter().step_by(3).map(|v| (v * 128.0).floor()).collect()
}

#[test]
fn every_way_round_ends_upright() {
    for (size, len, stored) in [
        ("-Y 2 +X 3", 3, [1, 2, 3, 4, 5, 6]),
        ("-Y 2 -X 3", 3, [3, 2, 1, 6, 5, 4]),
        ("+Y 2 -X 3", 3, [6, 5, 4, 3, 2, 1]),
        ("+Y 2 +X 3", 3, [4, 5, 6, 1, 2, 3]),
        ("+X 3 +Y 2", 2, [4, 1, 5, 2, 6, 3]),
        ("-X 3 +Y 2", 2, [6, 3, 5, 2, 4, 1]),
        ("-X 3 -Y 2", 2, [3, 6, 2, 5, 1, 4]),
        ("+X 3 -Y 2", 2, [1, 4, 2, 5, 3, 6]),
    ] {
        let data = file(size, len, &greys(&stored), Packing::None);
        let (light, complete) = decode_light(&data, Limits::default()).unwrap();
        assert_eq!((light.size().width(), light.size().height()), (3, 2), "{size}");
        assert!(complete && reds(&light) == [1.0, 2.0, 3.0, 4.0, 5.0, 6.0], "{size}");
        let info = probe(&data, Limits::default()).unwrap();
        assert_eq!((info.width, info.height), (3, 2));
    }
}

#[test]
fn light_is_shown_as_it_is_asked_for() {
    // 1/2, 1, 2, and nothing; the exponent is all that says how bright.
    let pixels = [[128, 128, 128, 128], [128, 0, 128, 129], [128, 128, 0, 130], [255, 255, 255, 0]];
    let data = file("-Y 1 +X 4", 4, &pixels, Packing::None);
    let shown = decode(&data, Limits::default()).unwrap();
    assert!(shown.complete);
    assert_eq!(shown.raster.samples(), [188, 188, 188, 255, 13, 255, 255, 255, 22, 0, 0, 0]);
    let with = |look| decode_metered(&data, look, Limits::default(), &mut 0).unwrap().raster;
    let darker = with(Look { exposure: -1.0, soft: false });
    assert_eq!(darker.samples(), [137, 137, 137, 188, 6, 188, 255, 255, 13, 0, 0, 0]);
    let soft = with(Look { exposure: 0.0, soft: true });
    assert_eq!(soft.samples(), [188, 188, 188, 225, 10, 225, 240, 240, 11, 0, 0, 0]);
}

#[test]
fn other_colours_are_brought_to_srgbs() {
    let of = |line: &str, pixel| {
        let data = file("-Y 1 +X 1", 1, &[pixel], Packing::None);
        let text = String::from_utf8_lossy(b"FORMAT=32-bit_rle_rgbe").into_owned();
        let at = data.windows(text.len()).position(|own| own == text.as_bytes()).unwrap();
        let data = [&data[..at], line.as_bytes(), &data[at + text.len()..]].concat();
        decode_light(&data, Limits::default()).map(|(light, _)| light.into_samples())
    };
    let near = |a: &[f32], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01);
    // White is white, in XYZ and with any colours; a green that sRGB has none of has less than no red.
    let white = [128, 128, 128, 129];
    let wide = "PRIMARIES=0.708 0.292 0.17 0.797 0.131 0.046 0.3127 0.329";
    for line in [
        "FORMAT=32-bit_rle_xyze",
        wide,
        "FORMAT= 32-bit_rle_rgbe \r",
        "PRIMARIES=0 0 0 0 0 0 0 0",
        "PRIMARIES=x",
    ] {
        assert!(near(&of(line, white).unwrap(), [1.0; 3]), "{line}");
    }
    assert!(near(&of(wide, [0, 128, 0, 129]).unwrap(), [-0.588, 1.133, -0.101]));
    // Radiance's own red, from its XYZ (0.5141, 0.2651, 0.0241).
    let red = of("FORMAT=32-bit_rle_xyze", [132, 68, 6, 128]).unwrap();
    assert!(near(&red, [1.0, 0.0, 0.0]), "{red:?}");
    let other = of("FORMAT=32-bit_rle_other", white);
    assert!(matches!(other, Err(Error::Unsupported(_))));
}

#[test]
fn a_damaged_file_is_shown_as_far_as_it_goes() {
    for packing in [Packing::None, Packing::Old, Packing::New] {
        // (No long runs: a row like the one before it would hide what is left of that.)
        let mut pixels = light(100_000, 5);
        pixels.dedup();
        let data = file("-Y 9 +X 40", 40, &pixels[..360], packing);
        let start = data.windows(4).position(|own| own == b" 40\n").unwrap() + 4;
        let (whole, _) = decode_light(&data, Limits::default()).unwrap();
        for len in 0..data.len() {
            let found = decode_light(&data[..len], Limits::default());
            if len < start {
                assert_eq!(found, Err(Error::Truncated), "{len}");
                continue;
            }
            let (found, complete) = found.unwrap();
            assert!(!complete);
            // As far as it goes it is right, and then there is nothing.
            let differ = |(a, b): (&f32, &f32)| a.to_bits() != b.to_bits();
            let first = found.samples().iter().zip(whole.samples()).position(differ);
            let rest = first.map_or(&[][..], |first| &found.samples()[first..]);
            assert!(rest.iter().all(|&v| v == 0.0), "{packing:?} {len}");
            assert!(len < data.len() - 1 || rest.len() <= 120, "{packing:?} {len}");
        }
    }
    // A row of no such length is not one that is packed that way; nor may a count be nothing.
    let good = file("-Y 1 +X 8", 8, &greys(&[9; 8]), Packing::New);
    assert!(decode(&good, Limits::default()).unwrap().complete);
    let mut bad = good.clone();
    bad[good.len() - 8] = 0;
    assert!(!decode(&bad, Limits::default()).unwrap().complete);
}

#[test]
fn as_many_as_there_can_be_at_once() {
    // 128 is so many as they are, and 129 one of the same.
    let plane = [&[128][..], &[3; 128], &[129, 9]].concat();
    let head = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 1 +X 129\n\x02\x02\x00\x81";
    let data = [&head[..], &plane.repeat(4)].concat();
    let (light, complete) = decode_light(&data, Limits::default()).unwrap();
    assert!(complete);
    let [first, .., last] = light.samples() else { return };
    assert!((last / first - 64.0 * 9.5 / 3.5).abs() < 0.01, "{first} {last}");
}

#[test]
fn what_is_no_such_file_is_refused() {
    for bad in [
        "#!RADIANCE\n\n-Y 1 +X 1\n",
        "#?R\n\n-Y 1 -Y 1\n",
        "#?R\n\n-Y 1 X 1\n",
        "#?R\n\n-Y 0 +X 1\n",
        "#?R\n\n-Y 1\n",
    ] {
        assert!(
            matches!(decode(bad.as_bytes(), Limits::default()), Err(Error::Corrupt(_))),
            "{bad}"
        );
    }
    // (There is an end to how much may come first.)
    let long = [&b"#?R\n"[..], &vec![b'a'; 1 << 17]].concat();
    assert_eq!(decode(&long, Limits::default()), Err(Error::Truncated));
}

#[test]
fn limits_are_kept() {
    let data = file("-Y 2 +X 3", 3, &light(6, 1), Packing::None);
    let limits = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    assert!(decode(&data, limits(3, 6)).is_ok());
    for limits in [limits(2, 6), limits(3, 5)] {
        assert_eq!(decode(&data, limits), Err(Error::TooLarge { width: 3, height: 2 }));
        assert_eq!(probe(&data, limits), Err(Error::TooLarge { width: 3, height: 2 }));
    }
    let mut work = 0;
    decode_metered(&data, Look::default(), Limits::default(), &mut work).unwrap();
    assert!(work >= 6 * 16);
    let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() });
    assert!(with(work).is_ok());
    assert_eq!(with(work - 1), Err(Error::WorkLimit));
}
