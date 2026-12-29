//! Subtitles that are pictures, in films in packets and in files of their own.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: small numbers and made films, where a failure is a test failure"
)]

use paranoid_film::{Container, Film, Kind, Limits, Reader, Shown};

/// Reads a film, so many bytes at a time at the most.
fn read(data: &[u8], range: usize) -> Reader {
    let limits = Limits { range, ..Limits::default() };
    let mut reader = Reader::new(data.len() as u64, limits);
    while let Some(own) = reader.wants() {
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        reader.give(&data[own]).unwrap();
    }
    reader
}

fn samples(film: &Film, data: &[u8], track: usize) -> Vec<(i64, Option<bool>, Vec<u8>)> {
    let one = |number| {
        let own = film.sample(track, number).unwrap();
        let from = usize::try_from(own.at).unwrap();
        let mut bytes = Vec::new();
        let size = usize::try_from(own.size).unwrap();
        film.unpack(track, number, &data[from..from + size], &mut bytes).unwrap();
        (own.shown, own.begins, bytes)
    };
    (0..film.count(track)).map(one).collect()
}

/// A piece of a set: its kind, and so many bytes.
fn piece(kind: u8, long: u16) -> Vec<u8> {
    let mut own = vec![kind];
    own.extend(long.to_be_bytes());
    own.extend((0..long).map(|at| (at % 251) as u8 ^ kind));
    own
}

/// A set, that needs others before it or not.
fn set(state: u8, long: u16) -> Vec<Vec<u8>> {
    let mut first = piece(0x16, 19);
    first[10] = state;
    vec![first, piece(0x17, 10), piece(0x14, 2 + 5 * 30), piece(0x15, long), piece(0x80, 0)]
}

/// A stamp of a time, as pieces have it.
fn stamp(time: u64) -> [u8; 5] {
    let part = |by: u32| ((time >> by & 0x7F) << 1) as u8 | 1;
    let first = 0x21 | ((time >> 30 & 7) << 1) as u8;
    [first, (time >> 22) as u8, part(15), (time >> 7) as u8, part(0)]
}

/// Sent in packets of 188 bytes: a list of streams, and pieces of them.
fn sent(kinds: &[(u16, u8)], is_disc: bool, pieces: &[(u16, u64, Vec<u8>)]) -> Vec<u8> {
    let mut all = Vec::new();
    let mut put = |id: u16, begins: bool, body: &[u8]| {
        all.extend([0x47, (id >> 8) as u8 | u8::from(begins) << 6, id as u8]);
        let fill = 184 - body.len();
        all.push(if fill > 0 { 0x30 } else { 0x10 });
        if fill > 0 {
            all.push(fill as u8 - 1);
            all.extend(std::iter::repeat_n(0, fill - 1));
        }
        all.extend(body);
    };
    let table = |own: &[u8]| {
        let mut all = vec![0, own[0]];
        all.extend((0xB000 | (own.len() as u16 + 3)).to_be_bytes());
        all.extend(&own[1..]);
        all.extend([0; 4]);
        all
    };
    put(0, true, &table(&[0, 0, 1, 0xC1, 0, 0, 0, 1, 0xE0, 0x20]));
    let mark: &[u8] = if is_disc { b"\x05\x04HDMV" } else { &[] };
    let mut list = [&[2, 0, 1, 0xC1, 0, 0, 0xE1, 0, 0xF0, mark.len() as u8], mark].concat();
    for (id, kind) in kinds {
        list.extend([*kind, 0xE0 | (id >> 8) as u8, *id as u8, 0xF0, 6, 0x0A, 4]);
        list.extend(b"fra\0");
    }
    put(0x20, true, &table(&list));
    for (id, time, bytes) in pieces {
        let mut own = vec![0, 0, 1, 0xBD, 0, 0, 0x80, 0x80, 5];
        own.extend(stamp(*time));
        own.extend(bytes);
        for (which, own) in own.chunks(184).enumerate() {
            put(*id, which == 0, own);
        }
    }
    all
}

/// Sets among sound, one of them long after the others: each is one sample, with the time of its first piece.
#[test]
fn sets_in_a_stream_that_is_sent() {
    /// In units of these streams.
    const SECOND: u64 = 90_000;
    let sets =
        [(SECOND, set(0x80, 5000)), (3 * SECOND, set(0, 40)), (300 * SECOND, set(0x40, 700))];
    let mut pieces = Vec::new();
    for second in 0..310 {
        let time = 50 * SECOND + second * SECOND;
        pieces.push((0x101, time, vec![1; 60]));
        // (They lie a little before what they are shown with.)
        for (_, all) in sets.iter().filter(|own| own.0 == (second + 1) * SECOND) {
            // (Pieces after the first have times of their own.)
            pieces.extend(
                (0u64..).zip(all).map(|(more, own)| (0x102, time + SECOND - more, own.clone())),
            );
        }
    }
    // The last is cut off before its end.
    pieces.push((0x102, 400 * SECOND, set(0x80, 9)[0].clone()));
    let data = sent(&[(0x101, 0x81), (0x102, 0x90)], true, &pieces);
    for range in [0, 1 << 16, 1 << 30] {
        let reader = read(&data, range);
        let film = reader.film();
        let track = &film.tracks()[1];
        assert_eq!((track.kind, &track.codec), (Kind::Text, b"pgs "));
        assert_eq!((track.language, track.is_default), (Some(*b"fra"), false));
        let mut wanted: Vec<_> = sets
            .iter()
            .map(|(time, all)| (time.cast_signed(), Some(all[0][10] != 0), all.concat()))
            .collect();
        wanted.push((350 * SECOND.cast_signed(), Some(true), set(0x80, 9)[0].clone()));
        assert!(samples(film, &data, 1).eq(&wanted), "{range}");
        assert_eq!(
            [0, 1, 2, 3].map(|own| film.begin(1, own)),
            [Some(0), Some(0), Some(2), Some(3)]
        );
        assert_eq!(film.sample(1, 0).unwrap().until, Some(3 * SECOND.cast_signed()));
        assert_eq!(film.at(1, 0), Shown::Nothing);
        assert_eq!(film.at(1, 200 * SECOND.cast_signed()), Shown::Sample(1));
        // (There is a way to it by the sound only.)
        assert!(reader.near(1, 200 * SECOND.cast_signed()).is_none());
        let near = reader.near(0, 200 * SECOND.cast_signed()).unwrap();
        assert_eq!(near.film().tracks().len(), 2);
    }
    // Of nothing but discs, as others mean something else by that kind.
    let data = sent(&[(0x101, 0x81), (0x102, 0x90)], false, &pieces);
    assert_eq!(read(&data, 0).film().tracks().len(), 1);
}

/// While the film is read, it is known soon that nothing new is shown: not only when the next one comes.
#[test]
fn what_is_shown_before_all_is_read() {
    let mut pieces = Vec::new();
    for second in 0..3000u64 {
        pieces.push((0x101, second * 90_000, vec![1; 1200]));
        if second == 2 {
            pieces.extend(set(0x80, 100).into_iter().map(|own| (0x102, 3 * 90_000, own)));
        }
    }
    let data = sent(&[(0x101, 0x81), (0x102, 0x90)], true, &pieces);
    let mut reader = Reader::new(data.len() as u64, Limits { range: 1 << 16, ..Limits::default() });
    let mut seen = false;
    while let Some(own) = reader.wants() {
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        reader.give(&data[own]).unwrap();
        let film = reader.film();
        if film.tracks().len() == 2 && film.at(0, 90_000 * 300) != Shown::NotYet && !film.is_whole()
        {
            assert_eq!(film.at(1, 90_000 * 200), Shown::Sample(0));
            assert_eq!(film.at(1, 90_000), Shown::Nothing);
            assert_eq!(
                film.at(1, 90_000 * 2999),
                if film.at(0, 90_000 * 2998) == Shown::NotYet {
                    Shown::NotYet
                } else {
                    Shown::Sample(0)
                }
            );
            seen = true;
        }
    }
    assert!(seen);
}

/// In a file of their own, times are those of the film that they are for.
#[test]
fn a_file_of_sets() {
    let sets = [(450_000u32, set(0x80, 5000)), (500_000, set(0, 40)), (9_000_000, set(0, 7))];
    let mut data = Vec::new();
    for (number, (time, all)) in sets.iter().enumerate() {
        for own in all {
            data.extend(b"PG");
            data.extend(time.to_be_bytes());
            data.extend([0; 4]);
            data.extend(own);
        }
        if number == 1 {
            // (What does not belong there is passed over.)
            data.extend(b"PPnothing P");
        }
    }
    // (Among them those that cut the first piece of the second set anywhere.)
    let cuts = 5200..5350;
    for range in cuts.chain([0, 1 << 30]) {
        let reader = read(&data, range);
        let film = reader.film();
        assert_eq!(film.container(), Some(Container::Pgs));
        assert_eq!((film.tracks()[0].kind, &film.tracks()[0].codec), (Kind::Text, b"pgs "));
        let wanted =
            sets.iter().map(|(time, all)| (i64::from(*time), Some(all[0][10] != 0), all.concat()));
        assert!(samples(film, &data, 0).eq(&wanted.collect::<Vec<_>>()), "{range}");
        assert!(reader.near(0, 0).is_none());
    }
}

/// Those of a DVD say how long they are, and lie in pieces, which may have times of their own.
#[test]
fn subtitles_of_a_dvd() {
    let one = |long: u16| [&long.to_be_bytes()[..], &vec![7; usize::from(long) - 2]].concat();
    let (first, second, third) = (one(3000), one(500), one(2500));
    let mut data = Vec::new();
    let mut put = |time: Option<u64>, own: &[u8]| {
        data.extend([0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8, 0, 0, 1, 0xBD]);
        let more = if time.is_some() { 5 } else { 0 };
        data.extend((own.len() as u16 + 4 + more).to_be_bytes());
        data.extend([0x81, if more > 0 { 0x80 } else { 0 }, more as u8]);
        data.extend(time.into_iter().flat_map(stamp));
        data.push(0x21);
        data.extend(own);
    };
    put(Some(90_000), &first[..2000]);
    put(None, &first[2000..]);
    // One of which a piece is missing, and the next.
    put(Some(200_000), &third[..2000]);
    put(Some(300_000), &second);
    // One whose pieces both have times.
    put(Some(400_000), &third[..2000]);
    put(Some(399_100), &third[2000..]);
    // And a piece that belongs to nothing.
    put(None, &[0, 9, 1, 1]);
    let reader = read(&data, 0);
    let film = reader.film();
    assert_eq!((film.tracks()[0].kind, &film.tracks()[0].codec), (Kind::Text, b"mp4s"));
    let wanted =
        [(90_000, first), (200_000, third[..2000].to_vec()), (300_000, second), (400_000, third)];
    let wanted: Vec<_> = wanted.into_iter().map(|own| (own.0, Some(true), own.1)).collect();
    assert!(samples(film, &data, 0).eq(&wanted));
}
