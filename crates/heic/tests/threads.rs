//! Reading on threads (the `threads` feature) gives exactly what reading on one gives: the same pictures or errors, the same
//! said to be missing and the same work, with files cut short and limits of all sizes. (What else may be in a grid:
//! `paranoid-avif`'s test of the same name.)
#![expect(clippy::unwrap_used, reason = "a test: made files, where a failure is a test failure")]

mod enc;

use paranoid_heic::{Error, Image, Limits, Way, decode_metered, decode_metered_threads};
use std::num::NonZeroUsize;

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

#[test]
fn threads_change_nothing_but_time() {
    for (channels, size, depth, more) in [
        (3, (260, 200), 8, "-q 60 -p chroma=420 --cut-tiles 64"),
        (4, (190, 128), 8, "-q 60 -p chroma=444 --cut-tiles 64"),
        (1, (130, 192), 10, "-q 60 --cut-tiles 64"),
        (4, (80, 50), 8, "-q 60"),
    ] {
        let data = enc::file(channels, size, depth, more);
        let limits = Limits::default();
        let (whole, work) = agrees(more, &data, limits);
        assert!(whole.unwrap().missing.is_nothing());
        for part in 0..16u64 {
            let len = data.len() * usize::try_from(part).unwrap() / 16;
            let _refused = agrees(&format!("{more} cut to {part}/16"), &data[..len], limits);
            let own = Limits { max_work: work * part / 16, ..limits };
            let (found, _) = agrees(&format!("{more} with {part}/16 of the work"), &data, own);
            assert_eq!(found, Err(Error::WorkLimit));
        }
    }
}
