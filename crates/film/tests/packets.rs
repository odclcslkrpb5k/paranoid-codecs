//! Films in packets: made ones, whose every picture and time is known, and those `FFmpeg` writes, compared with what it reads.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::disallowed_methods,
    reason = "a test: small made films, where a failure is a test failure"
)]

use paranoid_film::{Container, Error, Film, Kind, Limits, Reader, Shown};
use std::process::Command;

/// A picture of MPEG-2 as far as it is looked at here: headers, and slices of no sense.
fn picture(kind: char, lines: u8, repeats: bool, long: usize) -> Vec<u8> {
    let mut own = Vec::new();
    if kind == 'I' && lines != 2 {
        // 720 by 576, 25 a second; of MPEG-2, not progressive, 4:2:0. And a group.
        own.extend([0, 0, 1, 0xB3, 0x2D, 0x02, 0x40, 0x33, 0xFF, 0xFF, 0xE0, 0xA0]);
        own.extend([0, 0, 1, 0xB5, 0x14, 0x82, 0x00, 0x01, 0x00, 0x00]);
        own.extend([0, 0, 1, 0xB8, 0, 8, 0, 0]);
    }
    let number = match kind {
        'I' => 1,
        'P' => 2,
        _ => 3u8,
    };
    own.extend([0, 0, 1, 0, 0, number << 3, 0xFF, 0xF8, 0]);
    own.extend([0, 0, 1, 0xB5, 0x8F, 0xFF, 0xF0 | lines, if repeats { 2 } else { 0 }, 0]);
    for row in 1..4 {
        own.extend([0, 0, 1, row]);
        // (Zeros too, but none that make a start code.)
        own.extend((0..long).map(|i| if i % 5 < 2 { 0 } else { 2 + (i % 200) as u8 }));
        own.push(0x80);
    }
    own
}

/// A piece of a stream: which, when it is shown, and its bytes.
type Piece = (u8, Option<u64>, Vec<u8>);

/// The head of a piece, as MPEG-2 has it.
fn head(id: u8, time: Option<u64>, long: usize) -> Vec<u8> {
    let mut own = vec![0, 0, 1, id];
    // (Of what has a number of its own, that is the last of it.)
    let number: &[u8] = if id == 0xFD { &[1, 0x81, 0x55] } else { &[] };
    let more = if time.is_some() { 5 } else { 0 } + number.len();
    own.extend((u16::try_from(long + 3 + more).unwrap()).to_be_bytes());
    let has = if time.is_some() { 0x80 } else { 0 } | u8::from(!number.is_empty());
    own.extend([0x80, has, more as u8]);
    own.extend(time.into_iter().flat_map(stamp));
    own.extend(number);
    own
}

fn stamp(time: u64) -> [u8; 5] {
    let seven = |by: u32| ((time >> by & 0x7F) << 1) as u8 | 1;
    [
        0x21 | ((time >> 30 & 7) << 1) as u8,
        (time >> 22) as u8,
        seven(15),
        (time >> 7) as u8,
        seven(0),
    ]
}

/// As on a disc.
fn disc(pieces: &[Piece]) -> Vec<u8> {
    let mut all = Vec::new();
    for (number, (id, time, bytes)) in pieces.iter().enumerate() {
        if number % 3 == 0 {
            // (With two bytes of filling.)
            all.extend([0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xFA, 0xFF, 0xFF]);
            all.extend([0, 0, 1, 0xBE, 0, 3, 1, 2, 3]);
        }
        all.extend(head(*id, *time, bytes.len()));
        all.extend(bytes);
    }
    all.extend([0, 0, 1, 0xB9]);
    all
}

/// As on a disc of MPEG-1.
fn old_disc(pieces: &[Piece]) -> Vec<u8> {
    let mut all = Vec::new();
    for (id, time, bytes) in pieces {
        all.extend([0, 0, 1, 0xBA, 0x21, 0, 1, 0, 1, 0x80, 0, 1]);
        let mut own = vec![0xFF, 0xFF, 0x60, 0x20];
        own.extend(time.map_or(vec![0x0F], |time| stamp(time).to_vec()));
        own.extend(bytes);
        all.extend([0, 0, 1, *id]);
        all.extend(u16::try_from(own.len()).unwrap().to_be_bytes());
        all.extend(own);
    }
    all
}

/// The number a stream's packets have when it is sent.
fn number(id: u8) -> u16 {
    0x100 + u16::from(id)
}

/// A packet that is sent: some of the bytes, and the rest of them. (What is missing at the end is filled before them.)
fn packet(id: u16, begins: bool, bytes: &[u8], all: &mut Vec<u8>) -> usize {
    let few = bytes.len().min(184);
    let [high, low] = id.to_be_bytes();
    all.extend([0x47, high | if begins { 0x40 } else { 0 }, low]);
    let fill = 184 - few;
    all.push(if fill > 0 { 0x30 } else { 0x10 });
    if fill > 0 {
        all.push(fill as u8 - 1);
        all.extend(std::iter::repeat_n(0, fill - 1));
    }
    all.extend(&bytes[..few]);
    few
}

fn table(own: &[u8]) -> Vec<u8> {
    // (Its length has the four bytes of a sum at its end, which is not looked at.)
    let mut all = vec![0, own[0]];
    all.extend((0xB000 | (own.len() as u16 + 3)).to_be_bytes());
    all.extend(&own[1..]);
    all.extend([0; 4]);
    all
}

/// As it is sent, packets so far from each other. Streams are named by a list, which here takes two packets.
fn sent(pieces: &[Piece], step: usize) -> Vec<u8> {
    let mut all = Vec::new();
    let mut raw = Vec::new();
    packet(0, true, &table(&[0, 0, 1, 0xC1, 0, 0, 0, 1, 0xE0, 0x20]), &mut raw);
    let mut list = vec![2, 0, 1, 0xC1, 0, 0, 0xE1, 0xE0, 0xF0, 180, 0x55, 178];
    list.extend([0; 178]);
    let mut ids: Vec<u8> = pieces.iter().map(|own| own.0).collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let [high, low] = number(id).to_be_bytes();
        list.extend([if id >= 0xE0 { 2 } else { 3 }, 0xE0 | high, low, 0xF0, 6]);
        list.extend([0x0A, 4, b'd', b'e', b'u', 0]);
    }
    // (And one that is none of those known: pictures of VVC.)
    list.extend([0x33, 0xE7, 0x77, 0xF0, 0]);
    let list = table(&list);
    let first = packet(0x20, true, &list, &mut raw);
    packet(0x20, false, &list[first..], &mut raw);
    for (id, time, bytes) in pieces {
        let own = [head(*id, *time, bytes.len()), bytes.clone()].concat();
        let mut rest = &own[..];
        let mut begins = true;
        while !rest.is_empty() {
            rest = &rest[packet(number(*id), begins, rest, &mut raw)..];
            begins = false;
        }
    }
    for (number, own) in raw.chunks(188).enumerate() {
        // (What looks like the first byte of a packet, in two after each other, and then not in two.)
        let like = if number % 4 < 2 { 0x47 } else { 0 };
        if step == 192 {
            all.extend([0, like, 3, 4]);
        }
        all.extend(own);
        if step == 204 {
            all.extend([like; 16]);
        }
    }
    all
}

/// Reads a film from no more bytes at once than so many.
fn read(data: &[u8], range: usize) -> (Reader, Result<(), Error>) {
    let limits = Limits { range, ..Limits::default() };
    let mut reader = Reader::new(data.len() as u64, limits);
    while let Some(own) = reader.wants() {
        assert!(own.start < own.end && own.end <= data.len() as u64, "{own:?}");
        let own = reader.give(&data[own.start as usize..own.end as usize]);
        if own.is_err() {
            return (reader, own);
        }
    }
    (reader, Ok(()))
}

fn sample(film: &Film, data: &[u8], track: usize, number: usize) -> Vec<u8> {
    let own = film.sample(track, number).unwrap();
    let mut to = Vec::new();
    let bytes = &data[own.at as usize..][..own.size as usize];
    film.unpack(track, number, bytes, &mut to).unwrap();
    // (Without its last byte it is not whole.)
    let cut = &bytes[..bytes.len() - 1];
    assert_eq!(film.unpack(track, number, cut, &mut Vec::new()), Err(Error::Truncated));
    to
}

/// Pictures by their kinds, as they are stored: of a frame (`I`), or of two fields (`i`).
fn pictures(kinds: &str) -> Vec<Vec<u8>> {
    let own = kinds.chars().enumerate().map(|(at, kind)| {
        let long = 20 + at * 97 % 400;
        let big = kind.to_ascii_uppercase();
        if kind == big {
            picture(big, 3, false, long)
        } else {
            [picture(big, 1, false, long), picture(if big == 'I' { 'P' } else { big }, 2, false, 9)]
                .concat()
        }
    });
    own.collect()
}

/// When each is shown, in frames, by its place in what is stored.
fn turns(kinds: &str) -> Vec<i64> {
    let kinds: Vec<_> = kinds.to_ascii_uppercase().chars().collect();
    let mut turns = vec![0; kinds.len()];
    let (mut turn, mut late) = (0, None);
    for (at, kind) in kinds.iter().enumerate() {
        if *kind == 'B' {
            turns[at] = turn;
            turn += 1;
        } else if let Some(late) = late.replace(at) {
            turns[late] = turn;
            turn += 1;
        }
    }
    turns[late.unwrap()] = turn;
    turns
}

const FRAME: i64 = 3600;

/// A stream cut into pieces of so many bytes: a time comes with each piece in which a picture begins that is `timed`.
fn cut(samples: &[Vec<u8>], times: &[Option<u64>], size: usize) -> Vec<Piece> {
    let whole = samples.concat();
    let mut begins = Vec::new();
    let mut at = 0;
    for own in samples {
        begins.push(at);
        at += own.len();
    }
    let pieces = whole.chunks(size).enumerate().map(|(number, own)| {
        let from = number * size;
        let first = begins.iter().position(|at| (from..from + own.len()).contains(at));
        (0xE0, first.and_then(|first| times[first]), own.to_vec())
    });
    pieces.collect()
}

/// All kinds of packets, of a film's pieces.
fn packed(pieces: &[Piece]) -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("disc", disc(pieces)),
        ("old disc", old_disc(pieces)),
        ("sent", sent(pieces, 188)),
        ("sent, for a disc", sent(pieces, 192)),
        ("sent, with sums", sent(pieces, 204)),
    ]
}

const KINDS: &str = "IBBPBBPPiBBpbbPBIP";
/// Any time that a film may begin at.
const FROM: u64 = 126_000;

#[test]
fn pictures_are_found_wherever_they_are_cut() {
    let samples = pictures(KINDS);
    let turns = turns(KINDS);
    let time = |at: usize| Some(FROM + u64::try_from(turns[at] * FRAME).unwrap());
    // Told of all, of a few, of one that is not the first, and of none.
    let all: Vec<_> = (0..samples.len()).map(time).collect();
    let few: Vec<_> = (0..samples.len()).map(|at| time(at).filter(|_| at % 7 == 3)).collect();
    let none = vec![None; samples.len()];
    for (times, size) in [
        (&all, 2000),
        (&all, 700),
        (&few, 300),
        (&all, 184),
        (&few, 41),
        (&none, 500),
        (&all, 5),
        (&few, 2),
        (&few, 1),
    ] {
        for (name, data) in packed(&cut(&samples, times, size)) {
            let (reader, result) = read(&data, 1 << 20);
            result.unwrap();
            let film = reader.film();
            let track = &film.tracks()[0];
            assert_eq!(
                (film.tracks().len(), track.kind, track.codec),
                (1, Kind::Picture, *b"mpg2")
            );
            assert_eq!((track.size, track.second), ((720, 576), (90_000, 1)));
            // (Its first headers, up to the group or the picture.)
            let heads = track.setup(*b"priv").unwrap();
            assert!(heads.starts_with(&[0, 0, 1, 0xB3]) && samples[0].starts_with(heads));
            assert!(matches!(samples[0][heads.len()..], [0, 0, 1, 0xB8 | 0, ..]));
            assert_eq!(film.count(0), samples.len(), "{name} {size}");
            let last = turns.iter().max().unwrap();
            for (at, own) in samples.iter().enumerate() {
                assert!(sample(film, &data, 0, at) == *own, "{name} {size} {at}");
                let told = film.sample(0, at).unwrap();
                assert_eq!(told.shown, turns[at] * FRAME, "{name} {size} {at}");
                let until = (turns[at] < *last).then_some((turns[at] + 1) * FRAME);
                assert_eq!(told.until, until, "{name} {size} {at}");
                let begins = KINDS.chars().nth(at).unwrap().eq_ignore_ascii_case(&'i');
                assert_eq!(told.begins, Some(begins));
                let last =
                    |to: usize| KINDS.as_bytes()[..to].iter().rposition(|own| b"Ii".contains(own));
                // (What follows it but is shown before it is made of others.)
                let key = last(at + 1).unwrap();
                let key = if turns[at] < turns[key] { last(key).unwrap_or(key) } else { key };
                assert_eq!(film.begin(0, at), Some(key));
                for time in [told.shown, told.shown + FRAME - 1] {
                    assert_eq!(film.at(0, time), Shown::Sample(at), "{name} {size} {time}");
                }
            }
            assert_eq!(film.at(0, -1), Shown::Nothing);
            // However little is read at once, it is the same film.
            let other = read(&data, 0).0;
            for at in 0..samples.len() {
                assert_eq!(other.film().sample(0, at), film.sample(0, at));
            }
        }
    }
}

/// A stream alone, without packets: with zeros before it, or none.
#[test]
fn a_stream_alone() {
    let samples = pictures(KINDS);
    for zeros in [0, 1, 70] {
        let data = [vec![0; zeros], samples.concat()].concat();
        let (reader, result) = read(&data, 0);
        result.unwrap();
        let film = reader.film();
        assert!(film.is_packed() && film.is_whole());
        assert_eq!(film.count(0), samples.len());
        for (at, own) in samples.iter().enumerate() {
            assert_eq!(sample(film, &data, 0, at)[..], own[..]);
            assert_eq!(film.sample(0, at).unwrap().shown, turns(KINDS)[at] * FRAME);
        }
    }
}

/// Pictures that are shown for three fields' time, as films at 24 a second are on discs for 30.
#[test]
fn fields_that_are_repeated_take_their_time() {
    let samples: Vec<_> =
        "IPPPP".chars().enumerate().map(|(at, own)| picture(own, 3, at % 2 == 1, 50)).collect();
    let data = disc(&cut(&samples, &[Some(FROM), None, None, None, None], 400));
    let (reader, _) = read(&data, 1 << 20);
    let shown: Vec<_> = (0..5).map(|at| reader.film().sample(0, at).unwrap().shown).collect();
    assert_eq!(shown, [0, 3600, 9000, 12600, 18000]);
}

/// A part cut out of a broadcast: what comes before the list of its streams is not lost. (Of a kind that few use.)
#[test]
fn a_list_that_comes_late() {
    let samples = pictures("IBBP");
    let whole = sent(&cut(&samples, &[None; 4], 500), 188);
    let (lists, streams) = whole.split_at(3 * 188);
    let mut lists = lists.to_vec();
    // (The kind is the first of a stream's bytes, which are found by the packets' number.)
    let at = lists.windows(3).position(|own| own == [2, 0xE1, 0xE0]).unwrap();
    lists[at] = 0x80;
    let (first, rest) = streams.split_at(6 * 188);
    let data = [first, &lists, rest].concat();
    for range in [0, 1 << 20] {
        let (reader, result) = read(&data, range);
        result.unwrap();
        assert_eq!(reader.film().count(0), 4);
        assert_eq!(sample(reader.film(), &data, 0, 0), samples[0]);
    }
}

/// Sound and pictures, whose times jump: ahead by hours, back, and over the end of all numbers.
#[test]
fn times_that_jump_go_on() {
    const ROUND: u64 = 1 << 33;
    let samples = pictures("IPPPPPPP");
    for (first, second) in [
        (FROM, FROM + 9_000_000_000 % ROUND),
        (900_000_000, 5000),
        (ROUND - 4 * 3600, 0),
        (FROM, FROM + 4 * 3600),
    ] {
        let time =
            |at: u64| Some(if at < 4 { first + at * 3600 } else { second + (at - 4) * 3600 });
        let mut pieces = Vec::new();
        for (at, own) in (0..).zip(&samples) {
            pieces.push((0xE0, time(at), own.clone()));
            // (Sound of the time before comes after the first picture of the new one; and it begins 100 before the pictures.)
            if at > 0 {
                pieces.push((
                    0xC0,
                    time(at - 1).map(|own| own.wrapping_sub(100) % ROUND),
                    vec![at as u8; 300],
                ));
            }
        }
        for (name, data) in packed(&pieces) {
            let (reader, result) = read(&data, 0);
            result.unwrap();
            let film = reader.film();
            let shown = |track| -> Vec<_> {
                (0..film.count(track)).map(|at| film.sample(track, at).unwrap().shown).collect()
            };
            assert_eq!(shown(0), (0..8).map(|at| at * 3600).collect::<Vec<_>>(), "{name} {first}");
            assert_eq!(
                shown(1),
                (0..7).map(|at| at * 3600 - 100).collect::<Vec<_>>(),
                "{name} {first}"
            );
            assert_eq!(sample(film, &data, 1, 2), [3; 300]);
            assert_eq!(film.tracks()[1].codec, *b"mpga");
            assert_eq!(film.at(1, 3 * 3600), Shown::Sample(3));
            let language = name.starts_with("sent").then_some(*b"deu");
            assert_eq!(film.tracks()[1].language, language);
            assert_eq!(film.skipped(), usize::from(language.is_some()));
        }
    }
}

/// Parts of DVDs: which they are, and without what is told before their bytes.
#[test]
fn sounds_of_a_dvd() {
    let mut pieces = vec![(0xE0, Some(FROM), picture('I', 3, false, 100))];
    for part in [0x80, 0x81, 0x88, 0xA0, 0x20] {
        pieces.push((0xBD, Some(FROM + 9000), [vec![part, 1, 2, 3], vec![part; 50]].concat()));
    }
    let data = disc(&pieces);
    let (reader, _) = read(&data, 0);
    let film = reader.film();
    let codecs: Vec<_> = film.tracks().iter().map(|own| own.codec).collect();
    assert_eq!(codecs, [*b"mpg2", *b"ac-3", *b"ac-3", *b"dtsc", *b"dvdp", *b"mp4s"]);
    assert_eq!(sample(film, &data, 2, 0), [0x81; 50]);
    assert_eq!(film.sample(2, 0).unwrap().shown, 9000);
    let defaults: Vec<_> = film.tracks().iter().map(|own| own.is_default).collect();
    assert_eq!(defaults, [true, true, false, false, false, false]);
}

/// On discs of high definition two kinds of sound can be in one stream; and some kinds of sound have a number that is something else on others.
#[test]
fn sounds_of_a_disc_of_high_definition() {
    let kinds = [(0x101, 0x83), (0x102, 0x82), (0x103, 0x86), (0x104, 0x84), (0x105, 0x81)];
    let film = |has_mark: bool| {
        let mut raw = Vec::new();
        packet(0, true, &table(&[0, 0, 1, 0xC1, 0, 0, 0, 1, 0xE0, 0x20]), &mut raw);
        let mark: &[u8] = if has_mark { b"\x05\x04HDMV" } else { &[] };
        let mut list = vec![2, 0, 1, 0xC1, 0, 0, 0xE1, 0xE0, 0xF0, mark.len() as u8];
        list.extend(mark);
        for (id, kind) in kinds {
            list.extend([kind, 0xE1, id as u8, 0xF0, 0]);
        }
        packet(0x20, true, &table(&list), &mut raw);
        for turn in 0..6u64 {
            for (id, _) in kinds {
                // (What a head can have before the number, by turns: none of it, or all.)
                let parts: &[u8] = if id == 0x101 { &[0x72, 0x76] } else { &[0x71] };
                for part in parts {
                    let mut more = stamp(FROM + turn * 3000).to_vec();
                    let has = if turn % 2 == 0 {
                        more.extend([0x0F, 0x81, *part]);
                        0x81
                    } else {
                        more.extend([0; 13]);
                        more.push(0xFF);
                        more.extend([0; 16]);
                        more.extend([3, 0x76, 0x76, 0x76]);
                        more.extend([0; 4]);
                        more.extend([0x81, *part]);
                        0xBF
                    };
                    let bytes = [*part ^ turn as u8; 300];
                    let mut own = vec![0, 0, 1, 0xFD];
                    own.extend((3 + more.len() as u16 + 300).to_be_bytes());
                    own.extend([0x80, has, more.len() as u8]);
                    own.extend(more);
                    own.extend(bytes);
                    let first = packet(id, true, &own, &mut raw);
                    let next = packet(id, false, &own[first..], &mut raw);
                    packet(id, false, &own[first + next..], &mut raw);
                }
            }
        }
        raw
    };
    let data = film(true);
    let (reader, _) = read(&data, 0);
    let film_of_all = reader.film();
    let codecs: Vec<_> = film_of_all.tracks().iter().map(|own| own.codec).collect();
    assert_eq!(codecs, [*b"mlpa", *b"ac-3", *b"dtsc", *b"dtsc", *b"ec-3", *b"ac-3"]);
    for (track, part) in [(0, 0x72), (1, 0x76), (2, 0x71), (5, 0x71)] {
        assert_eq!(film_of_all.count(track), 6);
        for turn in 0..6u8 {
            assert_eq!(
                sample(film_of_all, &data, track, turn.into()),
                [part ^ turn; 300],
                "{track} {turn}"
            );
            assert_eq!(
                film_of_all.sample(track, turn.into()).unwrap().shown,
                i64::from(turn) * 3000
            );
        }
    }
    let data = film(false);
    let (reader, _) = read(&data, 0);
    let codecs: Vec<_> = reader.film().tracks().iter().map(|own| own.codec).collect();
    // (A broadcast too may have DTS as 0x82: `FFmpeg` writes it so, and says nothing else of it.)
    assert_eq!(codecs, [*b"dtsc", *b"ac-3"]);
}

/// While it is read, what is known can be asked, and what is not is told.
#[test]
fn it_can_be_asked_before_it_is_whole() {
    let samples = pictures(&"IPBB".repeat(40));
    let data = disc(&cut(&samples, &vec![None; samples.len()], 1000));
    let mut reader = Reader::new(data.len() as u64, Limits { range: 4096, index: 1 << 20 });
    let mut counts = Vec::new();
    while let Some(own) = reader.wants() {
        reader.give(&data[own.start as usize..own.end as usize]).unwrap();
        let film = reader.film();
        counts.push(film.count(0));
        if counts.last() > Some(&8) && !film.is_whole() {
            assert_eq!(film.at(0, 3 * FRAME), Shown::Sample(1), "{counts:?}");
            assert_eq!(film.at(0, 1 << 40), Shown::NotYet);
        }
    }
    assert!(counts.len() > 5 && counts.is_sorted());
    assert_eq!((counts[counts.len() / 2] > 8, counts.last()), (true, Some(&samples.len())));
    assert_eq!(reader.film().at(0, 1 << 40), Shown::Sample(samples.len() - 3));
}

/// Bits as they are written here, to whole bytes.
fn bits(own: &str) -> Vec<u8> {
    let own: Vec<u8> = own.bytes().filter(|own| *own != b' ').map(|own| own & 1).collect();
    own.chunks(8).map(|own| (0..8).fold(0, |to, at| to << 1 | own.get(at).unwrap_or(&0))).collect()
}

/// A picture of MPEG-4 or VC-1 as far as it is looked at here: 40 by 24, 25 a second.
fn other_picture(is_vc1: bool, kind: char, long: usize) -> Vec<u8> {
    let mut own = Vec::new();
    let mut part = |code: u8, more: &[u8]| {
        own.extend([0, 0, 1, code]);
        own.extend(more);
    };
    let fill: Vec<u8> =
        (0..long).map(|i| if i % 5 < 2 { 0 } else { 2 + (i % 200) as u8 }).collect();
    if is_vc1 {
        if kind == 'I' {
            let size = "000000010011 000000001011";
            let rate = "0 00000010 0001 0";
            let show = format!("1 {} 0 1 {rate}", "0".repeat(28));
            part(0x0F, &bits(&format!("11 011 01 000 00000 0 {size} 1 1 0 0 1 0 {show} 1")));
            part(0x0E, &[0x5A, 0xDF, 0xF8, 0x40]);
        }
        let head = match kind {
            'I' => "0 110 1 0",
            'P' => "0 0 1 0",
            _ => "0 10 1 0",
        };
        part(0x0D, &[bits(&format!("{head} 11")), fill.clone()].concat());
        // (A slice is nothing of its own.)
        part(0x0B, &fill);
    } else {
        if kind == 'I' {
            part(0xB0, &[0xF1]);
            part(0x00, &[]);
            let size = "1 0000000101000 1 0000000011000 1";
            part(
                0x20,
                &bits(&format!("0 00000001 0 0001 0 00 1 0000000000011001 1 1 00001 {size}")),
            );
            part(0xB3, &[0, 0x10, 7]);
        }
        let kind = match kind {
            'I' => 0x10,
            'P' => 0x50,
            _ => 0x90,
        };
        part(0xB6, &[vec![kind], fill].concat());
    }
    own.push(0x80);
    own
}

/// Pictures of MPEG-4 and VC-1: as they are sent, and VC-1 on HD DVDs too.
#[test]
fn pictures_of_two_other_codecs() {
    let kinds = "IBBPBBPBBPBB".repeat(12) + "IP";
    let turns = turns(&kinds);
    for (codec, kind) in [(*b"mp4v", 0x10), (*b"vc-1", 0xEA)] {
        let is_vc1 = codec == *b"vc-1";
        let of = |(at, kind): (usize, char)| other_picture(is_vc1, kind, 40 + at * 97 % 900);
        let samples: Vec<_> = kinds.chars().enumerate().map(of).collect();
        let times: Vec<_> =
            turns.iter().map(|own| Some(FROM + u64::try_from(own * FRAME).unwrap())).collect();
        for size in [2000, 170, 3] {
            let pieces = cut(&samples, &times, size);
            let listed = |step| {
                let mut data = sent(&pieces, step);
                let list = data.windows(5).position(|own| own == [2, 0xE1, 0xE0, 0xF0, 6]).unwrap();
                data[list] = kind;
                data
            };
            let mut all = vec![listed(188), listed(192)];
            if is_vc1 {
                let pieces: Vec<_> =
                    pieces.into_iter().map(|(_, time, own)| (0xFD, time, own)).collect();
                all.push(disc(&pieces));
            }
            for data in all {
                let (reader, result) = read(&data, 1 << 20);
                result.unwrap();
                let film = reader.film();
                let track = &film.tracks()[0];
                assert_eq!((film.tracks().len(), track.codec, track.size), (1, codec, (40, 24)));
                // (Its first headers, from that of the sequence on, and up to the picture.)
                let codes = if is_vc1 { [0x0F, 0x0D] } else { [0xB0, 0xB6] };
                let [from, to] =
                    codes.map(|code| samples[0].windows(4).position(|own| own == [0, 0, 1, code]));
                assert_eq!(track.setup(*b"priv"), Some(&samples[0][from.unwrap()..to.unwrap()]));
                assert_eq!(film.count(0), samples.len(), "{size}");
                for (at, (own, kind)) in samples.iter().zip(kinds.chars()).enumerate() {
                    assert!(sample(film, &data, 0, at) == *own, "{codec:?} {size} {at}");
                    let told = film.sample(0, at).unwrap();
                    assert_eq!((told.shown, told.begins), (turns[at] * FRAME, Some(kind == 'I')));
                }
                // From any place on.
                let limits = Limits { range: 1 << 12, ..Limits::default() };
                let mut first = Reader::new(data.len() as u64, limits);
                while first.near(0, 0).is_none() {
                    let own = first.wants().unwrap();
                    first.give(&data[own.start as usize..own.end as usize]).unwrap();
                }
                for turn in turns.iter().step_by(13) {
                    let mut near = first.near(0, *turn * FRAME).unwrap();
                    let (shown, ..) = find(&mut near, &data, 0, *turn * FRAME);
                    let Shown::Sample(at) = shown else { panic!("{turn}: {shown:?}") };
                    let which = turns.iter().position(|own| own == turn).unwrap();
                    assert!(sample(near.film(), &data, 0, at) == samples[which], "{turn}");
                }
            }
        }
    }
}

/// Cut off anywhere, or with some of it lost: what is there is found, and no more.
#[test]
fn what_is_lost_is_not_missed() {
    let samples = pictures("IPBBIPBBIPBB");
    let pieces = cut(&samples, &[None; 12], 333);
    for (name, data) in packed(&pieces) {
        let mut most = 0;
        for end in (0..data.len()).step_by(61) {
            let (reader, _) = read(&data[..end], 0);
            assert!(reader.film().is_whole());
            let count = reader.film().count(0);
            assert!(count >= most, "{name} {end}");
            most = count;
            for at in 0..count {
                let own = reader.film().sample(0, at).unwrap();
                assert!(own.at + u64::from(own.size) <= end as u64);
            }
        }
        assert!(most >= 11, "{name}: {most}");
        // Some 700 bytes that are of no sense, in the middle.
        let mut other = data.clone();
        let from = data.len() / 2;
        other.splice(from..from + 700, (0..500u16).map(|own| own.to_le_bytes()[0] | 2));
        let (reader, result) = read(&other, 0);
        result.unwrap();
        assert!(reader.film().count(0) >= 8, "{name}: {}", reader.film().count(0));
        let whole = (0..reader.film().count(0)).filter(|at| {
            let own = sample(reader.film(), &other, 0, *at);
            samples.contains(&own)
        });
        assert!(whole.count() >= 7, "{name}");
    }
}

#[test]
fn the_index_is_no_larger_than_allowed() {
    let samples = pictures(&"IPBB".repeat(200));
    let data = disc(&cut(&samples, &vec![None; 800], 1000));
    let limits = Limits { index: 20_000, ..Limits::default() };
    let mut reader = Reader::new(data.len() as u64, limits);
    let mut result = Ok(());
    while let Some(own) = reader.wants() {
        result = reader.give(&data[own.start as usize..own.end as usize]);
    }
    assert_eq!(result, Err(Error::TooLarge));
    let count = reader.film().count(0);
    assert!(count > 200 && count < 625, "{count}");
}

/// A film of some megabytes: by the kinds of its pictures, with a header before each `I` or before the first only. Times are told of
/// some pictures, from this one on; and there is sound.
fn long_film(kinds: &str, has_headers: bool, told: usize, from: u64) -> Vec<Piece> {
    let turns = turns(kinds);
    let mut pieces = Vec::new();
    for (at, kind) in kinds.chars().enumerate() {
        let long = if kind.eq_ignore_ascii_case(&'i') { 9000 } else { 1500 + at * 97 % 900 };
        let big = kind.to_ascii_uppercase();
        let mut own = if kind == big {
            picture(big, 3, false, long)
        } else {
            let other = if big == 'I' { 'P' } else { big };
            [picture(big, 1, false, long), picture(other, 2, false, long / 2)].concat()
        };
        if at > 0 && big == 'I' && !has_headers {
            own.drain(..30);
        }
        let time = (from + u64::try_from(turns[at]).unwrap() * 3600) % (1 << 33);
        // (No piece of a disc is longer than 65,535 bytes.)
        for (part, own) in own.chunks(20_000).enumerate() {
            let is_told = part == 0 && at % told == 0;
            pieces.push((0xE0, is_told.then_some(time), own.to_vec()));
        }
        // (Sound in which there is what looks like packets of pictures, hours later.)
        let like = [head(0xE0, Some(FROM + 900_000_000), 3000), vec![at as u8; 86]].concat();
        pieces.push((0xC0, Some((from + at as u64 * 3600) % (1 << 33)), like.repeat(5)));
    }
    pieces
}

/// Reads until it is known what is shown then: that, and how many bytes were read, in how many parts.
fn find(reader: &mut Reader, data: &[u8], track: usize, time: i64) -> (Shown, u64, usize) {
    let (mut bytes, mut parts) = (0, 0);
    loop {
        let shown = reader.film().at(track, time);
        let Some(own) = reader.wants().filter(|_| shown == Shown::NotYet) else {
            return (shown, bytes, parts);
        };
        assert!(own.start < own.end && own.end <= data.len() as u64, "{own:?}");
        reader.give(&data[own.start as usize..own.end as usize]).unwrap();
        bytes += own.end - own.start;
        parts += 1;
    }
}

/// Any time is found by reading little, as soon as the film's beginning is known; and what is found is what the index of the whole
/// has there.
#[test]
fn any_time_is_found_without_an_index() {
    for (name, kinds, has_headers, told, from) in [
        ("usual", "IBBPBBPBBPBB".repeat(60) + "IP", true, 1, FROM),
        ("few times", "IBBPBBPBBPBB".repeat(60) + "IP", true, 24, FROM),
        ("one header", "IBBPBBPBBPBB".repeat(60) + "IP", false, 1, FROM),
        ("fields", "ibbpbbpbbpbb".repeat(40) + "ip", true, 1, FROM),
        (
            "over the end of all numbers",
            "IBBPBBPBBPBB".repeat(60) + "IP",
            true,
            1,
            (1 << 33) - 900_000,
        ),
    ] {
        for (kind, data) in packed(&long_film(&kinds, has_headers, told, from)) {
            let whole = read(&data, 1 << 20).0;
            let whole = whole.film();
            let limits = Limits { range: 1 << 16, ..Limits::default() };
            let mut first = Reader::new(data.len() as u64, limits);
            assert!(first.near(0, 0).is_none());
            while first.near(0, 0).is_none() || first.film().tracks().len() < 2 {
                let own = first.wants().unwrap();
                first.give(&data[own.start as usize..own.end as usize]).unwrap();
            }
            let count = i64::try_from(whole.count(0)).unwrap();
            let mut most = 0;
            for turn in (0..count).step_by(23).chain([1, 2, 3, count - 2, count - 1]) {
                for track in [0, 1] {
                    let time = turn * FRAME + 5;
                    let mut near = first.near(track, time).unwrap();
                    let (shown, bytes, parts) = find(&mut near, &data, track, time);
                    let film = near.film();
                    assert_eq!(film.tracks(), whole.tracks());
                    let (Shown::Sample(ours), Shown::Sample(theirs)) =
                        (shown, whole.at(track, time))
                    else {
                        panic!("{name}, {kind}, {turn}, {track}: {shown:?}")
                    };
                    let begins = film.begin(track, ours).unwrap();
                    let key = whole.begin(track, theirs).unwrap();
                    // (After the first there may be two missing that are shown before it: they are made of one that is not here.)
                    let missing = (theirs - key) - (ours - begins);
                    let is_first = begins == 0 && track == 0;
                    assert!(missing == 0 || is_first && missing == 2, "{name}, {kind}, {turn}");
                    for own in begins..=ours {
                        let other = if own == begins { key } else { theirs - (ours - own) };
                        let (one, two) =
                            (film.sample(track, own).unwrap(), whole.sample(track, other).unwrap());
                        let known = (one.at, one.size, one.shown);
                        assert_eq!(known, (two.at, two.size, two.shown), "{name}, {kind}, {turn}");
                        let known = sample(film, &data, track, own);
                        assert_eq!(known, sample(whole, &data, track, other));
                    }
                    assert!(parts < 40, "{name}, {kind}, {turn}: {parts}");
                    most = most.max(bytes);
                }
            }
            assert!(most < data.len() as u64 / 2, "{name}, {kind}: {most} of {}", data.len());
            // Past the end is the end. And all that comes after a place is there.
            let mut near = first.near(0, i64::MAX).unwrap();
            let (shown, ..) = find(&mut near, &data, 0, i64::MAX);
            assert!(near.film().is_whole());
            let Shown::Sample(last) = shown else { panic!("{name}, {kind}: {shown:?}") };
            let end = (near.film().count(0), whole.count(0));
            let theirs = whole.sample(0, end.1 - (end.0 - last)).unwrap();
            assert_eq!(near.film().sample(0, last), Some(theirs), "{name}, {kind}");
        }
    }
}

/// Where no time is told after the first, or packets are lost, it is found by reading from the beginning at the worst.
#[test]
fn a_time_that_nothing_tells_is_found_all_the_same() {
    let kinds = "IBBPBBPBBPBB".repeat(20);
    let mut pieces = long_film(&kinds, true, 100_000, FROM);
    pieces.retain(|own| own.0 == 0xE0);
    for (name, data) in packed(&pieces) {
        let whole = read(&data, 1 << 20).0;
        let mut first =
            Reader::new(data.len() as u64, Limits { range: 1 << 16, ..Limits::default() });
        while first.near(0, 0).is_none() {
            let own = first.wants().unwrap();
            first.give(&data[own.start as usize..own.end as usize]).unwrap();
        }
        let time = 200 * FRAME;
        let mut near = first.near(0, time).unwrap();
        let (shown, bytes, _) = find(&mut near, &data, 0, time);
        assert_eq!(shown, whole.film().at(0, time), "{name}");
        assert!(bytes < 6 * data.len() as u64, "{name}: {bytes} of {}", data.len());
    }
}

/// Films that have an index, or no times at all, are not looked through.
#[test]
fn what_has_no_times_has_no_way() {
    let data = pictures(KINDS).concat();
    assert!(read(&data, 0).0.near(0, 0).is_none());
}

/// A film of H.264 or HEVC, written by `FFmpeg` with these words.
#[cfg(any(feature = "h264", feature = "hevc"))]
fn film_of(codec: &str, name: &str, how: &str) -> Vec<u8> {
    let path = format!("{}/film-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
    let from = format!(
        "-v error -y -f lavfi -i testsrc2=s=352x288:r=25:d=40 -c:v {codec} -preset ultrafast -b:v 600k"
    );
    let all: Vec<_> = from.split(' ').chain(how.split(' ')).chain([path.as_str()]).collect();
    assert!(Command::new("ffmpeg").args(all).status().unwrap().success(), "{name}");
    let data = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    data
}

/// The same of H.264: whatever of its pictures are shown before those they were stored before.
#[cfg(feature = "h264")]
#[test]
fn any_time_of_h264_is_found_without_an_index() {
    let usual = "-bf 5 -x264-params keyint=24:scenecut=0:b-adapt=0:b-pyramid=normal:open-gop=";
    for (name, how) in [
        ("open.ts", format!("{usual}1 -f mpegts")),
        ("closed.m2ts", format!("{usual}0 -f mpegts -mpegts_m2ts_mode 1")),
        ("fields.vob", format!("-flags +ildct+ilme {usual}1 -f vob")),
    ] {
        any_time_is_found(name, &film_of("libx264", name, &how), *b"avc3");
    }
}

/// And of HEVC.
#[cfg(feature = "hevc")]
#[test]
fn any_time_of_hevc_is_found_without_an_index() {
    let usual = "-x265-params log-level=error:bframes=5:rc-lookahead=10:keyint=24:min-keyint=24:scenecut=0:b-adapt=0:open-gop=";
    for (name, how) in [
        ("open.ts", format!("{usual}1 -f mpegts")),
        ("closed.m2ts", format!("{usual}0 -f mpegts -mpegts_m2ts_mode 1")),
    ] {
        any_time_is_found(name, &film_of("libx265", name, &how), *b"hev1");
    }
}

/// What is found is what the whole index has, without what is made of a picture before the place.
#[cfg(any(feature = "h264", feature = "hevc"))]
#[expect(clippy::panic, reason = "a test: what is not found is a failure")]
fn any_time_is_found(name: &str, data: &[u8], codec: [u8; 4]) {
    let whole = read(data, 1 << 20).0;
    let whole = whole.film();
    assert_eq!((whole.count(0), whole.tracks()[0].codec), (1000, codec), "{name}");
    let limits = Limits { range: 1 << 16, ..Limits::default() };
    let mut first = Reader::new(data.len() as u64, limits);
    while first.near(0, 0).is_none() {
        let own = first.wants().unwrap();
        first.give(&data[own.start as usize..own.end as usize]).unwrap();
    }
    for turn in (0..1000).step_by(37).chain([1, 2, 24, 25, 998, 999]) {
        let time = turn * FRAME + 5;
        let mut near = first.near(0, time).unwrap();
        let (Shown::Sample(ours), bytes, _) = find(&mut near, data, 0, time) else {
            panic!("{name}, {turn}")
        };
        let Shown::Sample(theirs) = whole.at(0, time) else { panic!("{name}, {turn}") };
        let film = near.film();
        assert_eq!(film.tracks(), whole.tracks());
        // (None is there that is shown before the first: it may be made of one that is not.)
        let first = film.sample(0, 0).unwrap();
        let is_led = |at| film.sample(0, at).unwrap().shown < first.shown;
        assert!(first.begins == Some(true) && !(0..film.count(0)).any(is_led), "{name} {turn}");
        let (one, two) = (film.sample(0, ours).unwrap(), whole.sample(0, theirs).unwrap());
        assert_eq!((one.at, one.size, one.shown), (two.at, two.size, two.shown), "{name} {turn}");
        assert_eq!(sample(film, data, 0, ours), sample(whole, data, 0, theirs));
        assert!(film.begin(0, ours).is_some_and(|own| film.sample(0, own).unwrap().shown <= time));
        assert!(bytes < data.len() as u64 / 2, "{name}, {turn}: {bytes} of {}", data.len());
    }
}

/// A stream that seldom says where it can be entered: from some seconds on, it can with each picture that is made of itself alone.
#[cfg(feature = "h264")]
#[test]
fn pictures_of_themselves_are_enough_where_nothing_else_is_told() {
    let how = "-bf 2 -x264-params keyint=25:scenecut=0:open-gop=1 -f h264";
    let data = film_of("libx264", "seldom.h264", how);
    let keys = |data: &[u8]| -> Vec<usize> {
        let reader = read(data, 1 << 20).0;
        let film = reader.film();
        assert_eq!(film.count(0), 1000);
        (0..1000).filter(|at| film.sample(0, *at).unwrap().begins == Some(true)).collect()
    };
    let told = keys(&data);
    assert!(told.len() >= 40, "{told:?}");
    // All that is told before pictures is taken out, but for the first.
    let mut begins: Vec<_> = data.windows(3).enumerate().collect();
    begins.retain(|own| own.1 == [0, 0, 1]);
    let mut begins: Vec<_> = begins.into_iter().map(|own| own.0).collect();
    begins.push(data.len());
    let mut few = Vec::new();
    for (at, own) in begins.windows(2).enumerate() {
        if at < 4 || matches!(data[own[0] + 3] & 31, 1 | 5) {
            few.extend(&data[own[0]..own[1]]);
        }
    }
    let late: Vec<_> = told.iter().copied().filter(|own| *own == 0 || *own > 300).collect();
    assert_eq!(keys(&few), late);
}

/// Pictures that follow each other in another time than the stream says: those without a time of their own are put between the others.
#[test]
fn a_rate_that_is_wrong_is_put_right_by_times() {
    let samples = pictures(&"IPPPP".repeat(12));
    for step in [900, 1800, 5000] {
        let time = |at: usize| at.is_multiple_of(5).then(|| FROM + at as u64 * step);
        let times: Vec<_> = (0..samples.len()).map(time).collect();
        for (name, data) in packed(&cut(&samples, &times, 2000)) {
            let reader = read(&data, 0).0;
            let film = reader.film();
            for at in 0..samples.len() {
                let shown = film.sample(0, at).unwrap().shown;
                assert_eq!(shown, i64::try_from(at as u64 * step).unwrap(), "{name} {step} {at}");
            }
        }
    }
}

/// Parameters that change with every picture are kept, and that is counted.
#[cfg(feature = "h264")]
#[test]
fn parameters_are_within_the_limit() {
    let data = film_of("libx264", "alone.h264", "-g 5 -f h264");
    let limits = Limits { index: 60_000, ..Limits::default() };
    let begins = data.windows(4).position(|own| own == [0, 0, 1, 0x67]).unwrap();
    let long = data[begins + 3..].windows(3).position(|own| own == [0, 0, 1]).unwrap();
    let mut many = Vec::new();
    for at in 0..1000usize {
        // (Another level: which says nothing of how it is read.)
        let mut own = data[begins..begins + 3 + long].to_vec();
        own[6] = 10 + (at % 200) as u8;
        many.extend(own);
    }
    many.extend(&data[begins..]);
    let result = |limits| {
        let mut reader = Reader::new(many.len() as u64, limits);
        let mut result = Ok(());
        while let Some(own) = reader.wants() {
            result = reader.give(&many[own.start as usize..own.end as usize]);
        }
        result
    };
    assert_eq!(result(limits), Err(Error::TooLarge));
    assert_eq!(result(Limits::default()), Ok(()));
}

/// What `ffprobe` tells of a file's first stream of a kind: a line for each, with its fields.
fn probed(path: &str, which: &str, asked: &str) -> Vec<Vec<String>> {
    let more =
        ["-v", "error", "-select_streams", which, "-of", "csv=p=0", "-show_entries", asked, path];
    let own = Command::new("ffprobe").args(more).output().unwrap();
    assert!(own.status.success());
    let text = String::from_utf8(own.stdout).unwrap();
    text.lines()
        .filter(|own| !own.is_empty())
        .map(|own| own.split(',').map(str::to_owned).collect())
        .collect()
}

/// Pictures of H.264 or HEVC in a build without it: there is a track of them, which names them if the film does, and has no samples. The
/// sound is all there.
fn unread(film: &Film, name: &str) {
    let tracks: Vec<_> = film.tracks().iter().map(|own| (own.kind, own.codec)).collect();
    let codec = match name {
        "g.ts" => b"avc3",
        "j.ts" | "k.hevc" => b"hev1",
        _ => b"????",
    };
    let pictures = (Kind::Picture, *codec);
    let sound = (Kind::Sound, *b"mpga");
    let all =
        if name == "i.h264" || name == "k.hevc" { vec![pictures] } else { vec![pictures, sound] };
    assert_eq!(tracks, all, "{name}");
    assert_eq!((film.count(0), film.begin(0, 0), film.at(0, 0)), (0, None, Shown::Nothing));
    if all.len() > 1 {
        assert!(film.count(1) > 10 && film.sample(1, 0).unwrap().shown == 0, "{name}");
    }
}

/// Sound does not wait for pictures that nothing here can read, if the film says that they are such: here the same pictures as ever, in
/// a list that has them as H.264.
#[cfg(not(feature = "h264"))]
#[test]
fn sound_does_not_wait_for_pictures_that_are_not_read() {
    let mut pieces = Vec::new();
    for at in 0..600u64 {
        pieces.push((0xE0, Some(FROM + at * 3600), vec![0; 900]));
        pieces.push((0xC0, Some(FROM + at * 3600), vec![1; 300]));
    }
    let mut data = sent(&pieces, 188);
    let list = data.windows(5).position(|own| own == [2, 0xE1, 0xE0, 0xF0, 6]).unwrap();
    data[list] = 0x1B;
    let most = data.len() as u64 * 3 / 4;
    let mut reader = Reader::new(data.len() as u64, Limits { range: 1 << 14, ..Limits::default() });
    while let Some(own) = reader.wants().filter(|own| own.end < most) {
        reader.give(&data[own.start as usize..own.end as usize]).unwrap();
    }
    let film = reader.film();
    let codecs: Vec<_> = film.tracks().iter().map(|own| own.codec).collect();
    assert_eq!(codecs, [*b"avc3", *b"mpga"]);
    assert!(film.count(1) > 200 && film.count(0) == 0);
}

#[test]
fn films_that_ffmpeg_writes() {
    for (name, how) in [
        ("a.ts", "-c:v mpeg2video -bf 2 -c:a mp2 -f mpegts"),
        ("o.ts", "-c:v mpeg4 -bf 2 -c:a mp2 -f mpegts"),
        ("p.ts", "-c:v mpeg4 -bf 1 -flags +ildct -c:a ac3 -f mpegts"),
        ("b.m2ts", "-c:v mpeg2video -bf 2 -c:a ac3 -f mpegts -mpegts_m2ts_mode 1"),
        ("l.m2ts", "-c:v mpeg2video -bf 2 -c:a truehd -strict -2 -f mpegts -mpegts_m2ts_mode 1"),
        ("m.m2ts", "-c:v mpeg2video -bf 2 -c:a dca -strict -2 -f mpegts -mpegts_m2ts_mode 1"),
        ("n.ts", "-c:v mpeg2video -bf 2 -c:a dca -strict -2 -f mpegts"),
        ("c.vob", "-c:v mpeg2video -bf 2 -flags +ildct+ilme -c:a ac3 -f vob"),
        ("d.mpg", "-c:v mpeg1video -bf 2 -c:a mp2 -f mpeg"),
        ("e.dat", "-c:v mpeg1video -bf 1 -c:a mp2 -f vcd -muxrate 1411200"),
        ("f.m2v", "-c:v mpeg2video -bf 2 -an -f mpeg2video"),
        (
            "g.ts",
            "-c:v libx264 -bf 5 -x264-params keyint=20:scenecut=0:b-adapt=0:b-pyramid=normal:open-gop=1 -c:a mp2 -f mpegts",
        ),
        (
            "h.vob",
            "-c:v libx264 -bf 3 -flags +ildct+ilme -x264-params keyint=20:scenecut=0:slices=3 -c:a mp2 -f vob",
        ),
        ("i.h264", "-c:v libx264 -preset ultrafast -g 10 -an -f h264"),
        (
            "j.ts",
            "-c:v libx265 -x265-params log-level=error:bframes=4:keyint=20:min-keyint=20:scenecut=0:b-adapt=0:open-gop=1 -c:a mp2 -f mpegts",
        ),
        (
            "k.hevc",
            "-c:v libx265 -preset ultrafast -x265-params log-level=error:keyint=10:min-keyint=10:scenecut=0:ctu=16 -an -f hevc",
        ),
    ] {
        let path = format!("{}/film-{}-{name}", env!("CARGO_TARGET_TMPDIR"), std::process::id());
        let from = "-v error -y -f lavfi -i testsrc2=s=352x288:r=25:d=3 -f lavfi -i sine=r=48000:d=3 -b:v 900k";
        let all = [
            &from.split(' ').collect::<Vec<_>>()[..],
            &how.split(' ').collect::<Vec<_>>()[..],
            &[&path],
        ]
        .concat();
        assert!(Command::new("ffmpeg").args(all).status().unwrap().success(), "{name}");
        let data = std::fs::read(&path).unwrap();
        let (reader, result) = read(&data, 1 << 16);
        result.unwrap();
        let film = reader.film();
        let container = match name.rsplit('.').next() {
            Some("ts" | "m2ts") => Container::TransportStream,
            Some("vob" | "mpg" | "dat") => Container::ProgramStream,
            _ => Container::Bare,
        };
        assert_eq!(film.container(), Some(container), "{name}");
        if cfg!(not(feature = "h264")) && how.contains("libx264")
            || cfg!(not(feature = "hevc")) && how.contains("libx265")
        {
            unread(film, name);
            std::fs::remove_file(&path).unwrap();
            continue;
        }
        assert_eq!((film.count(0), film.tracks()[0].size), (75, (352, 288)), "{name}");
        assert_eq!(film.tracks().len() > 1, !how.contains("-an"), "{name}");
        let mut shown: Vec<_> = (0..75).map(|at| film.sample(0, at).unwrap().shown).collect();
        // (Its sound begins at another time than its pictures, as they are cut into parts of another length.)
        if film.tracks().len() > 1 {
            let first = |which| probed(&path, which, "packet=pts")[0][0].parse::<i64>().unwrap();
            let pictures: Vec<i64> = probed(&path, "v:0", "packet=pts")
                .iter()
                .filter_map(|own| own[0].parse().ok())
                .collect();
            let late = first("a:0") - pictures.iter().min().unwrap();
            assert_eq!(film.sample(1, 0).unwrap().shown, late, "{name}");
        }
        let kinds: String =
            probed(&path, "v:0", "frame=pict_type").iter().map(|own| own[0].clone()).collect();
        for (turn, kind) in kinds.chars().enumerate() {
            let Shown::Sample(at) = film.at(0, i64::try_from(turn).unwrap() * FRAME) else {
                panic!("{name}")
            };
            assert_eq!(film.sample(0, at).unwrap().begins, Some(kind == 'I'), "{name} {turn}");
        }
        shown.sort_unstable();
        assert_eq!(shown, (0..75).map(|at| at * FRAME).collect::<Vec<_>>(), "{name}");
        // All bytes of the pictures, as `FFmpeg` takes them out.
        let out = format!("{path}.out");
        let more =
            ["-v", "error", "-y", "-i", &path, "-map", "0:v", "-c", "copy", "-f", "rawvideo", &out];
        assert!(Command::new("ffmpeg").args(more).status().unwrap().success());
        let theirs = std::fs::read(&out).unwrap();
        let ours: Vec<u8> = (0..75).flat_map(|at| sample(film, &data, 0, at)).collect();
        // (Of zeros before all else two are kept, as no more are of the first header.)
        let theirs = &theirs[usize::from(theirs.starts_with(&[0; 3]))
            * usize::from(ours.starts_with(&[0, 0, 1]))..];
        assert!(ours == theirs, "{name}: {} and {}", ours.len(), theirs.len());
        std::fs::remove_file(&path).unwrap();
        std::fs::remove_file(&out).unwrap();
    }
}

/// Nor does the codec of a stream in which there is one of each kind: the one whose first picture ends sooner is right.
#[cfg(feature = "h264")]
#[test]
fn what_a_stream_is_does_not_depend_on_how_it_is_read() {
    let of_h264 = film_of("libx264", "both.h264", "-g 5 -bf 0 -frames:v 5 -f h264");
    let of_mpeg = pictures("IPPP").concat();
    for (one, other, codec) in [(&of_h264, &of_mpeg, *b"avc3"), (&of_mpeg, &of_h264, *b"mpg2")] {
        let both = [one.clone(), other.clone()].concat();
        let pieces: Vec<Piece> =
            both.chunks(60_000).map(|own| (0xE0, Some(FROM), own.to_vec())).collect();
        for range in [0, 5000, 1 << 20] {
            assert_eq!(read(&disc(&pieces), range).0.film().tracks()[0].codec, codec, "{range}");
        }
    }
}

/// What a file is does not depend on how much of it is given at first: here an IVF with what begins a disc's packets in it, and one
/// of whose first packets only the first five are any.
#[test]
fn what_a_file_is_does_not_depend_on_how_it_is_read() {
    let mut ivf = b"DKIF\0\0\x20\0AV01\x40\x01\xf0\0\x18\0\0\0\x01\0\0\0\0\0\0\0\0\0\0\0".to_vec();
    ivf.extend(b"\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\x01\xBAab");
    let film = read(&ivf, 0).0;
    assert_eq!((film.film().count(0), film.film().is_packed()), (1, false));
    let samples = pictures("IBBPPP");
    let mut odd = sent(&cut(&samples, &[None; 6], 500), 188);
    // (Times before each packet that begin as packets do.)
    let timed: Vec<u8> = odd.chunks(188).flat_map(|own| [&[0x47; 4], own].concat()).collect();
    assert_eq!(read(&timed, 0).0.film().count(0), 6);
    odd[5 * 188] = 0;
    let length = u64::try_from(odd.len()).unwrap();
    for given in [64, 1000, 2048, odd.len()] {
        let mut reader = Reader::new(length, Limits::default());
        let mut result = reader.give(&odd[..given]);
        while let (Ok(()), Some(own)) = (result, reader.wants()) {
            result = reader.give(&odd[own.start as usize..own.end as usize]);
        }
        assert_eq!(result, Err(Error::Unknown), "{given}");
    }
}
