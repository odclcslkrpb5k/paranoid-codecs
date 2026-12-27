//! IVF, written here: whole, cut off, and damaged, and given in pieces of every size.
#![expect(clippy::unwrap_used, reason = "a failure is a test failure")]

use paranoid_film::{Error, Film, Kind, LEAST_RANGE, Limits, Reader, Sample, Shown};
use proptest::prelude::*;

fn ivf(frames: &[(usize, u64)]) -> Vec<u8> {
    let mut bytes = b"DKIF\0\0\x20\0AV01\x00\x05\xd0\x02".to_vec();
    bytes.extend([24000u32, 1001, 120, 0].iter().flat_map(|v| v.to_le_bytes()));
    for (size, time) in frames {
        bytes.extend(u32::try_from(*size).unwrap().to_le_bytes());
        bytes.extend(time.to_le_bytes());
        bytes.extend(std::iter::repeat_n(0xAB, *size));
    }
    bytes
}

/// Reads it all, giving `more` bytes than were wanted each time, and checks what is asked for.
fn read(bytes: &[u8], more: usize, limits: Limits) -> (Reader, Result<(), Error>, usize) {
    let length = u64::try_from(bytes.len()).unwrap();
    let mut reader = Reader::new(length, limits);
    let mut times = 0;
    while let Some(wanted) = reader.wants() {
        assert!(wanted.start < wanted.end && wanted.end <= length, "{wanted:?}");
        let [from, to] = [wanted.start, wanted.end].map(|v| usize::try_from(v).unwrap());
        // (What is no longer IVF may be packets, which take more to be told.)
        let least = if bytes.starts_with(b"DKIF") { LEAST_RANGE } else { 2048 };
        assert!(to - from <= limits.range.max(least));
        times += 1;
        let result = reader.give(bytes.get(from..bytes.len().min(to + more)).unwrap());
        if result.is_err() {
            assert_eq!(reader.wants(), None);
            assert!(reader.film().is_whole());
            return (reader, result, times);
        }
    }
    (reader, Ok(()), times)
}

fn all(film: &Film) -> Vec<Sample> {
    (0..film.count(0)).map(|n| film.sample(0, n).unwrap()).collect()
}

#[test]
fn a_film_is_found_whatever_it_says_of_its_length() {
    // (The header says 120 frames.)
    let bytes = ivf(&[(100, 0), (0, 2), (7, 3)]);
    let (reader, result, times) = read(&bytes, 0, Limits::default());
    assert_eq!((result, times), (Ok(()), 3));
    let film = reader.film();
    let [track] = film.tracks() else { panic!("{:?}", film.tracks()) };
    assert_eq!((track.kind, track.codec), (Kind::Picture, *b"AV01"));
    assert_eq!((track.size, track.second), ((1280, 720), (24000, 1001)));
    let told: Vec<_> =
        all(film).iter().map(|s| (s.at, s.size, s.shown, s.until, s.begins)).collect();
    assert_eq!(
        told,
        [(44, 100, 0, Some(2), None), (156, 0, 2, Some(3), None), (168, 7, 3, None, None)]
    );
    let shown = [-1, 0, 1, 2, 3, i64::MAX].map(|time| film.at(0, time));
    let own = Shown::Sample;
    assert_eq!(shown, [Shown::Nothing, own(0), own(0), own(1), own(2), own(2)]);
    // Of a track that is not there, nothing.
    assert_eq!((film.count(1), film.sample(1, 0), film.at(1, 0)), (0, None, Shown::Nothing));
    // All given at once, all is read at once.
    let (at_once, _, times) = read(&bytes, bytes.len(), Limits::default());
    assert_eq!((all(at_once.film()), times), (all(film), 1));
}

#[test]
fn it_can_be_asked_before_it_is_whole() {
    let bytes = ivf(&[(100, 0), (100, 5), (100, 9)]);
    let mut reader = Reader::new(u64::try_from(bytes.len()).unwrap(), Limits::default());
    assert_eq!((reader.film().at(0, 0), reader.film().tracks().len()), (Shown::NotYet, 0));
    reader.give(&bytes[..64]).unwrap();
    // One is known, but not whether the next is shown at the same time.
    let film = reader.film();
    assert_eq!((film.count(0), film.at(0, 0), film.is_whole()), (1, Shown::NotYet, false));
    assert_eq!(film.container(), Some(paranoid_film::Container::Ivf));
    assert_eq!(film.at(1, 0), Shown::Nothing);
    assert_eq!(reader.wants(), Some(144..156));
    reader.give(&bytes[144..156]).unwrap();
    let film = reader.film();
    assert_eq!([4, 5].map(|time| film.at(0, time)), [Shown::Sample(0), Shown::NotYet]);
}

#[test]
fn a_film_cut_off_anywhere_keeps_what_is_whole() {
    let frames = [(30, 0), (0, 1), (50, 2)];
    let bytes = ivf(&frames);
    let ends = [74, 86, 148];
    assert_eq!(bytes.len(), 148);
    for cut in 0..bytes.len() {
        let (reader, result, _) = read(&bytes[..cut], 0, Limits::default());
        let whole = ends.iter().filter(|end| **end <= cut).count();
        assert_eq!(reader.film().count(0), whole, "cut at {cut}");
        let expected = match cut {
            0 | 32 | 74 | 86 => Ok(()),
            1..4 => Err(Error::Unknown),
            _ => Err(Error::Truncated),
        };
        assert_eq!(result, expected, "cut at {cut}");
        // Shorter than its caller believed: the end is found when there is nothing to read.
        let mut reader = Reader::new(148, Limits::default());
        let mut result = Ok(());
        while let Some(wanted) = reader.wants() {
            let [from, to] = [wanted.start, wanted.end].map(|v| usize::try_from(v).unwrap());
            result = reader.give(bytes[..cut].get(from..to.min(cut)).unwrap_or_default());
        }
        assert_eq!(result.is_ok(), cut >= 98, "cut at {cut}");
    }
}

#[test]
fn what_cannot_be_is_refused() {
    let good = ivf(&[(1, 0)]);
    let with = |at: usize, value: u8| {
        let mut bytes = good.clone();
        bytes[at] = value;
        read(&bytes, 0, Limits::default()).1
    };
    assert_eq!(with(3, b'G'), Err(Error::Unknown));
    let length = Error::Invalid("an IVF header that is not 32 bytes long");
    assert_eq!((with(6, 31), with(6, 33)), (Err(length), Err(length)));
    let still = Err(Error::Invalid("time that does not pass"));
    let mut bytes = good.clone();
    bytes[16..20].fill(0);
    assert_eq!(read(&bytes, 0, Limits::default()).1, still);
    bytes[16] = 1;
    bytes[20..24].fill(0);
    assert_eq!(read(&bytes, 0, Limits::default()).1, still);
    for error in [Error::Unknown, Error::Truncated, length, Error::TooLarge, Error::OutOfMemory] {
        assert_ne!(error.to_string(), "");
    }
}

#[test]
fn pieces_joined_are_one_film() {
    let times = |of: &[u64]| -> Vec<i64> {
        let frames: Vec<_> = of.iter().map(|time| (1, *time)).collect();
        all(read(&ivf(&frames), 0, Limits::default()).0.film())
            .iter()
            .map(|own| own.shown)
            .collect()
    };
    // Each begins at 0, and as long after the last frame as that was after the one before it.
    assert_eq!(times(&[0, 2, 4, 0, 2, 0, 2]), [0, 2, 4, 6, 8, 10, 12]);
    // Two at one time stay so, and say nothing of how long a frame is shown.
    assert_eq!(times(&[0, 3, 3, 0, 0, 1]), [0, 3, 3, 6, 6, 7]);
    assert_eq!(times(&[7, 0, 0]), [7, 8, 8]);
    // No time is past the last there is.
    assert_eq!(times(&[5, u64::MAX, 0, 1]), [5, i64::MAX, i64::MAX, i64::MAX]);
    let (reader, ..) = read(&ivf(&[(1, 5), (1, 5), (1, 6)]), 0, Limits::default());
    let until: Vec<_> = all(reader.film()).iter().map(|own| own.until).collect();
    assert_eq!(until, [Some(6), Some(6), None]);
    assert_eq!([4, 5].map(|time| reader.film().at(0, time)), [Shown::Nothing, Shown::Sample(1)]);
}

#[test]
fn the_index_is_no_larger_than_allowed() {
    let bytes = ivf(&vec![(0, 0); 1000]);
    for count in [0, 1, 255, 256, 257, 999, 1000] {
        let limits = Limits { index: count * 16 + 15, ..Limits::default() };
        let (reader, result, _) = read(&bytes, 1 << 10, limits);
        assert_eq!(reader.film().count(0), count);
        assert_eq!(result.is_ok(), count == 1000);
        if count < 1000 {
            assert_eq!(result, Err(Error::TooLarge));
        }
    }
}

proptest! {
    /// However much is given at once, the film is the same; and of any bytes there is an end.
    #[test]
    fn pieces_make_no_difference(
        frames in proptest::collection::vec((0usize..90, 0u64..50), 0..20),
        more in 0usize..300,
        damage in proptest::option::of((0usize..400, any::<u8>())),
        range in 0usize..200,
    ) {
        let mut bytes = ivf(&frames);
        if let Some((at, value)) = damage && let Some(slot) = bytes.get_mut(at) {
            *slot = value;
        }
        let (one, first, _) = read(&bytes, 0, Limits { range, ..Limits::default() });
        let (other, second, _) = read(&bytes, more, Limits::default());
        prop_assert_eq!(first, second);
        prop_assert_eq!(all(one.film()), all(other.film()));
        for own in all(one.film()) {
            prop_assert!(own.at + u64::from(own.size) <= u64::try_from(bytes.len()).unwrap());
        }
        if damage.is_none() {
            prop_assert_eq!(one.film().count(0), frames.len());
        }
    }
}
