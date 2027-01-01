//! Films of arbitrary samples at arbitrary times: what is written is read as it was, each sample at its place. Three bytes say what each sample is.
#![no_main]

use libfuzzer_sys::fuzz_target;
use paranoid_film::{Limits, Reader};
use paranoid_tomkv::{Kind, Sample, Track, Writer};

/// A tenth of a millisecond, by which the file counts, in nanoseconds.
const UNIT: u64 = 100_000;

fuzz_target!(|data: &[u8]| {
    let Some((&[count, setup], input)) = data.split_first_chunk::<2>() else { return };
    let count = usize::from(count) % 4 + 1;
    let pictures =
        Kind::Pictures { width: 16, height: 16, shown: None, colour: None, fields: None };
    let sound = Kind::Sound { rate: 8000, channels: 1, depth: None };
    let setup = &input[..input.len().min(setup.into())];
    let tracks: Vec<Track> = [pictures, sound, Kind::Text, pictures][..count]
        .iter()
        .map(|kind| Track {
            kind: *kind,
            codec: "X_TEST",
            setup,
            each: None,
            language: None,
            name: None,
        })
        .collect();
    let (mut writer, mut film) = Writer::new(&tracks).unwrap();
    let mut wanted = vec![Vec::new(); count];
    let mut time = 0u64;
    for own in input.as_chunks::<3>().0 {
        // (Steps to both sides, and now and then a long one; sizes at which lengths take more bytes.)
        let step = u64::from(own[1]) * if own[0] & 0x40 > 0 { 300 } else { 7 };
        time = if own[0] & 0x80 > 0 { time.saturating_sub(step) } else { time + step };
        let track = usize::from(own[0] & 3) % count;
        let long = usize::from(own[2]) * if own[0] & 0x20 > 0 { 129 } else { 1 };
        let bytes = vec![own[1]; long];
        let begins = own[0] & 4 > 0;
        let lasts = (own[0] & 8 > 0).then(|| u64::from(own[2]) * UNIT);
        let sample = Sample { track, time: time * UNIT, lasts, begins, data: &bytes };
        // (One that is too early is refused, and leaves no trace.)
        if let Ok(own) = writer.sample(&sample) {
            film.extend(own);
            wanted[track].push((time, begins, bytes));
        }
    }
    let end = writer.end().unwrap();
    film.extend(end.last);
    for (at, own) in end.over {
        film[at as usize..][..own.len()].copy_from_slice(&own);
    }
    let mut reader = Reader::new(film.len() as u64, Limits::default());
    while let Some(own) = reader.wants() {
        reader.give(&film[own.start as usize..own.end as usize]).unwrap();
    }
    assert!(reader.film().is_whole());
    for (track, wanted) in wanted.iter().enumerate() {
        assert_eq!(reader.film().count(track), wanted.len());
        for (number, (time, begins, bytes)) in wanted.iter().enumerate() {
            let own = reader.film().sample(track, number).unwrap();
            let second = reader.film().tracks()[track].second;
            assert_eq!(own.shown as u64 * 10_000 * u64::from(second.1), time * u64::from(second.0));
            // (Sound and text stand for themselves, whatever is said.)
            assert_eq!(own.begins, Some(*begins || matches!(track, 1 | 2)));
            assert!(film[own.at as usize..][..own.size as usize] == bytes[..]);
        }
    }
});
