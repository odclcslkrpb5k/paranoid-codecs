//! Reading on threads (the `threads` feature) gives exactly what reading on one gives: the same pictures or errors, the same
//! said to be missing and the same work, with files cut short, damaged, and with limits of all sizes.
#![expect(clippy::unwrap_used, reason = "a test: made files, where a failure is a test failure")]

mod common;

use common::{File, Layer, PLAIN, layer, noise};
use paranoid_xcf::{Error, Image, Limits, decode_metered, decode_metered_threads};
use std::num::NonZeroUsize;

/// What one thread gives, and its work, after one to five gave the same.
fn agrees(name: &str, data: &[u8], limits: Limits) -> (Result<Image, Error>, u64) {
    let mut one = 0;
    let alone = decode_metered(data, limits, &mut one);
    for threads in 1..=5 {
        let (mut work, count) = (0, NonZeroUsize::new(threads).unwrap());
        let found = decode_metered_threads(data, limits, &mut work, count);
        assert!(found == alone, "{name} on {threads} threads is another, or another error");
        assert_eq!(work, one, "{name} on {threads} threads: work");
    }
    (alone, one)
}

/// Seven bands and a bit, of layers in a mode, one of them masked and one in a group.
fn file(mode: u32, packing: u8) -> File {
    let size = (100, 460);
    let number = |v: u32| v.to_be_bytes().to_vec();
    let all = 100 * 460;
    let masked = Layer {
        properties: vec![(7, number(mode)), (11, number(1))],
        mask: Some(noise(all, 3)),
        ..layer(size, 1, noise(all * 4, 1))
    };
    let small =
        Layer { properties: vec![(7, number(mode)), (15, number(70).repeat(2))], ..masked.clone() };
    let group = Layer { properties: vec![(29, vec![]), (30, number(0))], ..layer(size, 1, vec![]) };
    let inside =
        Layer { properties: vec![(7, number(mode)), (30, number(0).repeat(2))], ..masked.clone() };
    let layers = vec![masked, group, inside, small, layer(size, 1, noise(all * 4, 2))];
    File { size, packing, layers, ..PLAIN }
}

#[test]
fn threads_change_nothing_but_time() {
    let alone = File { layers: vec![layer((90, 400), 1, noise(144_000, 1))], ..file(28, 1) };
    for (name, file) in [
        ("normal, runs", file(28, 1)),
        ("dissolved, zlib", file(1, 2)),
        ("screen, not packed", file(31, 0)),
        ("one layer", alone),
    ] {
        let data = file.bytes();
        let limits = Limits::default();
        let (whole, work) = agrees(name, &data, limits);
        assert!(whole.unwrap().missing.is_nothing(), "{name}");
        for part in 0..8u64 {
            let len = data.len() * usize::try_from(part).unwrap() / 8;
            let _refused = agrees(&format!("{name}, cut to {part}/8"), &data[..len], limits);
            let own = Limits { max_work: work * part / 8, ..limits };
            let (found, _) = agrees(&format!("{name}, {part}/8 of the work"), &data, own);
            // (What is done is shown, if there is any.)
            assert!(found.map_or_else(|e| e == Error::WorkLimit, |own| own.missing.limited));
            let mut bad = data.clone();
            for at in (len..data.len()).step_by(997) {
                bad[at] ^= 0x55;
            }
            let _damaged = agrees(&format!("{name}, damaged from {part}/8"), &bad, limits);
        }
    }
}
