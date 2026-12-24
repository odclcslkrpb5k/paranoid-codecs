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
    let kinds = [("h", "B,G,R"), ("hhhh", "A,B,G,R"), ("f", "Y"), ("hfuh", "B,G,R,Z"), ("l", "Y")];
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

/// The one piece of a file, whose rows are all packed together: where its length is, and it.
fn piece(data: &[u8]) -> (usize, &[u8]) {
    let long = |at: usize| u32::from_le_bytes(*data[at..].first_chunk().unwrap());
    // It is what the length before it says it is, to the end.
    let is = |at: &usize| usize::try_from(long(*at)).unwrap() == data.len() - at - 4;
    let at = (300..data.len() - 4).find(is).unwrap();
    (at, &data[at + 4..])
}

#[test]
fn a_damaged_piece_is_all_that_is_lost() {
    for number in 1..10 {
        let one = if number < 3 { 1 } else { 16 };
        let spec = format!("{number} 150 {one} 0 0 0 hhh A,B,R");
        let good = openexr(&["write", &spec], &[]);
        let (at, own) = piece(&good);
        // Cut short: what is left of it is shown, or nothing, and it is said.
        // (The last 4 bytes of what is zipped are only a sum to check it by.)
        for less in [9, own.len() / 2, own.len() - 3, own.len()] {
            let mut bad = good[..good.len() - less].to_vec();
            let len = u32::try_from(own.len() - less).unwrap();
            bad[at..at + 4].copy_from_slice(&len.to_le_bytes());
            let (light, complete) = decode_light(&bad, Limits::default()).unwrap();
            assert!(!complete, "{spec}, {less} less");
            assert_eq!(light.size().width(), 150);
        }
        // Full of what cannot be, from anywhere on.
        for from in (0..own.len().min(400)).step_by(4) {
            // (The second is codes of one bit each, of which there are only two.)
            for with in [[0xFF; 3], [0x04, 0x10, 0x41]] {
                let mut bad = good.clone();
                let slots = bad[at + 4 + from..].iter_mut();
                slots.zip(with.iter().cycle()).for_each(|(slot, &v)| *slot = v);
                let found = decode_light(&bad, Limits::default());
                assert!(found.is_ok(), "{spec}, from {from}: {found:?}");
            }
        }
    }
}

#[test]
fn each_part_of_dwa_may_be_lost() {
    let spec = "8 150 32 0 0 0 hhhhf A,B,G,R,Z";
    let good = openexr(&["write", spec], &[]);
    let (at, own) = piece(&good);
    let long = |i: usize| {
        usize::try_from(u64::from_le_bytes(*own[i * 8..].first_chunk().unwrap())).unwrap()
    };
    let rules = usize::from(u16::from_le_bytes([own[88], own[89]]));
    let mut start = 88 + rules;
    // What is packed in no way of its own, the finer numbers, the coarsest, and runs.
    for which in [2, 3, 4, 5] {
        let len = long(which);
        assert!(len > 8, "{which}");
        let mut bad = good.clone();
        bad[at + 4 + start..at + 4 + start + 8].fill(0xFF);
        let (_, complete) = decode_light(&bad, Limits::default()).unwrap();
        assert!(!complete, "{which}");
        start += len;
    }
    // Without its rules it is of the first version, which had these same ones.
    let mut old = good[..at + 4].to_vec();
    let len = u32::try_from(own.len() - rules).unwrap();
    old[at..].copy_from_slice(&len.to_le_bytes());
    old.extend([&1u64.to_le_bytes()[..], &own[8..88], &own[88 + rules..]].concat());
    let read = |data: &[u8]| decode_light(data, Limits::default()).unwrap();
    assert!(read(&old) == read(&good) && read(&old).1);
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
