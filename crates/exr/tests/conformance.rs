//! Conformance with `OpenEXR` (tools/reference/openexr.cc): files it makes, in every packing, and its own light of them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made pictures and their comparison, where a failure is a test failure"
)]

mod openexr;

use openexr::openexr;
use paranoid_exr::{Limits, decode_light};

/// How far ours is from theirs, at most, as a part of the light (or of 1/16, when there is less).
fn far(name: &str, data: &[u8]) -> f32 {
    let theirs = openexr(&["read"], data);
    let end = theirs.iter().position(|&v| v == b'\n').unwrap();
    let (ours, complete) = decode_light(data, Limits::default()).unwrap();
    assert!(complete, "{name}");
    let size = format!("{} {}", ours.size().width(), ours.size().height());
    assert_eq!(theirs[..end], *size.as_bytes(), "{name}");
    let each = ours.channels().count();
    let mut most = 0.0f32;
    let pixels = ours.samples().chunks(each).zip(theirs[end + 1..].as_chunks::<16>().0);
    for (ours, theirs) in pixels {
        let [r, g, b, a] =
            [0, 4, 8, 12].map(|at| f32::from_le_bytes(*theirs[at..].first_chunk().unwrap()));
        // (There colours are as much as is seen of them.)
        let a = a.clamp(0.0, 1.0);
        let by = if a > 0.0 { 1.0 / a } else { 1.0 };
        let theirs = [r * by, g * by, b * by, a];
        for (&ours, theirs) in ours.iter().zip(theirs) {
            most = most.max((ours - theirs).abs() / theirs.abs().max(0.0625));
        }
    }
    most
}

/// The packings, by their numbers.
const PACKINGS: [&str; 10] =
    ["none", "runs", "zip", "zip 16", "piz", "pxr24", "b44", "b44a", "dwaa", "dwab"];

fn check(sizes: &[&str], kinds: &[(&str, &str)]) {
    for (number, packing) in PACKINGS.iter().enumerate() {
        for size in sizes {
            for (kinds, names) in kinds {
                let spec = format!("{number} {size} {kinds} {names}");
                let far = far(&spec, &openexr(&["write", &spec], &[]));
                // (Theirs unwaves DWA's squares in another order, with other last bits.)
                let most = if number < 8 { 1e-6 } else { 5e-3 };
                assert!(far <= most, "{packing}, {spec}: {far}");
            }
        }
    }
}

#[test]
fn rows_of_every_packing() {
    let kinds = [("h", "B,G,R"), ("hhhh", "A,B,G,R"), ("f", "Y"), ("hfuh", "B,G,R,Z")];
    check(&["1 1 0 0 0", "7 5 -3 -9 0", "130 70 5 3 0", "300 257 0 0 0"], &kinds);
}

#[test]
fn more_values_than_14_bits_have() {
    // PIZ has another wavelet for them, which takes many pixels in one piece that are all different.
    let spec = "4 1500 40 0 0 0 fff B,G,R";
    let far = far(spec, &openexr(&["write", spec], &[]));
    assert!(far <= 1e-6, "{far}");
}

#[test]
fn tiles_of_every_packing() {
    let kinds = [("h", "B,G,R"), ("ffhf", "A,B,G,R")];
    check(&["130 70 5 3 64", "100 90 -7 0 13", "20 300 0 0 256"], &kinds);
}

#[test]
fn colours_at_fewer_places() {
    // It spreads colours with a longer wave than ours, so only what changes slowly is the same.
    for (packing, size) in [(3, "200 150 0 0"), (4, "202 152 0 0"), (6, "64 64 2 4")] {
        let spec = format!("{packing} {size}");
        let far = far(&spec, &openexr(&["sparse", &spec], &[]));
        assert!(far < 0.05, "{spec}: {far}");
    }
}
