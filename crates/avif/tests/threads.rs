//! Reading on threads (the `threads` feature) gives exactly what reading on one gives: the same pictures or errors, the same
//! said to be missing and the same work, for grids of all kinds, damaged ones included, whatever the limits.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "a test: made files and their comparison, where a failure is a test failure"
)]

mod build;
mod enc;

use build::{Item, file, frame};
use paranoid_avif::{Error, Image, Limits, Way, decode_metered, decode_metered_threads};
use std::num::NonZeroUsize;

fn av1(data: &[u8]) -> Item {
    Item { kind: "av01", data: data.to_vec(), ..Item::default() }
}

/// What one thread gives, and its work, after two to five gave the same.
fn agrees(name: &str, data: &[u8], limits: Limits) -> (Result<Image, Error>, u64) {
    let mut one = 0;
    let alone = decode_metered(data, Way::Stored, limits, &mut one);
    for threads in 1..=5 {
        let (mut work, count) = (0, NonZeroUsize::new(threads).unwrap());
        let found = decode_metered_threads(data, Way::Stored, limits, &mut work, count);
        assert!(found == alone, "{name} on {threads} threads is another, or another error");
        assert_eq!(work, one, "{name} on {threads} threads: work");
    }
    (alone, one)
}

/// As it is, cut short anywhere, and with limits of all sizes.
fn agrees_always(name: &str, data: &[u8]) {
    let limits = Limits::default();
    let (whole, work) = agrees(name, data, limits);
    let whole = whole.unwrap();
    let size = whole.raster.size();
    let pixels = u64::from(size.width()) * u64::from(size.height());
    let mut refused = 0;
    for part in 0..24 {
        let cut = &data[..data.len() * part / 24];
        let _refused = agrees(&format!("{name} cut to {part}/24"), cut, limits);
        let own = Limits { max_work: work * u64::try_from(part).unwrap() / 24, ..limits };
        let (found, _) = agrees(&format!("{name} with {part}/24 of the work"), data, own);
        refused += u32::from(found == Err(Error::WorkLimit));
    }
    assert!(refused > 20, "{name}: only {refused} are too much work");
    for max_work in [work - 1, work] {
        let (found, _) = agrees(name, data, Limits { max_work, ..limits });
        assert_eq!(found.is_ok(), max_work == work, "{name}");
    }
    // (For a frame read early less is allowed; if it is too large for that, it is read in its turn.)
    for max_pixels in [1, pixels / 5, pixels - 1, pixels, pixels * 2] {
        let (found, _) = agrees(name, data, Limits { max_pixels, ..limits });
        assert!(found.is_ok() == (max_pixels >= pixels), "{name}: {max_pixels} pixels");
    }
}

#[test]
fn threads_change_nothing_but_time() {
    for (kind, size, depth, more) in [
        ("420jpeg", (260, 256), 8, "--cicp 1/13/6 -r full --grid 4x3"),
        ("422p10", (200, 150), 10, "--cicp 1/13/6 -r limited --grid 3x2"),
        ("444alpha", (192, 128), 8, "--cicp 1/13/6 -r full --grid 3x2"),
        ("mono", (128, 192), 8, "--cicp 1/13/6 -r full --grid 1x3"),
        ("444alpha", (80, 50), 8, "--cicp 1/13/6 -r full"),
    ] {
        agrees_always(&format!("{kind} {more}"), &enc::file(kind, size, depth, more));
    }
}

#[test]
fn threads_leave_the_same_out() {
    let one = frame(&enc::file("420jpeg", (64, 64), 8, "--cicp 1/13/6"));
    let other = frame(&enc::file("422", (64, 64), 8, "--cicp 1/13/6"));
    // One that cannot be read, one unlike the first, one that is not there and one that is there again and again.
    for cells in [
        vec![2u16, 3, 4, 2, 9, 2, 2, 4, 2],
        vec![3, 3, 3, 3, 3, 3, 3, 3, 2],
        vec![4, 2, 4, 2, 4, 2, 4, 2, 4],
        vec![9, 9, 9, 9, 9, 9, 9, 9, 9],
        vec![2, 2],
    ] {
        let grid = Item {
            kind: "grid",
            data: vec![0, 0, 2, 2, 0, 190, 0, 180],
            links: vec![("dimg", cells.clone())],
            ..Item::default()
        };
        let data = file(&[grid, av1(&one), av1(b"nothing"), av1(&other)], 1);
        let _found = agrees(&format!("{cells:?}"), &data, Limits::default());
    }
}
