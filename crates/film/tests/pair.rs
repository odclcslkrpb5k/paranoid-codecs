//! Subtitles of a DVD in two files, an index of text and a stream.
#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a test: small numbers and made files, where a failure is a test failure"
)]

use paranoid_film::{About, Container, Error, Film, Key, Kind, Limits, Reader, Shown, Value};

/// What the index begins with.
const HEAD: &str = "# VobSub index file, v7 (do not modify this line!)\n# palette: none\nsize: 720x480\n\
    palette: 000000, ffffff\nlangidx: 3\n";
/// The same without what is not kept.
const KEPT: &[u8] = b"size: 720x480\npalette: 000000, ffffff\n";

/// A subtitle of so many bytes: how many they are, and then what tells it from others.
fn subtitle(long: u16, which: u8) -> Vec<u8> {
    let mut own = long.to_be_bytes().to_vec();
    own.extend((2..long).map(|at| (at % 251) as u8 ^ which));
    own
}

/// A pack of 2048 bytes with a piece of one, and filling.
fn pack(language: u8, own: &[u8]) -> Vec<u8> {
    let mut all = vec![0, 0, 1, 0xBA, 0x44, 0, 4, 0, 4, 1, 1, 0x89, 0xC3, 0xF8, 0, 0, 1, 0xBD];
    all.extend((own.len() as u16 + 4).to_be_bytes());
    all.extend([0x81, 0, 0, 0x20 + language]);
    all.extend(own);
    let left = 2048 - all.len();
    all.extend([0, 0, 1, 0xBE]);
    all.extend((left as u16 - 6).to_be_bytes());
    all.resize(2048, 0xFF);
    all
}

fn beside(index: &str, length: usize) -> Reader {
    let reader = Reader::beside(index.as_bytes(), length as u64, Limits::default()).unwrap();
    assert!(reader.wants().is_none() && reader.film().is_whole() && reader.film().is_packed());
    reader
}

fn unpack(film: &Film, stream: &[u8], track: usize, number: usize) -> (Result<(), Error>, Vec<u8>) {
    let own = film.sample(track, number).unwrap();
    let from = own.at as usize;
    let mut to = b"before".to_vec();
    let result = film.unpack(track, number, &stream[from..from + own.size as usize], &mut to);
    (result, to.split_off(6))
}

/// Two languages whose pieces lie among each other, one of them so long that it takes several.
#[test]
fn languages_beside_each_other() {
    let own = [subtitle(4500, 1), subtitle(300, 2), subtitle(2100, 3), subtitle(90, 4)];
    let mut stream = Vec::new();
    let mut own_parts = own[0].chunks(1900);
    stream.extend(pack(0, own_parts.next().unwrap()));
    stream.extend(pack(3, &own[1]));
    stream.extend(pack(0, own_parts.next().unwrap()));
    stream.extend(pack(0, own_parts.next().unwrap()));
    let third = stream.len();
    // (With bytes after its end, as filling.)
    stream.extend(pack(3, &own[2][..1500]));
    stream.extend(pack(3, &[&own[2][1500..], &[0xFF; 40]].concat()));
    let last = stream.len();
    stream.extend(pack(0, &own[3]));
    let index = format!(
        "{HEAD}\nid: en, index: 0\r\n# Its name\r\nalt: Grand père\r\n\
        timestamp: 00:00:01:500, filepos: 000000000\r\ntimestamp: 01:02:03:004, filepos: {last:09x}\r\n\r\n\
        id: --, index: 3\ntimestamp: 00:00:02:000, filepos: 000000800\ntimestamp: 00:00:09:000, filepos: {third:X}\n"
    );
    let reader = beside(&index, stream.len());
    let film = reader.film();
    assert_eq!(film.container(), Some(Container::VobSub));
    assert!(reader.near(0, 0).is_none() && film.skipped() == 0);
    let [first, second] = film.tracks() else { panic!("{:?}", film.tracks()) };
    for own in [first, second] {
        assert_eq!((own.kind, &own.codec, own.second), (Kind::Text, b"mp4s", (1000, 1)));
        assert_eq!((own.size, own.setup(*b"priv")), ((720, 480), Some(KEPT)));
    }
    assert_eq!((first.id, first.language, first.is_default), (0, Some(*b"eng"), false));
    assert_eq!((second.id, second.language, second.is_default), (3, None, true));
    let [note] = film.notes() else { panic!("{:?}", film.notes()) };
    assert_eq!((note.about, note.key), (About::Track(0), Key::Title));
    assert_eq!(note.value, Value::Text("Grand père".into()));

    for (track, number, which) in [(0, 0, 0), (1, 0, 1), (1, 1, 2), (0, 1, 3)] {
        assert_eq!(unpack(film, &stream, track, number), (Ok(()), own[which].clone()));
    }
    let times = |track| {
        let one = |number| film.sample(track, number).map(|own| (own.shown, own.until)).unwrap();
        (0..film.count(track)).map(one).collect::<Vec<_>>()
    };
    assert_eq!(times(0), [(1500, Some(3_723_004)), (3_723_004, None)]);
    assert_eq!(times(1), [(2000, Some(9000)), (9000, None)]);
    let at = [1499, 1500, 3_723_003, i64::MAX].map(|own| film.at(0, own));
    assert_eq!(at, [Shown::Nothing, Shown::Sample(0), Shown::Sample(0), Shown::Sample(1)]);
    assert_eq!((film.at(2, 0), film.count(2), film.begin(0, 2)), (Shown::Nothing, 0, None));
    assert_eq!((film.begin(0, 1), film.sample(0, 2)), (Some(1), None));
    // One that is cut off keeps what is there.
    let size = film.sample(0, 0).unwrap().size as usize;
    let mut to = Vec::new();
    assert_eq!(film.unpack(0, 0, &stream[..size.min(5000)], &mut to), Err(Error::Truncated));
    assert!(to.len() > 1900 && own[0].starts_with(&to));
}

/// Times that are moved, out of order, or of the second half of a subtitle; and lines that make no sense.
#[test]
fn times_as_people_leave_them() {
    let index = "\u{FEFF}\n# vobsub index file, v7\nlangidx: 9\n\
        timestamp: 00:00:01:000, filepos: 000\n\
        ID: de, index: 1\ndelay: 00:00:01:000\ntimestamp: 00:00:05:000, filepos: 000\n\
        delay: -00:00:03:000\ntimestamp: 00:00:04:000, filepos: 1000\n\
        timestamp: 00:00:04:499, filepos: 1800\ntimestamp: 00:00:03:501, filepos: 1900\n\
        timestamp: 00:00:04:500, filepos: 2000\n\
        timestamp: 00:00:04, filepos: 2800\ntimestamp: 00:00:04:xx, filepos: 2800\n\
        timestamp: 00:00:09:000, filepos: \ntimestamp: 00:00:09:000\ntimestamp:\n\
        timestamp: 99999999999999999999:00:00:000, filepos: 3000\n\
        id: fr, index: 32\ntimestamp: 00:00:01:000, filepos: 000\n\
        id: sv\ntimestamp: 00:00:01:000, filepos: ffffffffffffffff\n\
        id: de, index: 1\ntimestamp: -00:00:01:000, filepos: 5000\n\
        id: nl, index: 7\n";
    let reader = beside(index, 0x5800);
    let film = reader.film();
    let told = |own: &paranoid_film::Track| (own.id, own.language.unwrap(), own.is_default);
    let found: Vec<_> = film.tracks().iter().map(told).collect();
    assert_eq!(found, [(1, *b"ger", true), (0, *b"swe", false)]);
    let one = |number| film.sample(0, number).map(|own| (own.shown, own.at, own.size)).unwrap();
    let all: Vec<_> = (0..film.count(0)).map(one).collect();
    assert_eq!(
        all,
        [(-1000, 0x5000, 0x800), (2000, 0x1000, 0x1000), (2500, 0x2000, 0x3000), (6000, 0, 0x1000)]
    );
    // (Past the file's end there is nothing.)
    assert_eq!(film.sample(1, 0).map(|own| (own.at, own.size)), Some((u64::MAX, 0)));
    let mut to = Vec::new();
    assert_eq!(film.unpack(1, 0, &[], &mut to), Err(Error::Truncated));
    assert_eq!(film.unpack(2, 0, &[], &mut to), Err(Error::Invalid("no such sample")));
}

/// Nothing is wanted that is far longer than any subtitle, and no index takes more memory than it may.
#[test]
fn it_costs_no_more_than_it_may() {
    use std::fmt::Write as _;
    let mut index = String::from("# VobSub index file, v7\nid: en, index: 0\n");
    for second in 0..5000 {
        let (minute, second) = (second / 60, second % 60);
        writeln!(index, "timestamp: 00:{minute:02}:{second:02}:000, filepos: 000").unwrap();
    }
    let reader = beside(&index, 1 << 30);
    assert_eq!((reader.film().count(0), reader.film().sample(0, 0).unwrap().size), (5000, 1 << 17));
    let few = |index: &str, room| {
        let limits = Limits { index: room, ..Limits::default() };
        Reader::beside(index.as_bytes(), 1 << 30, limits).map(|_| ())
    };
    assert_eq!((few(&index, 4096), few(&index, 1 << 20)), (Err(Error::TooLarge), Ok(())));
    let long = format!("# VobSub index file, v7\npalette: {}\n", "0".repeat(5000));
    assert_eq!(few(&long, 4096), Err(Error::TooLarge));
    for wrong in
        ["", "\n", "1\n00:00:01,000 --> 00:00:02,000\nA", "# VobSub index", "size: 720x480"]
    {
        assert_eq!(few(wrong, 4096), Err(Error::Unknown));
    }
    assert_eq!(beside("# VobSub index file, v7", 9).film().tracks(), []);
}
