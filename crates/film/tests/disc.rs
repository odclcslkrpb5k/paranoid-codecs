//! Sound of one bit a sample, in DSDIFF and DSF.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "a test: small made files, where a failure is a test failure"
)]

use paranoid_film::{Container, Error, Limits, Reader, Shown, Value};

/// Reads a file, given what is asked for and so many bytes more; and how often something was asked for.
fn read(data: &[u8], range: usize) -> (Reader, Result<(), Error>, usize) {
    let length = u64::try_from(data.len()).unwrap();
    let mut reader = Reader::new(length, Limits { range, ..Limits::default() });
    let mut count = 0;
    while let Some(own) = reader.wants() {
        count += 1;
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        if let Err(error) = reader.give(&data[own]) {
            return (reader, Err(error), count);
        }
    }
    (reader, Ok(()), count)
}

/// A chunk of DSDIFF.
fn chunk(name: [u8; 4], own: &[u8]) -> Vec<u8> {
    let size = u64::try_from(own.len()).unwrap();
    [&name[..], &size.to_be_bytes(), own, &vec![0; own.len() % 2]].concat()
}

/// A text that says how long it is.
fn text(own: &str) -> Vec<u8> {
    let own = own.as_bytes();
    [&u32::try_from(own.len()).unwrap().to_be_bytes()[..], own].concat()
}

/// A file of DSDIFF with this sound, of two channels, and these chunks after it.
fn disc(name: [u8; 4], sound: &[u8], after: &[Vec<u8>]) -> Vec<u8> {
    let about = [
        b"SND ".to_vec(),
        chunk(*b"FS  ", &2_822_400u32.to_be_bytes()),
        chunk(*b"CHNL", b"\0\x02SLFTSRGT"),
        chunk(*b"CMPR", &[&name[..], b"\x04some\0"].concat()),
    ];
    let mut all = [b"DSD ".to_vec(), chunk(*b"FVER", &[1, 5, 0, 0])].concat();
    all.extend(chunk(*b"PROP", &about.concat()));
    all.extend(chunk(name, sound));
    all.extend(after.concat());
    chunk(*b"FRM8", &all)
}

/// Packed frames of these sizes, as a chunk has them; and where in that they are.
fn frames(sizes: &[usize]) -> (Vec<u8>, Vec<usize>) {
    let count = u32::try_from(sizes.len()).unwrap().to_be_bytes();
    let mut all = chunk(*b"FRTE", &[&count[..], &[0, 75]].concat());
    let mut places = Vec::new();
    for size in sizes {
        places.push(all.len() + 12);
        all.extend(chunk(*b"DSTF", &vec![7; *size]));
        // (Sums may lie between.)
        all.extend(chunk(*b"DSTC", &[1, 2, 3, 4]));
    }
    (all, places)
}

#[test]
fn packed_frames_with_a_table_and_without() {
    let sizes: Vec<usize> = (0..500).map(|own| 1000 + own * 7 % 300).collect();
    let (sound, places) = frames(&sizes);
    // (The sound begins behind what is before it: that is told below once more.)
    let from = disc(*b"DST ", &sound, &[]).len() - sound.len();
    // With a table, that says where frames are, or where their heads are; with one that makes no sense; and without one.
    for (shift, is_quick) in [(Some(0), true), (Some(12), true), (Some(5), false), (None, false)] {
        let table: Vec<u8> = places
            .iter()
            .zip(&sizes)
            .flat_map(|(at, size)| {
                let at = u64::try_from(from + at - shift.unwrap_or(0)).unwrap().to_be_bytes();
                [&at[..], &u32::try_from(*size).unwrap().to_be_bytes()].concat()
            })
            .collect();
        let mut after = vec![chunk(*b"DIIN", &chunk(*b"DITI", &text("A name")))];
        if shift.is_some() {
            after.insert(0, chunk(*b"DSTI", &table));
        }
        let data = disc(*b"DST ", &sound, &after);
        for range in [0, 1 << 20] {
            let (reader, result, count) = read(&data, range);
            assert_eq!(result, Ok(()));
            assert!(range > 0 || (count < 20) == is_quick, "{shift:?}: {count}");
            let film = reader.film();
            let track = &film.tracks()[0];
            assert_eq!((film.container(), track.codec), (Some(Container::Dsdiff), *b"DST "));
            let sound = track.sound.unwrap();
            assert_eq!((sound.channels, sound.rate, sound.bits), (2, 352_800, 1));
            assert_eq!((film.count(0), track.ends), (500, Some(500 * 4704)));
            for (number, (at, size)) in places.iter().zip(&sizes).enumerate() {
                let own = film.sample(0, number).unwrap();
                let place = (usize::try_from(own.at).unwrap(), usize::try_from(own.size).unwrap());
                assert_eq!(place, (from + at, *size), "{number}");
                assert_eq!(own.shown, i64::try_from(number).unwrap() * 4704);
            }
            assert_eq!(film.at(0, 4704 * 3 + 5), Shown::Sample(3));
            assert_eq!(film.notes()[0].value, Value::Text("A name".to_owned()));
        }
        // Cut off: what is there is found, and it is said.
        let (reader, result, _) = read(&data[..from + places[7]], 0);
        assert_eq!((result, reader.film().count(0)), (Err(Error::Truncated), 7));
    }
}

#[test]
fn bits_as_they_are_and_what_is_told_of_them() {
    let sound: Vec<u8> = (0..20_001u32).map(|own| own.to_le_bytes()[0]).collect();
    let comment = |own: &str| {
        [&[7, 215, 1, 2, 3, 4, 0, 0, 0, 0][..], &text(own), &vec![0; own.len() % 2]].concat()
    };
    let after = [
        chunk(*b"COMT", &[&[0, 2][..], &comment("one"), &comment("another")].concat()),
        chunk(
            *b"DIIN",
            &[chunk(*b"DIAR", &text("Somebody")), chunk(*b"DITI", &text("Something"))].concat(),
        ),
    ];
    let data = disc(*b"DSD ", &sound, &after);
    for range in [0, 1 << 20] {
        let (reader, result, _) = read(&data, range);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        let track = &film.tracks()[0];
        // (A byte that is one channel's alone at the end is left away.)
        assert_eq!((track.codec, track.ends, film.is_packed()), (*b"DSD ", Some(10_000), false));
        let own = film.sample(0, 1).unwrap();
        assert_eq!((own.size, own.shown, own.until), (8192, 4096, Some(8192)));
        assert_eq!(data[usize::try_from(own.at).unwrap()], sound[8192]);
        let notes: Vec<_> =
            film.notes().iter().map(|own| (own.name.as_str(), own.value.clone())).collect();
        let wanted = [
            ("comment", "one"),
            ("comment", "another"),
            ("artist", "Somebody"),
            ("title", "Something"),
        ];
        assert_eq!(notes, wanted.map(|own| (own.0, Value::Text(own.1.to_owned()))));
    }
}

/// A file of DSF: so many channels, bits the other way round or not, and so many samples of a bit; its data, and a tag after it.
fn sony(channels: u32, bits: u32, count: u64, sound: &[u8]) -> Vec<u8> {
    let tag = b"ID3\x03\0\0\0\0\0\x12TIT2\0\0\0\x08\0\0\0A title".to_vec();
    let at = 28 + 52 + 12 + u64::try_from(sound.len()).unwrap();
    let mut all = b"DSD ".to_vec();
    for own in [28, at + u64::try_from(tag.len()).unwrap(), at] {
        all.extend(own.to_le_bytes());
    }
    all.extend(b"fmt ");
    all.extend(52u64.to_le_bytes());
    for own in [1, 0, channels, channels, 2_822_400, bits] {
        all.extend(own.to_le_bytes());
    }
    all.extend(count.to_le_bytes());
    for own in [4096u32, 0] {
        all.extend(own.to_le_bytes());
    }
    all.extend(b"data");
    all.extend((12 + u64::try_from(sound.len()).unwrap()).to_le_bytes());
    [&all[..], sound, &tag].concat()
}

#[test]
fn blocks_of_dsf_are_put_in_order() {
    for (channels, bits) in [(1usize, 1), (2, 1), (2, 8), (6, 1)] {
        let sound: Vec<u8> = (0..3 * channels * 4096)
            .map(|own| u8::try_from(own / 4096 * 11 + own % 47).unwrap())
            .collect();
        let count = 8 * (2 * 4096 + 9) - 3;
        let data = sony(u32::try_from(channels).unwrap(), bits, count, &sound);
        for range in [0, 1 << 20] {
            let (reader, result, _) = read(&data, range);
            assert_eq!(result, Ok(()));
            let film = reader.film();
            let track = &film.tracks()[0];
            assert_eq!((film.container(), track.codec), (Some(Container::Dsf), *b"DSD "));
            assert_eq!((film.count(0), track.ends), (3, Some(2 * 4096 + 9)));
            assert_eq!(film.notes()[0].value, Value::Text("A title".to_owned()));
            let own = film.sample(0, 1).unwrap();
            assert_eq!((own.at, own.shown), (92 + u64::from(own.size), 4096));
            let bytes =
                &data[usize::try_from(own.at).unwrap()..][..usize::try_from(own.size).unwrap()];
            let mut to = vec![1];
            film.unpack(0, 1, bytes, &mut to).unwrap();
            assert_eq!(to.len(), 1 + 4096 * channels);
            for (at, own) in to[1..].iter().enumerate() {
                let was = bytes[at % channels * 4096 + at / channels];
                assert_eq!(*own, if bits == 1 { was.reverse_bits() } else { was }, "{at}");
            }
        }
    }
    // What nobody has made: another number for the order of bits.
    assert!(read(&sony(2, 4, 100, &[0; 8192]), 0).1.is_err());
}
