//! Films put together here, in parts as `avifenc` does not make them.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    reason = "a test: small files made here, where a failure is a test failure"
)]
#![allow(dead_code, reason = "each test uses some of it")]

use crate::build::{boxed, frame};

/// What of a box's data comes after its version, flags and `skip` bytes more, as numbers of four bytes.
fn numbers(file: &[u8], kind: &[u8], skip: usize) -> Vec<u32> {
    let at = file.windows(4).position(|own| own == kind).unwrap();
    let len = u32::from_be_bytes(*file.get(at - 4..).unwrap().first_chunk().unwrap());
    let end = at + usize::try_from(len).unwrap() - 4;
    let data = file.get(at + 8 + skip..end).unwrap();
    data.as_chunks().0.iter().map(|own| u32::from_be_bytes(*own)).collect()
}

/// The samples of a file with one track, whose data is all there is.
pub(crate) fn samples(file: &[u8]) -> Vec<Vec<u8>> {
    let mut rest = &frame(file)[..];
    let mut take = |len: u32| {
        let (own, after) = rest.split_at(usize::try_from(len).unwrap());
        rest = after;
        own.to_vec()
    };
    numbers(file, b"stsz", 8).into_iter().map(&mut take).collect()
}

/// A film of samples in parts that hold so many each, the last of which come first in the file; where they are is said in 8
/// bytes or 4. Each is shown for as many ticks as `times` has for it, of 100 in a second.
pub(crate) fn film(samples: &[Vec<u8>], parts: &[u32], times: &[u32], wide: bool) -> Vec<u8> {
    made(&boxed("av01", &[0; 78]), samples, (parts, wide), (times, &[]))
}

/// The same with frames as `entry` says, of which each is shown so many ticks later than it is stored, if that is told.
pub(crate) fn made(
    entry: &[u8],
    samples: &[Vec<u8>],
    (parts, wide): (&[u32], bool),
    (times, later): (&[u32], &[i32]),
) -> Vec<u8> {
    let table = |rows: &[Vec<u32>]| {
        let count = u32::try_from(rows.len()).unwrap();
        let all = [0, count].into_iter().chain(rows.concat());
        all.flat_map(u32::to_be_bytes).collect::<Vec<u8>>()
    };
    let mut rest = samples;
    let data: Vec<Vec<u8>> = parts
        .iter()
        .map(|&count| {
            let (own, after) = rest.split_at(usize::try_from(count).unwrap());
            rest = after;
            own.concat()
        })
        .collect();
    let lens: Vec<u32> = samples.iter().map(|own| u32::try_from(own.len()).unwrap()).collect();
    // (A row only where it is another number than before.)
    let mut rows: Vec<Vec<u32>> = Vec::new();
    for (number, &count) in (1u32..).zip(parts) {
        if rows.last().is_none_or(|own| own.get(1) != Some(&count)) {
            rows.push(vec![number, count, 1]);
        }
    }
    let make = |from: usize| {
        let mut places = Vec::new();
        for i in 0..data.len() {
            let after: usize = data.iter().skip(i + 1).map(Vec::len).sum();
            let at = u32::try_from(from + after).unwrap();
            places.push(if wide { vec![0, at] } else { vec![at] });
        }
        let sizes = [&[0; 8][..], &lens.iter().flat_map(|v| v.to_be_bytes()).collect::<Vec<_>>()];
        let mut sizes = sizes.concat();
        sizes.splice(8..8, u32::try_from(lens.len()).unwrap().to_be_bytes());
        let later: Vec<_> = later.iter().map(|own| vec![1, own.cast_unsigned()]).collect();
        let tables = [
            boxed("ctts", &table(&later)),
            boxed("stsd", &[&[0, 0, 0, 0, 0, 0, 0, 1][..], entry].concat()),
            boxed("stts", &table(&times.iter().map(|&own| vec![1, own]).collect::<Vec<_>>())),
            boxed("stsc", &table(&rows)),
            boxed("stsz", &sizes),
            boxed(if wide { "co64" } else { "stco" }, &table(&places)),
        ];
        let mut clock = vec![0; 24];
        clock.splice(12..16, 100u32.to_be_bytes());
        let mut head = vec![0; 84];
        head.splice(12..16, 1u32.to_be_bytes());
        let minf = boxed("minf", &boxed("stbl", &tables.concat()));
        let mdia = boxed("mdia", &[boxed("mdhd", &clock), minf].concat());
        let film = boxed("moov", &boxed("trak", &[boxed("tkhd", &head), mdia].concat()));
        [boxed("ftyp", b"avis\0\0\0\0"), film].concat()
    };
    let from = make(0).len() + 8;
    let all: Vec<u8> = data.iter().rev().flatten().copied().collect();
    [make(from), boxed("mdat", &all)].concat()
}
