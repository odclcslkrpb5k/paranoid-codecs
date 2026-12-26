//! Where the parts of a film lie, of any bytes. Never a panic, and never without an end: each range that is wanted lies in
//! the file and has something in it. However much is given at once, the film is the same; and samples lie in the file.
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
    let (one, first) = read(data, 0, 0);
    let (other, second) = read(data, 1000, 1 << 16);
    assert_eq!(first, second);
    let (film, same) = (one.film(), other.film());
    assert_eq!(film.tracks(), same.tracks());
    for track in 0..film.tracks().len() {
        assert_eq!(film.count(track), same.count(track));
        for number in 0..film.count(track) {
            let own = film.sample(track, number).unwrap();
            assert_eq!(Some(own), same.sample(track, number));
            assert!(own.at + u64::from(own.size) <= data.len() as u64);
            assert!(matches!(film.at(track, own.shown), Shown::Sample(_)));
        }
    }
});
