//! Conformance with GIMP 3.2.2: files of every kind it writes, in every mode it has, and its own pictures of them
//! (`gimp.bin`, made by tools/reference/xcf.py).
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: files known to be good, where a failure is a test failure"
)]

use paranoid_xcf::{Limits, decode};

struct Case {
    name: String,
    file: Vec<u8>,
    picture: Vec<u8>,
}

fn cases() -> Vec<Case> {
    let all = paranoid_inflate::zlib(&include_bytes!("gimp.bin")[1..], 1 << 26);
    assert_eq!(all.problem, None);
    let mut rest = &all.data[..];
    let mut found = Vec::new();
    while rest
        .get(rest.iter().position(|&v| v == b'\n').unwrap_or(0) + 13..)
        .is_some_and(|rest| rest.starts_with(b"gimp xcf "))
    {
        let line = rest.iter().position(|&v| v == b'\n').unwrap();
        let name = String::from_utf8(rest[..line].to_vec()).unwrap();
        let (head, after) = rest[line + 1..].split_first_chunk::<12>().unwrap();
        let [width, height, len] = [0, 4, 8].map(|i| {
            usize::try_from(u32::from_be_bytes(*head[i..].first_chunk().unwrap())).unwrap()
        });
        let (file, after) = after.split_at(len);
        found.push((name, file.to_vec(), width * height * 4));
        rest = after;
    }
    let mut cases = Vec::new();
    for (name, file, len) in found {
        let (picture, after) = rest.split_at(len);
        cases.push(Case { name, file, picture: picture.to_vec() });
        rest = after;
    }
    assert_eq!(rest, [0u8; 0]);
    cases
}

/// How far the picture is from GIMP's, at most (where that is to be seen).
fn far(case: &Case, file: &[u8]) -> u8 {
    let image = decode(file, Limits::default()).unwrap();
    assert!(image.missing.is_nothing(), "{}", case.name);
    assert_eq!(image.raster.samples().len(), case.picture.len(), "{}", case.name);
    let pairs = image.raster.samples().chunks(4).zip(case.picture.chunks(4));
    let one = |(a, b): (&[u8], &[u8])| {
        let all = if b[3] == 0 { 3..4 } else { 0..4 };
        all.map(|i| a[i].abs_diff(b[i])).max().unwrap()
    };
    pairs.map(one).max().unwrap()
}

#[test]
fn every_file_is_as_gimp_shows_it() {
    let cases = cases();
    assert!(cases.len() > 240, "{}", cases.len());
    for case in &cases {
        // (GIMP keeps its own picture as 8 bits of light there, where a step is more than one of ours.)
        let most = if case.name == "depth-u8-linear" { 5 } else { 1 };
        let far = far(case, &case.file);
        assert!(far <= most, "{}: {far}", case.name);
    }
}

#[test]
fn a_mode_has_its_own_ways_when_a_file_says_nothing_of_them() {
    // Files from before 2.10 do not say how a mode works. Today's say it with a number less than nothing where
    // it is GIMP's choice, so without that it is to be the same.
    let mut taken = 0;
    for case in cases().iter().filter(|case| case.name.starts_with("mode-")) {
        let mut file = case.file.clone();
        for at in 0..file.len() - 9 {
            if matches!(file[at..at + 9], [0, 0, 0, 35..=37, 0, 0, 0, 4, 0xFF]) {
                file[at + 2] = 9;
                taken += 1;
            }
        }
        assert!(far(case, &file) <= 1, "{}", case.name);
    }
    assert!(taken > 150, "{taken}");
}
