//! Matroska and `WebM`, written here from a plain list of blocks, which what is read is compared with; and files that `FFmpeg` writes.
#![expect(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "a test: films written here and their comparison, where a failure is a test failure"
)]

use paranoid_film::{
    About, Colour, Container, Crop, Error, Fields, Film, Key, Kind, Limits, Reader, Sample, Shown,
    Value,
};
use proptest::prelude::*;
use std::process::Command;

fn wide(own: usize) -> u64 {
    u64::try_from(own).unwrap()
}

/// An element, whose length has as many bytes as it needs, or eight.
fn put(id: u32, inside: &[u8]) -> Vec<u8> {
    let mut all: Vec<u8> = id.to_be_bytes().into_iter().skip_while(|own| *own == 0).collect();
    let length = wide(inside.len());
    if length < 127 {
        all.push(0x80 | u8::try_from(length).unwrap());
    } else {
        all.extend((length | 1 << 56).to_be_bytes());
    }
    all.extend(inside);
    all
}

fn all(id: u32, parts: &[Vec<u8>]) -> Vec<u8> {
    put(id, &parts.concat())
}

fn number(id: u32, own: u64) -> Vec<u8> {
    let bytes: Vec<u8> = own.to_be_bytes().into_iter().skip_while(|own| *own == 0).collect();
    put(id, &bytes)
}

/// A block: its track, when it is shown, what it holds, and whether decoding can begin with it.
#[derive(Debug, Clone)]
struct Block {
    track: u8,
    shown: i64,
    begins: bool,
    /// The samples in it, by their lengths.
    sizes: Vec<usize>,
    /// How they are laced: 1 to 3.
    how: u8,
    /// In a group, with how long it is shown.
    long: Option<u64>,
}

fn block(track: u8, shown: i64, begins: bool, size: usize) -> Block {
    Block { track, shown, begins, sizes: vec![size], how: 0, long: None }
}

/// What a sample of this length and place in the film holds.
fn data(number: usize, size: usize) -> Vec<u8> {
    (0..size).map(|own| u8::try_from((own * 7 + number * 31) % 251).unwrap()).collect()
}

/// How a film is written.
#[derive(Debug, Clone, Copy)]
struct How {
    /// Lengths are not known, as in what is sent while it is made.
    is_live: bool,
    has_cues: bool,
    /// The time that all else is counted from, and what lies between clusters.
    apart: usize,
}

/// The parts of a film: tracks, and clusters with the time of each.
fn film(tracks: &[Vec<u8>], clusters: &[(i64, Vec<Block>)], how: How) -> Vec<u8> {
    let mut stored = put(0x1A45_DFA3, &put(0x4282, b"matroska"));
    let info =
        all(0x1549_A966, &[number(0x2A_D7B1, 1_000_000), put(0x4489, &5000f64.to_be_bytes())]);
    let mut film = [info, all(0x1654_AE6B, tracks)].concat();
    // The first thing in it says where the cues are, in as many bytes whatever it says.
    let seek = |at: usize| {
        let place = put(0x53AC, &wide(at).to_be_bytes());
        put(0x114D_9B74, &all(0x4DBB, &[put(0x53AB, &0x1C53_BB6B_u32.to_be_bytes()), place]))
    };
    let before = if how.has_cues { seek(0).len() } else { 0 };
    let mut cues = Vec::new();
    let mut count = 0;
    for (time, blocks) in clusters {
        let at = before + film.len();
        // (And something that nobody knows.)
        let mut parts = vec![number(0xE7, u64::try_from(*time).unwrap()), put(0xB2, &[0; 9])];
        for own in blocks {
            let mut head = vec![0x80 | own.track];
            head.extend(i16::try_from(own.shown - time).unwrap().to_be_bytes());
            head.push(own.how << 1 | if own.begins && own.long.is_none() { 0x80 } else { 0 });
            if own.how > 0 {
                head.push(u8::try_from(own.sizes.len() - 1).unwrap());
            }
            let last = own.sizes.len() - 1;
            match own.how {
                1 => {
                    for size in &own.sizes[..last] {
                        head.extend(vec![255; size / 255]);
                        head.push(u8::try_from(size % 255).unwrap());
                    }
                }
                3 => {
                    for (i, size) in own.sizes[..last].iter().enumerate() {
                        // (All in three bytes; the first as it is, the others by how far they are from the one before.)
                        let value =
                            if i == 0 { *size } else { size + (1 << 20) - 1 - own.sizes[i - 1] };
                        head.extend(&(u32::try_from(value).unwrap() | 1 << 21).to_be_bytes()[1..]);
                    }
                }
                _ => {}
            }
            for size in &own.sizes {
                head.extend(data(count, *size));
                count += 1;
            }
            parts.push(match own.long {
                None => put(0xA3, &head),
                Some(long) => {
                    let of = if own.begins { Vec::new() } else { put(0xFB, &[0xFF]) };
                    all(0xA0, &[put(0xA1, &head), number(0x9B, long), of])
                }
            });
            if own.begins && own.track == 1 {
                let place = all(0xB7, &[number(0xF7, 1), number(0xF1, wide(at))]);
                cues.push(all(0xBB, &[number(0xB3, u64::try_from(own.shown).unwrap()), place]));
            }
        }
        let inside = parts.concat();
        if how.is_live {
            film.extend(0x1F43_B675_u32.to_be_bytes());
            film.push(0xFF);
            film.extend(inside);
        } else {
            film.extend(put(0x1F43_B675, &inside));
        }
        film.extend(put(0xEC, &vec![0; how.apart]));
    }
    if how.has_cues {
        film = [seek(before + film.len()), film, all(0x1C53_BB6B, &cues)].concat();
    }
    stored.extend(0x1853_8067_u32.to_be_bytes());
    if how.is_live {
        stored.push(0xFF);
    } else {
        stored.extend((wide(film.len()) | 1 << 56).to_be_bytes());
    }
    stored.extend(film);
    stored
}

fn track(id: u64, kind: u64, codec: &str, more: &[Vec<u8>]) -> Vec<u8> {
    let own = [number(0xD7, id), number(0x83, kind), put(0x86, codec.as_bytes()), more.concat()];
    all(0xAE, &own)
}

/// Reads what is wanted, and counts it.
fn go(reader: &mut Reader, stored: &[u8]) -> (usize, Result<(), Error>) {
    let mut asked = 0;
    while let Some(own) = reader.wants() {
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        assert!(!own.is_empty() && own.end <= stored.len());
        asked += 1;
        assert!(asked < 4 * stored.len() + 100, "it does not end");
        if let Err(why) = reader.give(&stored[own]) {
            return (asked, Err(why));
        }
    }
    (asked, Ok(()))
}

fn read(stored: &[u8], range: usize) -> (Reader, Result<(), Error>) {
    let mut reader = Reader::new(wide(stored.len()), Limits { range, ..Limits::default() });
    let (_, result) = go(&mut reader, stored);
    (reader, result)
}

fn bytes(film: &Film, stored: &[u8], track: usize, own: usize) -> Vec<u8> {
    let sample = film.sample(track, own).unwrap();
    let from = usize::try_from(sample.at).unwrap();
    let mut to = Vec::new();
    let size = usize::try_from(sample.size).unwrap();
    film.unpack(track, own, &stored[from..from + size], &mut to).unwrap();
    to
}

fn samples(film: &Film, track: usize) -> Vec<Sample> {
    (0..film.count(track)).map(|own| film.sample(track, own).unwrap()).collect()
}

/// Pictures in groups of `long` with some shown before the one that is stored before them, and sound; `each` in a cluster.
fn made(groups: usize, long: usize, each: usize, size: usize) -> Vec<(i64, Vec<Block>)> {
    let mut clusters: Vec<(i64, Vec<Block>)> = Vec::new();
    for number in 0..groups * long {
        let place = number % long;
        // I0 P3 B1 B2 P6 B4 B5...
        let shown = match (place, place % 3) {
            (0, _) => number,
            (_, 1) if place + 2 < long => number + 2,
            (_, 2) if place + 1 < long => number - 1,
            (_, 0) => number - 1,
            _ => number,
        };
        let time = i64::try_from(shown).unwrap() * 40;
        if number % each == 0 {
            clusters.push((i64::try_from(number).unwrap() * 40, Vec::new()));
        }
        let blocks = &mut clusters.last_mut().unwrap().1;
        blocks.push(block(1, time, place == 0, size + number % 50));
        blocks.push(block(2, i64::try_from(number).unwrap() * 40 + 5, true, 11));
    }
    clusters
}

fn tracks() -> [Vec<u8>; 2] {
    [
        track(1, 1, "V_MPEG4/ISO/AVC", &[put(0x63A2, b"config")]),
        track(2, 2, "A_AC3", &[all(0xE1, &[put(0xB5, &48000f32.to_be_bytes()), number(0x9F, 2)])]),
    ]
}

/// The way from each time to what is shown then is the same as in the whole index, and not all of the film is read for it.
fn finds_all(stored: &[u8], reader: &Reader, step: usize) -> u64 {
    let film = reader.film();
    let mut read = 0;
    for track in 0..2 {
        let last = samples(film, track).iter().map(|own| own.shown).max().unwrap();
        for time in (-30..last + 90).step_by(step) {
            let mut near = reader.near(track, time).unwrap();
            assert_eq!(near.film().tracks(), film.tracks());
            while near.film().at(track, time) == Shown::NotYet {
                let own = near.wants().unwrap();
                read += own.end - own.start;
                let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
                near.give(&stored[own]).unwrap();
            }
            match (film.at(track, time), near.film().at(track, time)) {
                (Shown::Sample(whole), Shown::Sample(own)) => {
                    let (whole, own) = (
                        film.sample(track, whole).unwrap(),
                        near.film().sample(track, own).unwrap(),
                    );
                    assert_eq!(
                        (whole.at, whole.size, whole.shown),
                        (own.at, own.size, own.shown),
                        "{track} {time}"
                    );
                    // (Of sound, a picture may not have come yet.)
                    let first = near.film().sample(0, 0);
                    assert!(first.is_none_or(|own| own.begins == Some(true)));
                }
                (whole, own) => assert_eq!(whole, own, "{track} {time}"),
            }
        }
    }
    read
}

#[test]
fn a_time_is_found_before_all_is_read() {
    let how = How { is_live: false, has_cues: true, apart: 0 };
    // (Clusters of ten pictures, so that groups of 24 begin in the midst of some.)
    let clusters = made(12, 24, 10, 20_000);
    for (is_live, has_cues) in [(false, true), (false, false), (true, false), (true, true)] {
        let stored = film(&tracks(), &clusters, How { is_live, has_cues, ..how });
        let (reader, result) = read(&stored, 1 << 20);
        assert_eq!(result, Ok(()));
        assert_eq!((reader.film().count(0), reader.film().count(1)), (288, 288));
        let most = finds_all(&stored, &reader, 170) / 140;
        assert!(most < wide(stored.len()) / 8, "{is_live} {has_cues}: {most} of {}", stored.len());
    }
    // From the first pictures on it can be asked for, with what is known by then.
    let stored = film(&tracks(), &clusters, how);
    let mut reader = Reader::new(wide(stored.len()), Limits::default());
    while reader.film().at(0, 0) == Shown::NotYet {
        let own = reader.wants().unwrap();
        assert!(own.end < wide(stored.len()) / 4, "{own:?}");
        let own = usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap();
        reader.give(&stored[own]).unwrap();
    }
    let mut near = reader.near(0, 10_000).unwrap();
    assert_eq!(go(&mut near, &stored).1, Ok(()));
    let own = near.film().at(0, 10_000);
    let Shown::Sample(own) = own else { panic!("{own:?}") };
    assert_eq!(near.film().sample(0, own).unwrap().shown, 10_000);
    // (A kind of film that is looked up has no need for this.)
    assert!(Reader::new(100, Limits::default()).near(0, 0).is_none());
}

#[test]
fn cues_that_are_wrong_only_take_longer() {
    let clusters = made(6, 12, 10, 3000);
    let how = How { is_live: false, has_cues: true, apart: 3 };
    let stored = film(&tracks(), &clusters, how);
    let find = |own: &[u8]| {
        (0..stored.len()).filter(|at| stored[*at..].starts_with(own)).collect::<Vec<_>>()
    };
    let cues = *find(&[0x1C, 0x53, 0xBB, 0x6B]).last().unwrap();
    let mut wrong = Vec::new();
    // Each says another cluster, in the middle of nowhere; or they are no cues at all; or they lie past the end.
    for add in [1, 7, 200] {
        let mut own = stored.clone();
        for at in cues..own.len() - 2 {
            if own[at] == 0xF1 && own[at + 1] == 0x83 {
                own[at + 3] = own[at + 3].wrapping_add(add);
            }
        }
        wrong.push(own);
    }
    let mut own = stored.clone();
    own[cues + 1] ^= 1;
    wrong.push(own);
    let mut own = stored.clone();
    let place = find(&[0x53, 0xAC])[0] + 3;
    own[place] = 0x70;
    wrong.push(own);
    for own in &wrong {
        assert_ne!(*own, stored);
        let (reader, _) = read(own, 1 << 20);
        assert_eq!(reader.film().count(0), 72);
        finds_all(own, &reader, 130);
    }
}

#[test]
fn a_film_is_found_again_after_what_is_damaged() {
    let clusters = made(6, 12, 12, 500);
    let how = How { is_live: false, has_cues: false, apart: 0 };
    let stored = film(&tracks(), &clusters, how);
    let (whole, _) = read(&stored, 4096);
    let all = samples(whole.film(), 0);
    let at = usize::try_from(all[30].at).unwrap();
    // A block that says it is longer than all: what is left of its cluster is lost, and no more.
    let mut own = stored.clone();
    own[at - 12..at + 400].fill(0);
    for range in [64, 1000, 1 << 20] {
        let (reader, result) = read(&own, range);
        assert_eq!(result, Ok(()));
        let found = samples(reader.film(), 0);
        assert_eq!(found.len(), 72 - 6);
        assert!(
            found
                .iter()
                .all(|own| all.iter().any(|all| (all.at, all.shown) == (own.at, own.shown)))
        );
    }
    // One that is cut off has what is there.
    for part in 1..20 {
        let cut = &stored[..stored.len() * part / 20];
        let (reader, result) = read(cut, 4096);
        assert_eq!(result, Err(Error::Truncated));
        let there =
            all.iter().filter(|own| own.at + u64::from(own.size) <= wide(cut.len())).count();
        assert_eq!(reader.film().count(0), there, "{part}");
        assert!(reader.film().is_whole());
    }
    // So has one whose tracks are cut off, which is none.
    let name = stored.windows(5).position(|own| own == b"A_AC3").unwrap();
    let (reader, result) = read(&stored[..name], 64);
    assert_eq!((result.is_err(), reader.film().tracks().len()), (true, 0));
    // While it is made its lengths are not known, and it ends where it ends.
    let live = film(&tracks(), &clusters, How { is_live: true, ..how });
    let (reader, result) = read(&live, 4096);
    assert_eq!((result, reader.film().count(0)), (Ok(()), 72));
}

#[test]
fn what_is_said_of_tracks_is_told() {
    let screen = all(
        0xE0,
        &[
            number(0xB0, 720),
            number(0xBA, 576),
            number(0x9D, 6),
            number(0x54BB, 2),
            number(0x54AA, 6),
            number(0x54B0, 1024),
            number(0x54BA, 568),
            all(
                0x55B0,
                &[number(0x55B1, 9), number(0x55B9, 1), number(0x55BA, 16), number(0x55BB, 9)],
            ),
            put(0x7670, &put(0x7675, &(-90f64).to_be_bytes())),
        ],
    );
    let stripped = |algorithm: u64| {
        let how = all(0x5034, &[number(0x4254, algorithm), put(0x4255, b"\x0B\x77")]);
        put(0x6D80, &put(0x6240, &how))
    };
    let named = |own: &[u8]| put(0x22_B59C, own);
    let wave = |tag: u16, bits: u16| {
        let rate = 48_000u32.to_le_bytes();
        let own = [
            &tag.to_le_bytes()[..],
            &[2, 0],
            &rate,
            &[0; 6],
            &bits.to_le_bytes(),
            &[2, 0, 0x12, 0x10],
        ];
        put(0x63A2, &own.concat())
    };
    let tracks = [
        track(
            1,
            1,
            "V_MPEGH/ISO/HEVC",
            &[screen, put(0x63A2, b"hv"), named(b"ger"), number(0x88, 0)],
        ),
        track(2, 2, "A_AC3", &[stripped(3)]),
        track(3, 2, "A_AC3", &[stripped(0)]),
        track(4, 2, "A_PCM/INT/BIG", &[put(0xE1, &number(0x6264, 24))]),
        track(5, 2, "A_MS/ACM", &[wave(0xFF, 16)]),
        track(6, 2, "A_MS/ACM", &[wave(1, 16)]),
        track(7, 0x11, "S_TEXT/UTF8", &[number(0x55AA, 1)]),
        track(8, 2, "A_OPUS", &[number(0x56AA, 6_500_000), put(0x63A2, b"OpusHead")]),
        track(
            9,
            1,
            "V_MS/VFW/FOURCC",
            &[put(0x63A2, &[&[0; 16][..], b"XVID", &[0; 20], b"more"].concat())],
        ),
        track(300, 9, "X_WHAT", &[]),
    ];
    let blocks = vec![block(2, 1000, true, 9), block(8, 1000, true, 5), block(3, 1000, true, 5)];
    let how = How { is_live: false, has_cues: false, apart: 0 };
    let stored = film(&tracks, &[(1000, blocks)], how);
    let (reader, result) = read(&stored, 4096);
    assert_eq!(result, Ok(()));
    let film = reader.film();
    let all = film.tracks();
    assert_eq!((all.len(), film.skipped()), (9, 1));
    let own = &all[0];
    assert_eq!(
        (own.kind, &own.codec, own.size, own.second),
        (Kind::Picture, b"hvc1", (720, 576), (1000, 1))
    );
    assert_eq!(own.crop, Some(Crop { x: 0, y: 2, width: 720, height: 568 }));
    // (1024 by 568 of what is 720 by 568.)
    assert_eq!((own.pixel, own.turn, own.long), ((64, 45), 1, Some(5000)));
    let fields = Fields { is_upper_stored_first: false, is_upper_shown_first: false };
    assert_eq!(own.fields, Some(fields));
    let Colour { primaries, transfer, matrix, is_full, .. } = own.colour.unwrap();
    assert_eq!((primaries, transfer, matrix, is_full), (9, 16, 9, Some(false)));
    assert_eq!(
        (own.language, own.is_default, own.setup(*b"hvcC")),
        (Some(*b"ger"), false, Some(&b"hv"[..]))
    );
    assert_eq!((all[1].language, all[1].is_default, all[1].colour), (None, true, None));
    assert_eq!((&all[2].codec, all[2].setup(*b"pcmC")), (b"ipcm", Some(&[0, 0, 0, 0, 0, 24][..])));
    assert_eq!((&all[3].codec, all[3].setup(*b"esds")), (b"mp4a", Some(&[0x12, 0x10][..])));
    assert_eq!((&all[4].codec, all[4].setup(*b"pcmC")), (b"ipcm", Some(&[0, 0, 0, 0, 1, 16][..])));
    assert_eq!((all[5].kind, &all[5].codec), (Kind::Text, b"utf8"));
    assert!(all.iter().map(|own| own.is_forced).eq((0..9).map(|at| at == 5)));
    assert_eq!((&all[6].codec, all[6].setup(*b"dOps")), (b"Opus", Some(&b"OpusHead"[..])));
    assert_eq!((&all[7].codec, all[7].setup(*b"esds")), (b"mp4v", Some(&b"more"[..])));
    assert_eq!((all[8].kind, &all[8].codec, all[8].id), (Kind::Other, b"????", 300));
    assert_eq!(all[8].setup(*b"name"), Some(&b"X_WHAT"[..]));
    // What was taken off each sample is there again; and what is said to come before the sound is taken off its time.
    assert!(film.is_packed());
    assert_eq!(bytes(film, &stored, 1, 0), [b"\x0B\x77", &data(0, 9)[..]].concat());
    assert_eq!((film.count(1), film.count(2)), (1, 0));
    assert_eq!(
        (film.sample(6, 0).unwrap().shown, all[6].before, all[6].after),
        (1000 - 7, 6_500_000, 0)
    );
}

#[test]
fn a_lace_may_begin_with_more_than_is_given_at_once() {
    // (Of 100 samples of 2,550 bytes each the lengths take 11 bytes each.)
    let lace = Block { sizes: vec![2550; 100], how: 1, ..block(2, 0, true, 1) };
    let how = How { is_live: false, has_cues: false, apart: 0 };
    let stored = film(&tracks(), &[(0, vec![lace, block(1, 0, true, 50)])], how);
    for range in [64, 100, 1000, 5000, 1 << 20] {
        let (reader, result) = read(&stored, range);
        assert_eq!(result, Ok(()));
        assert_eq!((reader.film().count(0), reader.film().count(1)), (1, 100), "{range}");
        assert_eq!(bytes(reader.film(), &stored, 1, 99), data(99, 2550));
    }
}

#[test]
fn an_index_is_within_its_limits() {
    let stored =
        film(&tracks(), &made(20, 12, 12, 10), How { is_live: false, has_cues: true, apart: 0 });
    let mut most = 0;
    for index in (0..14_000).step_by(500) {
        let mut reader = Reader::new(wide(stored.len()), Limits { index, ..Limits::default() });
        let (_, result) = go(&mut reader, &stored);
        let count = reader.film().count(0) + reader.film().count(1);
        assert!(count * 16 <= index && count >= most, "{index}: {count}");
        assert_eq!(result.is_ok(), count == 480, "{index}: {result:?}");
        assert!(result.is_ok() || result == Err(Error::TooLarge));
        most = count;
    }
    assert_eq!(most, 480);
}

fn blocks() -> impl Strategy<Value = Vec<(i64, Vec<Block>)>> {
    let sizes = prop::collection::vec(1usize..600, 1..9);
    let one = (1u8..3, 0i64..100, any::<bool>(), sizes, 0u8..4, prop::option::of(1u64..90));
    let one = one.prop_map(|(track, after, begins, mut sizes, how, long)| {
        match how {
            0 => sizes.truncate(1),
            2 => {
                let first = sizes[0];
                sizes.fill(first);
            }
            _ => {}
        }
        Block { track, shown: after, begins, sizes, how, long }
    });
    prop::collection::vec(prop::collection::vec(one, 0..9), 1..6).prop_map(|own| {
        let mut own: Vec<_> = (0..).map(|own| own * 100).zip(own).collect();
        for (time, blocks) in &mut own {
            for own in blocks {
                own.shown += *time;
            }
        }
        own
    })
}

proptest! {
    #[test]
    fn samples_are_where_they_were_put(
        clusters in blocks(),
        (is_live, has_cues, apart) in (any::<bool>(), any::<bool>(), 0usize..300),
        range in prop_oneof![Just(64usize), 64usize..5000, Just(1 << 20)],
    ) {
        let stored = film(&tracks(), &clusters, How { is_live, has_cues, apart });
        let (reader, result) = read(&stored, range);
        prop_assert_eq!(result, Ok(()));
        let film = reader.film();
        let mut found = [0usize; 2];
        let mut count = 0;
        for own in clusters.iter().flat_map(|own| &own.1) {
            let track = usize::from(own.track) - 1;
            for (i, size) in own.sizes.iter().enumerate() {
                let sample = film.sample(track, found[track]).unwrap();
                prop_assert_eq!(usize::try_from(sample.size).unwrap(), *size);
                prop_assert_eq!(bytes(film, &stored, track, found[track]), data(count, *size));
                if i == 0 {
                    prop_assert_eq!(sample.shown, own.shown);
                }
                if let Some(long) = own.long {
                    let far = i64::try_from(long * wide(i)).unwrap();
                    let wanted = own.shown * 1000 + far * 1000 / i64::try_from(own.sizes.len()).unwrap();
                    prop_assert!((sample.shown * 1000 - wanted).abs() <= 1000);
                }
                prop_assert_eq!(sample.begins, Some(own.begins || track == 1));
                found[track] += 1;
                count += 1;
            }
        }
        prop_assert_eq!([film.count(0), film.count(1)], found);
        let (other, _) = read(&stored, 1 << 20);
        prop_assert_eq!([samples(film, 0), samples(film, 1)], [samples(other.film(), 0), samples(other.film(), 1)]);
    }

    #[test]
    fn whatever_is_in_a_file_it_ends(
        clusters in blocks(),
        bad in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..12),
        (range, time) in (64usize..3000, -100i64..700),
    ) {
        let mut stored = film(&tracks(), &clusters, How { is_live: false, has_cues: true, apart: 9 });
        for (at, with) in bad {
            let at = at.index(stored.len());
            stored[at] = with;
        }
        let (reader, _) = read(&stored, range);
        let film = reader.film();
        for track in 0..film.tracks().len() {
            for own in samples(film, track) {
                prop_assert!(own.at + u64::from(own.size) <= wide(stored.len()));
            }
            let _shown = film.at(track, time);
            if let Some(mut near) = reader.near(track, time) {
                let _result = go(&mut near, &stored);
                prop_assert!(near.film().is_whole() && near.film().at(track, time) != Shown::NotYet);
            }
        }
    }
}

/// The lines that `ffprobe` has of a track's packets.
fn probe(path: &std::path::Path, stream: &str) -> Vec<(i64, u32, u64, bool)> {
    let entries = "packet=pts,size,pos,flags";
    let own = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            stream,
            "-show_entries",
            entries,
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    assert!(own.status.success());
    let text = String::from_utf8(own.stdout).unwrap();
    let line = |own: &str| {
        let mut own = own.split(',');
        let mut next = || own.next().unwrap();
        (
            next().parse().unwrap(),
            next().parse().unwrap(),
            next().parse().unwrap(),
            next().starts_with('K'),
        )
    };
    text.lines().map(line).collect()
}

#[test]
fn films_that_ffmpeg_writes() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    for (name, codecs, wanted) in [
        ("a.mkv", "-c:v libx264 -bf 3 -g 20 -c:a aac", [b"avc1", b"mp4a"]),
        (
            "b.webm",
            "-c:v libvpx-vp9 -deadline realtime -cpu-used 8 -g 20 -c:a libopus",
            [b"vp09", b"Opus"],
        ),
        ("c.mkv", "-c:v mpeg2video -bf 2 -c:a flac", [b"mpg2", b"fLaC"]),
        (
            "d.mkv",
            "-c:v libx265 -x265-params log-level=none:keyint=20 -c:a libvorbis",
            [b"hvc1", b"vorb"],
        ),
        ("e.mkv", "-c:v mpeg4 -bf 2 -c:a pcm_s24le -cluster_time_limit 300", [b"mp4v", b"ipcm"]),
        ("f.webm", "-c:v libvpx -deadline realtime -c:a libvorbis -live 1", [b"vp08", b"vorb"]),
    ] {
        let path = folder.join(format!("{}-{name}", std::process::id()));
        let input = "-v error -f lavfi -i testsrc2=size=160x90:rate=25:duration=4 -f lavfi -i sine=frequency=300:duration=4";
        let mut command = Command::new("ffmpeg");
        command.args(input.split(' ')).args(codecs.split(' ')).arg("-y").arg(&path);
        assert!(command.status().unwrap().success(), "{name}");
        let stored = std::fs::read(&path).unwrap();
        let (reader, result) = read(&stored, 5000);
        assert_eq!(result, Ok(()), "{name}");
        let film = reader.film();
        assert_eq!(
            film.tracks().iter().map(|own| &own.codec).collect::<Vec<_>>(),
            wanted,
            "{name}"
        );
        assert_eq!(film.tracks()[0].size, (160, 90));
        assert_eq!(
            film.tracks()[1].sound.unwrap().rate,
            if name == "b.webm" { 48_000 } else { 44_100 }
        );
        for (track, stream) in ["v:0", "a:0"].into_iter().enumerate() {
            let theirs = probe(&path, stream);
            let ours = samples(film, track);
            assert_eq!(ours.len(), theirs.len(), "{name} {stream}");
            for (own, theirs) in ours.iter().zip(theirs) {
                let (shown, size, at, begins) = theirs;
                assert_eq!(
                    (own.shown, own.size, own.begins),
                    (shown, size, Some(begins)),
                    "{name} {stream}"
                );
                // (Theirs is where the block begins.)
                assert!(own.at > at && own.at < at + 24, "{name} {stream}: {} {at}", own.at);
            }
        }
        if name == "b.webm" {
            // (The encoder's delay of 312 at 48,000 a second; and 4 seconds are a whole number of its packets, of 960, but for that.)
            let sound = &film.tracks()[1];
            assert_eq!((sound.before, sound.after), (6_500_000, 13_500_000));
        }
        finds_all(&stored, &reader, 210);
        std::fs::remove_file(&path).unwrap();
    }
}

/// A tag: its name, its text, and what lies in it.
fn tag(name: &str, text: &str, more: &[Vec<u8>]) -> Vec<u8> {
    let own = [put(0x45A3, name.as_bytes()), put(0x447A, b"eng"), put(0x4487, text.as_bytes())];
    put(0x67C8, &[own.concat(), more.concat()].concat())
}

#[test]
fn a_film_says_what_it_says() {
    let sound = |id, kind, name: &str| {
        track(id, kind, "A_OPUS", &[number(0x73C5, 1000 + id), put(0x536E, name.as_bytes())])
    };
    let level = |own| number(0x68CA, own);
    let tags = |parts: &[Vec<u8>]| {
        all(0x1254_C367, &parts.iter().map(|own| put(0x7373, own)).collect::<Vec<_>>())
    };
    let early = tags(&[
        [all(0x63C0, &[level(30), number(0x63C5, 1002)]), tag("BPS", "64000", &[])].concat(),
        [all(0x63C0, &[level(60)]), tag("PART_NUMBER", "2", &[])].concat(),
    ]);
    let actor = tag("ACTOR", "Zoë", &[tag("CHARACTER", "The Bear", &[])]);
    let binary = all(0x67C8, &[put(0x45A3, b"BLOB"), put(0x4485, b"0123456")]);
    let late = tags(&[
        [actor, tag("LOCATION", "-10.5+020.25/", &[]), binary].concat(),
        [all(0x63C0, &[number(0x63C4, 7)]), tag("TITLE", "Chapter", &[])].concat(),
        [all(0x63C0, &[number(0x63C5, 9)]), tag("TITLE", "Nobody's", &[])].concat(),
    ]);
    let attached = |name: &str, kind: &str, own: &[u8]| {
        // (What it holds comes first, as it may.)
        all(0x61A7, &[put(0x465C, own), put(0x466E, name.as_bytes()), put(0x4660, kind.as_bytes())])
    };
    let files = all(
        0x1941_A469,
        &[
            attached("cover.jpg", "image/jpeg", b"JPEGJPEG"),
            attached("a.ttf", "font/ttf", &[7; 9000]),
        ],
    );
    let info = all(
        0x1549_A966,
        &[
            number(0x2A_D7B1, 1_000_000),
            put(0x7BA9, "Märchen".as_bytes()),
            put(0x4D80, b"by hand\0"),
            put(0x5741, b"a test"),
            put(0x4461, &(-1_500_000_000_i64).to_be_bytes()),
        ],
    );
    let both = all(0x1654_AE6B, &[sound(1, 2, "German"), sound(2, 2, "Comment")]);
    let block = put(0xA3, &[0x81, 0, 0, 0x80, 1, 2, 3]);
    let cluster = all(0x1F43_B675, &[number(0xE7, 0), block]);
    for (kind, container) in [("matroska", Container::Matroska), ("webm", Container::WebM)] {
        let inside = [&info[..], &early, &both, &files, &cluster, &late].concat();
        let head = put(0x1A45_DFA3, &put(0x4282, kind.as_bytes()));
        let stored = [head, put(0x1853_8067, &inside)].concat();
        let at = |own: &[u8]| wide(stored.windows(own.len()).position(|all| all == own).unwrap());
        for range in [64, 100, 5000, 1 << 20] {
            let (reader, ended) = read(&stored, range);
            ended.unwrap();
            let film = reader.film();
            assert_eq!(film.container(), Some(container));
            let text = |own: &str| Value::Text(own.into());
            let (whole, eng) = (About::Film, Some(*b"eng"));
            let time = Value::Time { seconds: 978_307_198, nanoseconds: 500_000_000 };
            let place = Value::Place { latitude: -10.5, longitude: 20.25, altitude: None };
            let font = Value::File { kind: "font/ttf".into(), at: at(&[7; 9]), size: 9000 };
            let cover = Value::File { kind: "image/jpeg".into(), at: at(b"JPEG"), size: 8 };
            let wanted = [
                (whole, Key::Title, "Title", text("Märchen"), None, None),
                (whole, Key::Software, "MuxingApp", text("by hand"), None, None),
                (whole, Key::Software, "WritingApp", text("a test"), None, None),
                (whole, Key::Created, "DateUTC", time, None, None),
                (whole, Key::Cover, "cover.jpg", cover, None, None),
                (whole, Key::Attachment, "a.ttf", font, None, None),
                (About::Track(0), Key::Title, "TrackName", text("German"), None, None),
                (About::Track(1), Key::Title, "TrackName", text("Comment"), None, None),
                (About::Track(1), Key::Other, "BPS", text("64000"), eng, Some(30)),
                (whole, Key::Number, "PART_NUMBER", text("2"), eng, Some(60)),
                (whole, Key::Actor, "ACTOR", text("Zoë"), eng, Some(50)),
                (whole, Key::Other, "ACTOR/CHARACTER", text("The Bear"), eng, Some(50)),
                (whole, Key::Location, "LOCATION", place, eng, Some(50)),
                (
                    whole,
                    Key::Other,
                    "BLOB",
                    Value::Data { at: at(b"0123456"), size: 7 },
                    None,
                    Some(50),
                ),
                (About::Other, Key::Title, "TITLE", text("Chapter"), eng, Some(50)),
                (About::Other, Key::Title, "TITLE", text("Nobody's"), eng, Some(50)),
            ];
            for (own, wanted) in film.notes().iter().zip(&wanted) {
                let value = own.value.clone();
                let own = (own.about, own.key, own.name.as_str(), value, own.language, own.level);
                assert_eq!(&own, wanted);
            }
            assert_eq!((film.notes().len(), film.notes_left_out()), (wanted.len(), 0));
            // What is read from its middle says nothing twice.
            let mut near = reader.near(0, 0).unwrap();
            go(&mut near, &stored).1.unwrap();
            assert_eq!(near.film().container(), Some(container));
            assert_eq!(near.film().notes(), []);
        }
    }
}

/// Text is shown as long as is said of it, whatever comes next, and `mkvmerge` stores it as streams of zlib.
#[test]
fn text_is_unpacked_and_ends_when_it_says() {
    let small = all(0x5034, &[number(0x4254, 0)]);
    let tracks = [track(1, 0x11, "S_TEXT/UTF8", &[put(0x6D80, &put(0x6240, &small))])];
    // (One stored block; and the sum of what is in it.)
    let text = b"Hello there";
    let (one, two) = text.iter().fold((1u32, 0u32), |own, byte| {
        let one = own.0 + u32::from(*byte);
        (one, own.1 + one)
    });
    let sum = (two << 16 | one).to_be_bytes();
    let stream = [&[0x78, 0x01, 0x01, 11, 0, !11, !0][..], text, &sum].concat();
    let own = |shown, long| Block { long: Some(long), ..block(1, shown, true, stream.len()) };
    let how = How { is_live: false, has_cues: false, apart: 0 };
    let mut stored =
        film(&tracks, &[(1000, vec![own(1000, 500), own(2000, 3000), own(2500, 100)])], how);
    let old = data(1, stream.len());
    let at = stored.windows(old.len()).position(|own| *own == old).unwrap();
    stored[at..at + stream.len()].copy_from_slice(&stream);
    let (reader, result) = read(&stored, 4096);
    assert_eq!(result, Ok(()));
    let film = reader.film();
    assert!(film.is_packed() && film.skipped() == 0);
    let times: Vec<_> = samples(film, 0).iter().map(|own| (own.shown, own.until)).collect();
    assert_eq!(times, [(1000, Some(1500)), (2000, Some(5000)), (2500, Some(2600))]);
    assert_eq!(bytes(film, &stored, 0, 1), text);
    // What is no such stream is nothing, and one that is cut off says so.
    let cut = &stored[at..at + stream.len() - 1];
    assert_eq!(film.unpack(0, 1, cut, &mut Vec::new()), Err(Error::Truncated));
}

/// A text that began long before the time that is gone to, and is still shown, is found: by its own cue, by those of pictures, or without any.
#[test]
fn a_text_that_is_still_shown_is_found() {
    let tracks = [track(1, 1, "V_VP9", &[]), track(2, 0x11, "S_TEXT/UTF8", &[])];
    let mut clusters: Vec<(i64, Vec<Block>)> = (0..60i64)
        .map(|own| {
            (
                own * 1000,
                (0..4).map(|at| block(1, own * 1000 + at * 250, at == 0, 30_000)).collect(),
            )
        })
        .collect();
    let text = |shown, long| Block { long: Some(long), ..block(2, shown, true, 40) };
    clusters[3].1.push(text(3500, 1000));
    clusters[10].1.push(text(10_500, 40_000));
    for has_cues in [true, false] {
        let stored = film(&tracks, &clusters, How { is_live: false, has_cues, apart: 0 });
        let (whole, _) = read(&stored, 1 << 16);
        let mut early =
            Reader::new(wide(stored.len()), Limits { range: 1 << 16, ..Limits::default() });
        for _ in 0..8 {
            let own = early.wants().unwrap();
            early
                .give(
                    &stored[usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap()],
                )
                .unwrap();
        }
        for (time, shown) in [(40_000, 10_500), (9000, 3500), (55_000, 10_500)] {
            let mut near = early.near(1, time).unwrap();
            let mut count = 0;
            while near.film().at(1, time) == Shown::NotYet {
                let Some(own) = near.wants() else { break };
                count += own.end - own.start;
                near.give(
                    &stored[usize::try_from(own.start).unwrap()..usize::try_from(own.end).unwrap()],
                )
                .unwrap();
            }
            let Shown::Sample(at) = near.film().at(1, time) else { panic!("{has_cues} {time}") };
            assert_eq!(near.film().sample(1, at).unwrap().shown, shown);
            // (Each time it goes back twice as far.)
            assert!(count < wide(stored.len()) / 2, "{has_cues} {time}: {count}");
        }
        assert_eq!(whole.film().count(1), 2);
    }
}

/// Whether the row of this number is marked.
type Marked = fn(usize) -> bool;

/// Rows of woven sound in a set, and bytes of a row and of a piece of it.
const WOVEN: (usize, usize, usize) = (4, 12, 3);

/// The head of `RealAudio` for them.
fn woven_head() -> Vec<u8> {
    let short = |own: usize| u16::try_from(own).unwrap().to_be_bytes();
    let mut head = b".ra\xFD\0\x05\0\0.ra5".to_vec();
    head.resize(40, 0);
    head.extend([short(WOVEN.0), short(WOVEN.1), short(WOVEN.2)].concat());
    head.resize(54, 0);
    head.extend(44_100u16.to_be_bytes());
    head.extend([0, 0, 0, 0, 0, 1]);
    head.extend(b"genrcook\x01\x07\0\0\0\0\0\x08\x01\0\0\x01\x04\0\0\x25");
    head
}

/// A film of so many sets, a row each 25 ms, and a picture after each; which rows are marked is asked. Also what each set is, put together.
fn woven_film(
    sets: usize,
    is_marked: impl Fn(usize) -> bool,
    is_grouped: bool,
) -> (Vec<u8>, Vec<Vec<u8>>) {
    let (rows, row, piece) = WOVEN;
    let mut clusters: Vec<(i64, Vec<Block>)> = Vec::new();
    let mut wanted = vec![vec![0; rows * row]; sets];
    for number in 0..sets * rows {
        let time = i64::try_from(number).unwrap() * 25;
        // (Clusters begin within sets, too.)
        if number % 7 == 0 {
            clusters.push((time, Vec::new()));
        }
        let blocks = &mut clusters.last_mut().unwrap().1;
        let long = is_grouped.then_some(25);
        blocks.push(Block { long, ..block(2, time, is_marked(number), row) });
        blocks.push(block(1, time, number % 10 == 0, 900));
        // The pieces of even rows come before those of odd ones.
        let place = number % rows / 2 + if number % 2 == 1 { rows / 2 } else { 0 };
        for (at, own) in data(number * 2, row).chunks(piece).enumerate() {
            let at = (at * rows + place) * piece;
            wanted[number / rows][at..at + piece].copy_from_slice(own);
        }
    }
    let own = [
        track(1, 1, "V_REAL/RV40", &[]),
        track(2, 2, "A_REAL/COOK", &[put(0x63A2, &woven_head())]),
    ];
    let how = How { is_live: false, has_cues: true, apart: 5 };
    (film(&own, &clusters, how), wanted)
}

#[test]
fn woven_sound_is_put_together() {
    let marks: [(&str, Marked); 3] = [
        ("some sets", |own| own % (3 * WOVEN.0) == 0),
        ("all blocks", |_| true),
        ("none but the first", |own| own == 0),
    ];
    for ((name, is_marked), is_grouped) in
        marks.into_iter().flat_map(|own| [(own, true), (own, false)])
    {
        let (stored, wanted) = woven_film(60, is_marked, is_grouped);
        let (reader, result) = read(&stored, 1 << 12);
        assert_eq!(result, Ok(()));
        let film = reader.film();
        assert!(film.is_packed());
        let times: Vec<_> = samples(film, 1).iter().map(|own| own.shown).collect();
        assert_eq!(times, (0..60).map(|own| own * 100).collect::<Vec<_>>(), "{name}");
        for (number, wanted) in wanted.iter().enumerate() {
            assert_eq!(&bytes(film, &stored, 1, number), wanted, "{name} {number}");
        }
        // From elsewhere on no row is taken for another.
        let read = finds_all(&stored, &reader, 130);
        if name == "some sets" {
            assert!(read < 95 * wide(stored.len()) / 2, "{read}");
        }
    }
}

#[test]
fn woven_sound_goes_on_after_what_is_lost() {
    let (whole, wanted) = woven_film(12, |own| own % (3 * WOVEN.0) == 0, true);
    let (reader, _) = read(&whole, 1 << 20);
    // One row of the second set becomes one of a track that is not there.
    let sample = reader.film().sample(1, 1).unwrap();
    let mut stored = whole.clone();
    let from = usize::try_from(sample.at).unwrap();
    // (The number of the track is after the head of the block, which is short.)
    assert_eq!((stored[from], stored[from + 2]), (0xA1, 0x82));
    stored[from + 2] = 0x85;
    let (reader, _) = read(&stored, 1 << 20);
    // The second and the third set are of no use: those from the next mark on are.
    let times: Vec<_> = samples(reader.film(), 1).iter().map(|own| own.shown).collect();
    assert_eq!(times[0], 0);
    assert_eq!(times[times.len() - 9..], (3..12).map(|own| own * 100).collect::<Vec<_>>());
    let last = reader.film().count(1) - 1;
    assert_eq!(bytes(reader.film(), &stored, 1, last), wanted[11]);
    // What is given cut off is told so.
    let film = reader.film();
    let own = film.sample(1, 0).unwrap();
    let (from, size) = (usize::try_from(own.at).unwrap(), usize::try_from(own.size).unwrap());
    for size in [0, 1, size / 2, size - 1] {
        let mut to = Vec::new();
        let result = film.unpack(1, 0, &stored[from..from + size], &mut to);
        assert_eq!((result, to.len()), (Err(Error::Truncated), 48), "{size}");
    }
}
