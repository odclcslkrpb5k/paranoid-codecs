//! Where the parts of a film lie, of any bytes. Never a panic, and never without an end: each range that is wanted lies in
//! the file and has something in it. However much is given at once, the film is the same; and what is shown when a sample
//! is shown is shown at that time.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_film::{Error, Limits, Reader, Shown};

fn read(data: &[u8], more: usize, range: usize) -> (Reader, Option<Error>) {
    let length = data.len() as u64;
    let mut reader = Reader::new(length, Limits { range, index: 1 << 20 });
    while let Some(own) = reader.wants() {
        assert!(own.start < own.end && own.end <= length);
        let to = data.len().min(own.end as usize + more);
        if let Err(error) = reader.give(&data[own.start as usize..to]) {
            assert!(reader.film().is_whole());
            return (reader, Some(error));
        }
    }
    (reader, None)
}

fuzz_target!(|data: &[u8]| {
    let length = data.len() as u64;
    let (one, first) = read(data, 0, 0);
    let (other, second) = read(data, 1000, 1 << 16);
    assert_eq!(first, second);
    let (film, same) = (one.film(), other.film());
    assert_eq!(film.tracks(), same.tracks());
    for track in 0..film.tracks().len() {
        assert_eq!(film.count(track), same.count(track));
        // (A table can say that there are four thousand million.)
        let last = film.count(track).saturating_sub(100);
        for number in (0..film.count(track).min(100)).chain(last..film.count(track)) {
            let own = film.sample(track, number);
            assert_eq!(own, same.sample(track, number));
            let Some(own) = own else { continue };
            // (In packets nothing is larger than the file; elsewhere it may say so.)
            if film.is_packed() && own.at < length {
                let from = &data[own.at as usize..];
                let bytes = &from[..from.len().min(own.size as usize)];
                let mut to = Vec::new();
                let _may_be_cut = film.unpack(track, number, bytes, &mut to);
                assert!(to.len() <= bytes.len());
            }
            assert!(own.until.is_none_or(|until| until > own.shown));
            assert!(film.begin(track, number).is_none_or(|begins| begins <= number));
            if data.starts_with(b"DKIF") {
                assert!(own.at + u64::from(own.size) <= data.len() as u64);
            }
            if let Shown::Sample(shown) = film.at(track, own.shown) {
                assert!(film.sample(track, shown).unwrap().shown <= own.shown);
            }
        }
    }
});
