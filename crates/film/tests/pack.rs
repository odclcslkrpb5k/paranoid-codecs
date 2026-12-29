//! Musepack, of files made here: where packets lie, and when they are heard.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test: small made files, where a failure is a test failure"
)]

use paranoid_film::{Container, Error, Key, Limits, Reader, Value};

/// Reads a file, given what is asked for and so many bytes more.
fn read(data: &[u8], range: usize) -> (Reader, Result<(), Error>) {
    let length = u64::try_from(data.len()).unwrap();
    let mut reader = Reader::new(length, Limits { range, ..Limits::default() });
    while let Some(own) = reader.wants() {
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        if let Err(error) = reader.give(&data[own]) {
            return (reader, Err(error));
        }
    }
    (reader, Ok(()))
}

/// Bits of a number, the highest first.
fn put(to: &mut Vec<bool>, own: usize, count: u32) {
    to.extend((0..count).rev().map(|at| own >> at & 1 == 1));
}

/// Bits as bytes.
fn bytes(own: &[bool]) -> Vec<u8> {
    own.chunks(8)
        .map(|own| own.iter().zip(0..8).fold(0, |sum, (own, at)| sum | u8::from(*own) << (7 - at)))
        .collect()
}

/// How many bits the frames have after the number that says so: the last ones begin in a group and end in the next, and one is longer than what is read at once.
const LONG: [usize; 7] = [0, 13, 32, 11, 500_000, 1, 77];

/// A file of version 7: its frames, of which the last has so many samples if that is told; and one more, if there is one.
fn seven(count: usize, last: Option<usize>, has_more: bool) -> Vec<u8> {
    let mut own = Vec::new();
    put(&mut own, count, 32);
    // (Sums and differences, 30 bands, a quality of 5, 48,000 a second.)
    for (what, long) in [(1, 2), (29, 6), (10, 4), (0, 2), (1, 2), (0, 16)] {
        put(&mut own, what, long);
    }
    // (1.5 dB less and half as loud as can be; the album 2.25 dB more, and nothing of its loudest.)
    for (what, long) in [(0x1_0000 - 150, 16), (16_384, 16), (225, 16), (0, 16)] {
        put(&mut own, what, long);
    }
    put(&mut own, usize::from(last.is_some()), 1);
    put(&mut own, last.unwrap_or(0), 11);
    put(&mut own, 0, 20);
    put(&mut own, 115, 8);
    for (number, long) in LONG.iter().cycle().take(count + usize::from(has_more)).enumerate() {
        if number == count {
            put(&mut own, 5, 11);
        }
        put(&mut own, *long, 20);
        own.extend((0..*long).map(|at| (at + number) % 3 == 0));
    }
    while !own.len().is_multiple_of(32) {
        own.push(false);
    }
    let mut file = b"MP+\x17".to_vec();
    for own in bytes(&own).as_chunks::<4>().0 {
        file.extend(own.iter().rev());
    }
    file
}

#[test]
fn frames_that_begin_in_the_middle_of_a_byte() {
    // How many frames are counted, what the last has, whether there is one more; and then how many there are, and where the sound ends.
    for (count, last, has_more, all, ends) in [
        (7, None, false, 7, 7 * 1152 - 481),
        (7, Some(100), false, 7, 6 * 1152 + 100),
        (7, Some(0), true, 8, 7 * 1152),
        (3, Some(1152), true, 4, 3 * 1152),
        (3, Some(672), true, 4, 2 * 1152 + 672),
        (3, Some(671), false, 3, 2 * 1152 + 671),
        (1, Some(1), false, 1, 1),
    ] {
        let data = seven(count, last, has_more);
        for range in [0, 1 << 20] {
            let (reader, result) = read(&data, range);
            assert_eq!(result, Ok(()), "{count} {last:?}");
            let film = reader.film();
            let track = &film.tracks()[0];
            assert_eq!((film.container(), track.codec), (Some(Container::Musepack), *b"MPC7"));
            assert_eq!((film.count(0), track.ends), (all, Some(ends)), "{count} {last:?}");
            assert_eq!((track.setup(*b"priv"), track.second), (Some(&data[..28]), (48_000, 1)));
            for (number, long) in (0..all).zip(LONG.iter().cycle()) {
                let own = film.sample(0, number).unwrap();
                assert_eq!(own.shown, i64::try_from(number).unwrap() * 1152 - 481);
                let at = usize::try_from(own.at).unwrap();
                let mut to = Vec::new();
                let packet = &data[at..at + usize::try_from(own.size).unwrap()];
                film.unpack(0, number, packet, &mut to).unwrap();
                let skip = usize::from(to[0]);
                let bit = |at: usize| to[1 + at / 8] >> (7 - at % 8) & 1 == 1;
                let size = (0..20).fold(0, |sum, at| sum << 1 | usize::from(bit(skip + at)));
                assert_eq!((size, skip < 32), (*long, true), "{number}");
                assert!((0..size).all(|at| bit(skip + 20 + at) == ((at + number) % 3 == 0)));
            }
        }
    }
}

/// What the file says of itself by these names.
fn notes(own: &Reader) -> Vec<(String, Value)> {
    own.film().notes().iter().map(|own| (own.name.clone(), own.value.clone())).collect()
}

#[test]
fn what_version_seven_says_of_itself() {
    let (reader, _) = read(&seven(1, None, false), 0);
    let real = |name: &str, own| (name.to_owned(), Value::Real(own));
    let wanted = [
        real("replaygain_track_gain", -1.5),
        real("replaygain_track_peak", 0.5),
        real("replaygain_album_gain", 2.25),
        ("encoder".to_owned(), Value::Text("mpcenc 1.15".to_owned())),
        real("quality", 5.0),
    ];
    assert_eq!(notes(&reader), wanted);
    assert!(reader.film().notes().iter().any(|own| own.key == Key::Encoder));
}

/// A block of version 8.
fn block(name: [u8; 2], own: &[u8]) -> Vec<u8> {
    // (Its size in two bytes, or in three.)
    let long = own.len() + 4;
    if long < 1 << 14 {
        let size = [u8::try_from(long >> 7).unwrap() | 128, u8::try_from(long & 127).unwrap()];
        return [&name[..], &size, own].concat();
    }
    let long = long + 1;
    let part = |by: usize| u8::try_from(long >> by & 127).unwrap();
    [&name[..], &[part(14) | 128, part(7) | 128, part(0)], own].concat()
}

#[test]
fn blocks_of_version_eight() {
    let head = [&[1, 2, 3, 4][..], &[8, 0xCE, 0x10, 0x81, 0, 0x7B, 0x19]].concat();
    let sizes = [100, 20_000, 0, 90_000];
    let mut told = vec![1];
    // (66.32 decibels, which is 1.5 more than what files are played at.)
    for own in [16_978u16, 0, 0, 0] {
        told.extend(own.to_be_bytes());
    }
    let mut data = b"MPCK".to_vec();
    data.extend(block(*b"SH", &head));
    data.extend(block(*b"RG", &told));
    data.extend(block(*b"EI", &[80 << 1, 1, 30, 1]));
    let mut places = Vec::new();
    for size in sizes {
        // (One that is not known lies between.)
        data.extend(block(*b"XY", &[7; 5]));
        let own = block(*b"AP", &vec![9; size]);
        places.push((u64::try_from(data.len() + own.len() - size).unwrap(), size));
        data.extend(own);
    }
    let whole = data.len();
    data.extend(block(*b"SE", b""));
    data.extend(block(*b"AP", &[1; 9]));
    // (10,000 samples, of which 128 are to be left away, and 4 frames in a packet: the third has the last of them.)
    for range in [0, 1 << 20] {
        let (reader, result) = read(&data, range);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        let track = &film.tracks()[0];
        assert_eq!((film.container(), track.codec), (Some(Container::Musepack), *b"MPC8"));
        assert_eq!((track.setup(*b"priv"), track.second), (Some(&head[4..]), (32_000, 1)));
        assert_eq!((track.ends, film.count(0), film.is_packed()), (Some(10_000 - 128), 3, false));
        for (number, (at, size)) in places.iter().take(3).enumerate() {
            let own = film.sample(0, number).unwrap();
            assert_eq!((own.at, usize::try_from(own.size).unwrap()), (*at, *size));
            assert_eq!(own.shown, i64::try_from(number).unwrap() * 4608 - 481 - 128);
        }
        let notes = notes(&reader);
        assert!(matches!(&notes[0], (name, Value::Real(own))
            if name == "replaygain_track_gain" && (own + 1.5).abs() < 0.01));
        assert_eq!(notes[1].1, Value::Text("mpcenc 1.30.1".to_owned()));
        assert_eq!((notes[2].1.clone(), notes.len()), (Value::Real(5.0), 3));
    }
    // Cut off anywhere it ends, with what there is.
    for long in (0..whole).step_by(997) {
        let (reader, _any) = read(&data[..long], 0);
        let count = reader.film().count(0);
        assert!(count <= 3 && (long < 60_000 || count >= 2), "{long}: {count}");
    }
}
