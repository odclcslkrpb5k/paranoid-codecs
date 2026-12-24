//! `OpenEXR` files made here: which part and channels are shown, what else a file says, damage and limits.
#![expect(
    clippy::unwrap_used,
    reason = "a test: small files made here, where a failure is a test failure"
)]

mod common;

use common::{Part, file, part};
use paranoid_exr::{
    Channels, Error, Light, Limits, Look, decode, decode_light, decode_metered, probe,
};

fn read(parts: &[Part]) -> Light {
    let (light, complete) = decode_light(&file(parts, false), Limits::default()).unwrap();
    assert!(complete);
    light
}

/// Two pixels of a layer.
fn two(names: &[&'static str]) -> Part {
    let own = names.iter().zip(1u8..).map(|(&name, i)| {
        let v = f32::from(i);
        (name, 1, vec![v, v / 8.0])
    });
    part([0, 0, 1, 0], own.collect())
}

fn first(parts: &[Part]) -> Vec<f32> {
    let light = read(parts);
    light.samples().iter().take(light.channels().count()).copied().collect()
}

#[test]
fn the_picture_is_that_of_no_layer_or_else_of_the_first() {
    assert_eq!(first(&[two(&["B", "G", "R", "Z"])]), [3.0, 2.0, 1.0]);
    assert_eq!(first(&[two(&["B", "G", "R", "a.B", "a.G", "a.R"])]), [3.0, 2.0, 1.0]);
    assert_eq!(first(&[two(&["Z", "a.B", "a.G", "a.R", "b.R"])]), [4.0, 3.0, 2.0]);
    assert_eq!(first(&[two(&["Z", "a.b.Y"])]), [2.0; 3]);
    // Colours that are not there are black; without any the first channel is grey.
    assert_eq!(first(&[two(&["G"])]), [0.0, 1.0, 0.0]);
    assert_eq!(first(&[two(&["Z", "id"])]), [1.0; 3]);
    // Alpha takes its part out of colours again.
    let mut own = two(&["A", "B", "G", "R"]);
    own.channels[0].2 = vec![0.5, 0.0];
    let light = read(&[own]);
    assert_eq!(light.channels(), Channels::RGBA);
    assert_eq!(light.samples(), [8.0, 6.0, 4.0, 0.5, 0.5, 0.375, 0.25, 0.0]);
    // Of several parts the first that has colours by themselves, then the first with a layer of them.
    let (depth, layer, plain) = (two(&["Z"]), two(&["l.B", "l.G", "l.R"]), two(&["Y"]));
    assert_eq!(first(&[depth.clone(), layer.clone(), plain]), [1.0; 3]);
    assert_eq!(first(&[depth.clone(), layer]), [3.0, 2.0, 1.0]);
    assert_eq!(first(&[depth.clone(), depth]), [1.0; 3]);
}

#[test]
fn numbers_of_every_kind() {
    for (kind, runs) in [(0, false), (1, false), (2, false), (0, true), (1, true), (2, true)] {
        let own: Vec<f32> = (0..60u8).map(|i| f32::from(i / 7)).collect();
        let expected: Vec<f32> = own.iter().flat_map(|&v| [v; 3]).collect();
        let own = Part { runs, ..part([0, 0, 9, 5], vec![("Y", kind, own)]) };
        assert_eq!(read(&[own]).samples(), expected, "{kind} {runs}");
    }
    // What is no number is nothing.
    let odd = part([0, 0, 1, 0], vec![("Y", 2, vec![f32::NAN, 1.0])]);
    assert_eq!(read(&[odd]).samples(), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
}

#[test]
fn what_is_to_be_seen_is_shown() {
    let window =
        |own: [i32; 4]| vec![("displayWindow", "box2i", own.map(i32::to_le_bytes).concat())];
    let own = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let own = part([-1, -1, 1, 0], vec![("Y", 1, own)]);
    let of = |shown| {
        let light = read(&[Part { more: window(shown), ..own.clone() }]);
        let reds: Vec<f32> = light.samples().iter().step_by(3).copied().collect();
        (light.size().width(), light.size().height(), reds)
    };
    // Some of it; more than there is of it; none of it, and then all there is.
    assert_eq!(of([0, 0, 1, 0]), (2, 1, vec![5.0, 6.0]));
    assert_eq!(of([-2, 0, 0, 1]), (3, 2, vec![0.0, 4.0, 5.0, 0.0, 0.0, 0.0]));
    let all = (3, 2, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    for none in [[5, 5, 9, 9], [5, 0, 9, 0], [-9, 0, -2, 0], [0, 1, 1, 9], [0, -9, 1, -2]] {
        assert_eq!(of(none), all, "{none:?}");
    }
    assert_eq!(of([3, 0, 1, 0]), all);
    assert_eq!(of([i32::MIN, i32::MIN, i32::MAX, i32::MAX]), all);
}

#[test]
fn light_is_shown_as_it_is_asked_for() {
    let green = [0.0f32, 1.0, 0.0].map(|v| vec![v]);
    let [blue, green, red] = green;
    let own = part([0, 0, 0, 0], vec![("B", 1, blue), ("G", 1, green), ("R", 1, red)]);
    let shown = decode(&file(std::slice::from_ref(&own), false), Limits::default()).unwrap();
    assert_eq!((shown.raster.samples(), shown.complete), (&[0, 255, 0][..], true));
    // The green of BT.2020 is none that sRGB has.
    let wide = [0.708f32, 0.292, 0.17, 0.797, 0.131, 0.046, 0.3127, 0.329];
    let wide = wide.map(f32::to_le_bytes).concat();
    let more = vec![("chromaticities", "chromaticities", wide)];
    let own = Part { more, ..own };
    let found = read(std::slice::from_ref(&own));
    let near = found.samples().iter().zip([-0.588, 1.133, -0.101]);
    assert!(near.into_iter().all(|(a, b)| (a - b).abs() < 0.002), "{found:?}");
    // Its white is white.
    let white = ["B", "G", "R"].map(|name| (name, 1, vec![1.0]));
    let white = read(&[Part { channels: white.to_vec(), ..own.clone() }]);
    assert!(white.samples().iter().all(|v| (v - 1.0).abs() < 0.001), "{white:?}");
    let look = Look { exposure: -2.0, soft: false };
    let data = file(&[own], false);
    let shown = decode_metered(&data, look, Limits::default(), &mut 0).unwrap();
    assert_eq!(shown.raster.samples(), [0, 145, 0]);
}

fn large(tile: Option<(u32, u32)>, runs: bool) -> Part {
    let own = (0..1500u16).map(|i| f32::from(1 + i % 64) / 64.0).collect();
    Part { tile, runs, ..part([3, -4, 52, 25], vec![("Y", 1, own)]) }
}

#[test]
fn pieces_are_found_wherever_they_are() {
    for tile in [None, Some((16, 8)), Some((1, 1)), Some((900, 900))] {
        let own = large(tile, false);
        let good = file(std::slice::from_ref(&own), false);
        let (expected, _) = decode_light(&good, Limits::default()).unwrap();
        // The last first; and a list of places that is all 0, as when who wrote it did not get to its end.
        let other = file(std::slice::from_ref(&own), true);
        let count = match tile {
            None => 30,
            Some((wide, high)) => {
                50usize.div_ceil(wide.try_into().unwrap())
                    * 30usize.div_ceil(high.try_into().unwrap())
            }
        };
        let bytes = 1500 * 2 + count * if tile.is_some() { 20 } else { 8 };
        let mut lost = other.clone();
        let start = lost.len() - bytes - count * 8;
        lost[start..start + count * 8].fill(0);
        let mut wrong = good.clone();
        wrong[start..start + 8].fill(0x11);
        for data in [other, lost, wrong] {
            assert_eq!(decode_light(&data, Limits::default()), Ok((expected.clone(), true)));
        }
        // The same as the second of two parts.
        let parts = [two(&["Z"]), own];
        assert_eq!(read(&parts), expected);
        let mut lost = file(&parts, true);
        let more = (count + 1) * 4 + 12;
        let start = lost.len() - bytes - more - (count + 1) * 8;
        lost[start..start + (count + 1) * 8].fill(0);
        assert_eq!(decode_light(&lost, Limits::default()), Ok((expected, true)));
    }
}

#[test]
fn a_damaged_file_is_shown_as_far_as_it_goes() {
    for (tile, runs) in [(None, false), (None, true), (Some((16, 8)), true)] {
        let data = file(&[large(tile, runs)], false);
        let (whole, _) = decode_light(&data, Limits::default()).unwrap();
        let mut shown = 0;
        for len in 0..data.len() {
            match decode_light(&data[..len], Limits::default()) {
                Ok((found, complete)) => {
                    assert!(!complete, "{len}");
                    let pairs = found.samples().iter().zip(whole.samples());
                    let same = pairs.filter(|(a, b)| a.to_bits() == b.to_bits()).count();
                    // Never less than was there before.
                    assert!(same + 150 >= shown, "{len}: {same} {shown}");
                    shown = shown.max(same);
                }
                Err(why) => assert!(why == Error::Truncated && shown == 0, "{len}: {why}"),
            }
        }
        assert!(shown > 4300, "{shown}");
    }
}

#[test]
fn what_is_no_such_picture_is_refused() {
    let good = file(&[two(&["Y"])], false);
    let refused = |data: &[u8]| decode(data, Limits::default()).unwrap_err();
    assert!(matches!(refused(b"\x76\x2F\x31\x02\0\0\0\0"), Error::Corrupt(_)));
    let mut bad = good.clone();
    bad[4] = 3;
    assert!(matches!(refused(&bad), Error::Unsupported(_)));
    // Pixels of many depths; no channels; a window of nothing; a packing that is not known.
    let deep = |own: Part| Part { more: vec![("type", "string", b"deepscanline".to_vec())], ..own };
    assert!(matches!(refused(&file(&[deep(two(&["Y"]))], false)), Error::Unsupported(_)));
    assert!(matches!(refused(&file(&[two(&[])], false)), Error::Corrupt(_)));
    let mut bad = good.clone();
    bad[5] = 8;
    assert!(matches!(refused(&bad), Error::Unsupported(_)));
    for size in [(0, 1), (1, 0)] {
        let none = Part { tile: Some((1, 1)), ..two(&["Y"]) };
        let mut bad = file(&[none], false);
        let at = bad.windows(15).position(|own| own == b"tiles\0tiledesc\0").unwrap() + 19;
        [bad[at], bad[at + 4]] = [size.0, size.1];
        assert!(matches!(refused(&bad), Error::Corrupt(_)));
    }
    // (But another part of the same file may be shown.)
    assert_eq!(first(&[two(&["Z"]), two(&["Y"])]), [1.0; 3]);
    let find =
        |text: &[u8]| good.windows(text.len()).position(|own| own == text).unwrap() + text.len();
    let mut bad = good.clone();
    bad[find(b"dataWindow\0box2i\0") + 4] = 9;
    assert!(matches!(refused(&bad), Error::Corrupt(_)));
    let mut bad = good.clone();
    let at = find(b"compression\0compression\0") + 4;
    bad[at] = 10;
    let end = bad.len() - 8;
    bad[end..end + 4].copy_from_slice(&3u32.to_le_bytes());
    assert!(matches!(refused(&bad), Error::Unsupported(_)));
}

#[test]
fn limits_are_kept() {
    let data = file(&[large(Some((16, 8)), true)], false);
    let limits = |max_side, max_pixels| Limits { max_side, max_pixels, ..Limits::default() };
    let info = probe(&data, limits(50, 1500)).unwrap();
    assert_eq!((info.width, info.height, info.alpha, info.parts), (50, 30, false, 1));
    for limits in [limits(49, 1500), limits(50, 1499)] {
        assert_eq!(decode(&data, limits), Err(Error::TooLarge { width: 50, height: 30 }));
        assert_eq!(probe(&data, limits), Err(Error::TooLarge { width: 50, height: 30 }));
    }
    let mut work = 0;
    decode_metered(&data, Look::default(), Limits::default(), &mut work).unwrap();
    assert!(work > 1500 * 10);
    let with = |max_work| decode(&data, Limits { max_work, ..Limits::default() });
    assert!(with(work).is_ok());
    for less in [1, 100, work / 2, work] {
        assert_eq!(with(work - less), Err(Error::WorkLimit));
    }
}
