//! Ordinary archives: each oddity in a file that has just that one, and what is read all the same.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::as_conversions,
    reason = "tests: a failure is a panic, and the numbers are the tests' own"
)]

mod common;

use common::{File, crc32, end, end64, file, parts, stored, zip};
use paranoid_zip::{Archive, Error, Item, Kind, Meter, Oddity, Ordinary, Rules};

/// What is in most entries.
const TEXT: &[u8] = b"hello, hello, hello, hello";

fn open(data: &[u8]) -> Result<Ordinary<'_>, Error> {
    Ordinary::open(data, &mut Meter::new(1 << 30))
}

fn read(item: &Item<'_>) -> Result<Vec<u8>, Error> {
    Ordinary::read(item, 1 << 20, &mut Meter::new(1 << 30))
}

/// What is odd: of the archive, and of each entry.
fn odd(data: &[u8]) -> (Vec<Oddity>, Vec<Vec<Oddity>>) {
    let archive = open(data).unwrap();
    let of_items = archive.items().iter().map(|item| item.oddities().iter().collect()).collect();
    (archive.oddities().iter().collect(), of_items)
}

/// An extra field.
fn extra(kind: u16, body: &[u8]) -> Vec<u8> {
    [&kind.to_le_bytes()[..], &(body.len() as u16).to_le_bytes(), body].concat()
}

/// The attributes of Unix, and that it was made there.
fn unix(name: &str, data: &[u8], mode: u16) -> File {
    let [low, high] = mode.to_le_bytes();
    File { second: vec![(5, 3), (40, low), (41, high)], ..stored(name, data) }
}

#[test]
fn what_the_strict_rules_take_is_not_odd() {
    let mut files = vec![stored("a", TEXT), file("b/c", TEXT), stored("b/", b""), file("e", b"")];
    // The sizes follow the data.
    let mut follow = file("d", TEXT);
    follow.flags = 8;
    follow.first = (14..26).map(|i| (i, 0)).collect();
    follow.after = [
        &b"PK\x07\x08"[..],
        &crc32(TEXT).to_le_bytes(),
        &(follow.packed.len() as u32).to_le_bytes(),
        &26u32.to_le_bytes(),
    ]
    .concat();
    files.push(follow);
    let data = zip(&files);
    assert!(Archive::open(&data, Rules::Opc, &mut Meter::new(1 << 30)).is_ok());
    let archive = open(&data).unwrap();
    assert_eq!(odd(&data), (vec![], vec![vec![]; 5]));
    assert!(archive.oddities().is_none() && archive.unclaimed() == 0);
    // In the order of the directory.
    let names: Vec<String> = archive.items().iter().map(|item| item.name().unwrap()).collect();
    assert_eq!(names, ["a", "b/c", "b/", "e", "d"]);
    let texts: Vec<Vec<u8>> = archive.items().iter().map(|item| read(item).unwrap()).collect();
    assert_eq!(texts, [TEXT, TEXT, b"", b"", TEXT]);
    assert_eq!(archive.items()[2].kind(), Kind::Folder);
    assert_eq!((archive.items()[1].size(), archive.items()[1].method()), (26, 8));
}

#[test]
fn a_program_before_it_and_something_behind_it() {
    let good = zip(&[file("a", TEXT), stored("b", TEXT)]);
    // The places are told from the archive's first byte: all stands 3 bytes farther.
    let shifted = [b"MZ!", &good[..]].concat();
    // Told from the file's: made by a program that knew.
    let told = zip(&[File { before: b"MZ!".to_vec(), ..file("a", TEXT) }, stored("b", TEXT)]);
    for data in [shifted, told] {
        assert_eq!(odd(&data), (vec![Oddity::Before], vec![vec![]; 2]));
        assert!(open(&data).unwrap().items().iter().all(|item| read(item).unwrap() == TEXT));
    }
    let behind = [&good[..], b"behind"].concat();
    assert_eq!(odd(&behind).0, [Oddity::Behind]);
    // A comment, which is no oddity.
    let mut comment = good.clone();
    let at = comment.len() - 2;
    comment[at] = 5;
    comment.extend(b"words");
    assert_eq!(odd(&comment).0, []);
    assert_eq!(open(&comment).unwrap().comment(), b"words");
    // An archive within the comment of another: that which ends the file counts.
    let inner = zip(&[file("inner", TEXT)]);
    let mut two = good;
    two[at..].copy_from_slice(&(inner.len() as u16).to_le_bytes());
    two.extend(&inner);
    let archive = open(&two).unwrap();
    assert!(archive.oddities().has(Oddity::TwoEnds));
    assert_eq!(archive.items()[0].name().unwrap(), "inner");
    for none in [&b""[..], b"PK\x03\x04", TEXT] {
        assert_eq!(open(none).unwrap_err(), Error::NotAZip);
    }
}

#[test]
fn bytes_that_nobody_has_are_counted() {
    let after = File { after: b"what?".to_vec(), ..file("a", TEXT) };
    let data = zip(&[after.clone(), file("b", TEXT)]);
    assert_eq!((odd(&data).0, open(&data).unwrap().unclaimed()), (vec![Oddity::Unclaimed], 5));
    let data = zip(&[file("b", TEXT), after]);
    assert_eq!((odd(&data).0, open(&data).unwrap().unclaimed()), (vec![Oddity::Unclaimed], 5));
    // An entry that the directory lacks.
    let (mut entries, _, _) = parts(&[file("a", TEXT), file("b", TEXT)]);
    let (one, directory, _) = parts(&[file("a", TEXT)]);
    let hidden = (entries.len() - one.len()) as u64;
    let ending = end(1, directory.len() as u32, entries.len() as u32);
    entries.extend([directory, ending].concat());
    assert_eq!(open(&entries).unwrap().unclaimed(), hidden);
}

#[test]
fn directories_that_say_what_is_not_so() {
    let (entries, directory, _) = parts(&[file("a", TEXT), file("b", TEXT)]);
    let (size, start) = (directory.len() as u32, entries.len() as u32);
    for count in [0, 1, 3] {
        let data = [&entries[..], &directory, &end(count, size, start)].concat();
        assert_eq!(odd(&data), (vec![Oddity::Directory], vec![vec![]; 2]), "{count}");
    }
    // Something between the directory and its end.
    let data = [&entries[..], &directory, b"gap", &end(2, size, start)].concat();
    assert_eq!(odd(&data).0, [Oddity::Directory]);
    // Nowhere.
    let data = [&entries[..], &directory, &end(2, size, start + 1)].concat();
    assert!(matches!(open(&data), Err(Error::Refused(_))));
    let mut disks = zip(&[file("a", TEXT)]);
    let at = disks.len() - 18;
    disks[at] = 1;
    assert!(matches!(open(&disks), Err(Error::Unsupported(_))));
    // In 64 bits: the numbers that do not fit, and others that are not those of the short record.
    let at = (entries.len() + directory.len()) as u64;
    let long = end64(2, start.into(), at);
    let data = [&entries[..], &directory, &long, &end(u16::MAX, u32::MAX, u32::MAX)].concat();
    assert_eq!(odd(&data), (vec![], vec![vec![]; 2]));
    let moved = [b"MZ!", &data[..]].concat();
    assert_eq!(odd(&moved), (vec![Oddity::Before], vec![vec![]; 2]));
    let other = end64(7, start.into(), at);
    let data = [&entries[..], &directory, &other, &end(2, size, start)].concat();
    assert_eq!(odd(&data), (vec![Oddity::EndsDisagree], vec![vec![]; 2]));
}

#[test]
fn two_headers_and_no_data() {
    // The flags, the method, the checksum, a size, and the name beside the data.
    for (at, byte) in [(6, 2), (8, 0), (14, 1), (22, 1), (30, b'z')] {
        let mut data = zip(&[file("a", TEXT)]);
        data[at] = byte;
        assert_eq!(odd(&data), (vec![], vec![vec![Oddity::HeadersDisagree]]), "{at}");
        // The directory counts.
        let archive = open(&data).unwrap();
        assert_eq!(
            (read(&archive.items()[0]).unwrap(), archive.items()[0].raw_name()),
            (TEXT.to_vec(), &b"a"[..])
        );
    }
    // No header there, a place outside, and data that reaches into the directory.
    for second in [(42, 1), (45, 0x70), (20, 200)] {
        let data = zip(&[File { second: vec![second], ..file("a", TEXT) }]);
        let archive = open(&data).unwrap();
        assert!(archive.items()[0].oddities().has(Oddity::NoData), "{second:?}");
        assert!(matches!(read(&archive.items()[0]), Err(Error::Damaged(_))));
    }
}

#[test]
fn entries_that_share_bytes_are_not_read() {
    // Three, of which the second and the third are in the first's data, and do not touch each other; then one apart.
    let (inner, _, _) = parts(&[stored("x", TEXT), stored("y", TEXT)]);
    let mut all = vec![stored("outer", &inner), stored("apart", TEXT)];
    let (entries, _, _) = parts(&all);
    let at = |name: u8| {
        entries.windows(31).position(|w| w.starts_with(b"PK\x03\x04") && w[30] == name).unwrap()
            as u8
    };
    let listed = |name: &str, at: u8| File {
        second: vec![(42, at), (43, 0), (44, 0)],
        ..stored(name, TEXT)
    };
    all.extend([listed("x", at(b'x')), listed("y", at(b'y')), listed("apart", at(b'a'))]);
    let (_, directory, count) = parts(&all);
    let data =
        [&entries[..], &directory, &end(count, directory.len() as u32, entries.len() as u32)]
            .concat();
    let archive = open(&data).unwrap();
    let shared: Vec<bool> =
        archive.items().iter().map(|item| item.oddities().has(Oddity::Overlaps)).collect();
    // The last is the second once more.
    assert_eq!(shared, [true; 5]);
    for item in archive.items() {
        assert!(matches!(read(item), Err(Error::Refused(_))));
    }
    let (_, directory, _) = parts(&all[..4]);
    let data =
        [&entries[..], &directory, &end(4, directory.len() as u32, entries.len() as u32)].concat();
    let archive = open(&data).unwrap();
    assert!(!archive.items()[1].oddities().has(Oddity::Overlaps));
    assert_eq!(read(&archive.items()[1]).unwrap(), TEXT);
}

#[test]
fn what_cannot_be_read_is_told() {
    for (f, wanted) in [
        (File { flags: 1, ..file("a", TEXT) }, Oddity::Encrypted),
        (File { method: 98, ..file("a", TEXT) }, Oddity::Packing),
    ] {
        let data = zip(&[f, file("b", TEXT)]);
        assert_eq!(odd(&data), (vec![], vec![vec![wanted], vec![]]));
        let archive = open(&data).unwrap();
        assert!(matches!(read(&archive.items()[0]), Err(Error::Unsupported(_))));
        assert_eq!(read(&archive.items()[1]).unwrap(), TEXT);
    }
    // Another checksum, and sizes of data that is not packed.
    let data = zip(&[File { crc: 1, ..file("a", TEXT) }, File { size: 5, ..stored("b", TEXT) }]);
    let archive = open(&data).unwrap();
    assert!(archive.items().iter().all(|item| matches!(read(item), Err(Error::Damaged(_)))));
    let data = zip(&[file("a", TEXT)]);
    let item = open(&data).unwrap().items()[0];
    assert!(matches!(Ordinary::read(&item, 25, &mut Meter::new(1 << 30)), Err(Error::Limit(_))));
    assert_eq!(Ordinary::read(&item, 26, &mut Meter::new(100)), Err(Error::WorkLimit));
}

#[test]
fn other_packings_are_read() {
    // Of 7-Zip 25.01, of Python 3.14, and the last one by hand: all of one text.
    let files: [(u16, &[u8]); 5] = [
        (9, include_bytes!("packed/deflate64.bin")),
        (12, include_bytes!("packed/bzip2.bin")),
        (14, include_bytes!("packed/lzma.bin")),
        (93, include_bytes!("packed/zstd.bin")),
        (95, include_bytes!("packed/xz.bin")),
    ];
    for (method, data) in files {
        let archive = open(data).unwrap();
        let item = archive.items()[0];
        assert_eq!((item.method(), item.oddities().is_none()), (method, true));
        let own = read(&item).unwrap();
        assert!(own.len() == 5000 && own.starts_with(b"line\nline\n"), "{method}");
        // One byte of the middle changed: it is found.
        let mut harmed = data.to_vec();
        harmed[data.len() / 2] ^= 4;
        let archive = open(&harmed).unwrap();
        assert!(matches!(read(&archive.items()[0]), Err(Error::Damaged(_))), "{method}");
        // Data behind the end: a byte more is said to be packed.
        if matches!(method, 9 | 12 | 93) {
            let directory = data.windows(4).rposition(|own| own == b"PK\x01\x02").unwrap();
            let mut more = data.to_vec();
            more[directory + 20] += 1;
            more[18] += 1;
            more.insert(directory, 1);
            let end = more.len() - 6;
            let old = u32::from_le_bytes(more[end..end + 4].try_into().unwrap());
            more[end..end + 4].copy_from_slice(&(old + 1).to_le_bytes());
            let archive = open(&more).unwrap();
            let wanted = Err(Error::Damaged("something lies behind its packed data"));
            assert_eq!(read(&archive.items()[0]), wanted, "{method}");
        }
        // And limits hold.
        let at = |limit, work| Ordinary::read(&item, limit, &mut Meter::new(work));
        assert!(matches!(at(4999, 1 << 30), Err(Error::Limit(_))), "{method}");
        assert_eq!(at(5000, 20_250), Err(Error::WorkLimit), "{method}");
    }
}

#[test]
fn names_and_where_they_lead() {
    use Oddity::{Backslash, Control, LeadsOutside, OddPart};
    let cases: [(&[u8], &[Oddity], Option<&str>); 21] = [
        (b"a/b.txt", &[], Some("a/b.txt")),
        ("caf\u{e9}/\u{524d}".as_bytes(), &[], Some("caf\u{e9}/\u{524d}")),
        // The same of a PC: no UTF-8.
        (b"caf\x82", &[], Some("caf\u{e9}")),
        (
            b"\x80\x9f\xa0\xbf\xc0\xdf\xe0\xfe\xff",
            &[],
            Some("\u{c7}\u{192}\u{e1}\u{2510}\u{2514}\u{2580}\u{3b1}\u{25a0}\u{a0}"),
        ),
        (b"a\\b", &[Backslash], Some("a/b")),
        (b"../a", &[LeadsOutside, OddPart], None),
        (b"a/../../b", &[LeadsOutside, OddPart], None),
        (b"a\\..\\b", &[Backslash, LeadsOutside, OddPart], None),
        (b"..", &[LeadsOutside, OddPart], None),
        (b"/etc/passwd", &[LeadsOutside, OddPart], None),
        (b"\\\\host\\share", &[Backslash, LeadsOutside, OddPart], None),
        (b"C:/x", &[LeadsOutside], None),
        (b"c:x", &[LeadsOutside], None),
        (b"a\0b", &[Control], None),
        (b"caf\x82\x1b", &[Control], None),
        ("a\u{85}".as_bytes(), &[Control], None),
        (b"./a//b/", &[OddPart], Some("a/b")),
        (b"a. /b", &[OddPart], Some("a. /b")),
        (b"...", &[OddPart], Some("...")),
        (b".", &[OddPart], None),
        (b"", &[OddPart], None),
    ];
    for (name, wanted, path) in cases {
        let mut f = stored("x", b"");
        f.name = name.to_vec();
        let data = zip(&[f]);
        assert_eq!(odd(&data).1, [wanted], "{name:?}");
        let found = open(&data).unwrap().items()[0].path().unwrap();
        assert_eq!(found.as_deref(), path, "{name:?}");
    }
}

#[test]
fn names_that_are_one() {
    let found =
        |names: &[&str]| odd(&zip(&names.iter().map(|n| stored(n, b"")).collect::<Vec<_>>())).1;
    let same = vec![Oddity::SameName];
    assert_eq!(found(&["a", "b", "A"]), [same.clone(), vec![], same.clone()]);
    assert_eq!(found(&["a/", "b", "a"]), [same.clone(), vec![], same.clone()]);
    assert_eq!(found(&["a/b", "x", "a//B"])[0], same);
    assert_eq!(found(&["a/b", "a!", "a"]), [vec![], vec![], vec![Oddity::FileAndFolder]]);
    assert_eq!(found(&["a/b", "a!", "a/", "ab"]), [const { vec![] }; 4]);
}

#[test]
fn extra_fields_that_are_read() {
    let mut f = file("caf?", TEXT);
    let second =
        |sum: u32| extra(0x7075, &[&[1][..], &sum.to_le_bytes(), "caf\u{e9}".as_bytes()].concat());
    f.extra[1] =
        [extra(0x9901, b"?"), second(crc32(b"caf?")), extra(0x5455, &[1, 0x15, 0xCD, 0x5B, 7])]
            .concat();
    let data = zip(&[f.clone()]);
    let archive = open(&data).unwrap();
    let item = archive.items()[0];
    assert_eq!((item.name().unwrap().as_str(), item.raw_name()), ("caf\u{e9}", &b"caf?"[..]));
    assert_eq!((item.seconds(), item.oddities().is_none()), (Some(123_456_789), true));
    // A second name that is left from another.
    f.extra[1] = second(7);
    let data = zip(&[f.clone()]);
    assert_eq!(odd(&data).1, [[Oddity::Extra]]);
    assert_eq!(open(&data).unwrap().items()[0].name().unwrap(), "caf?");
    f.extra[1] = vec![1, 0, 9, 0, 0];
    assert_eq!(odd(&zip(&[f])).1, [[Oddity::Extra]]);
    // Sizes in 64 bits.
    let mut long = file("a", TEXT);
    let packed = long.packed.len() as u64;
    long.second = (20..28).map(|i| (i, 0xFF)).collect();
    long.extra[1] = extra(1, &[26u64.to_le_bytes(), packed.to_le_bytes()].concat());
    let data = zip(&[long.clone()]);
    assert_eq!(odd(&data).1, [[]]);
    let archive = open(&data).unwrap();
    assert_eq!((archive.items()[0].size(), archive.items()[0].packed_size()), (26, packed));
    assert_eq!(read(&archive.items()[0]).unwrap(), TEXT);
    long.extra[1] = extra(1, &26u64.to_le_bytes());
    assert!(odd(&zip(&[long])).1[0].contains(&Oddity::Extra));
}

#[test]
fn what_an_entry_is() {
    let mut dated = stored("dated", b"");
    // 1999-12-31, 23:59:58; and a folder by the mark of MS-DOS.
    dated.second = vec![(12, 0x7D), (13, 0xBF), (14, 0x9F), (15, 0x27), (38, 0x10)];
    let commented = File { comment: b"said".to_vec(), ..stored("c", b"") };
    let data = zip(&[
        unix("run", TEXT, 0o100_755),
        unix("link", b"../../etc", 0o120_777),
        unix("pipe", b"", 0o010_644),
        unix("folder", b"", 0o040_700),
        dated,
        commented,
    ]);
    let archive = open(&data).unwrap();
    let kinds: Vec<Kind> = archive.items().iter().map(Item::kind).collect();
    assert_eq!(
        kinds,
        [Kind::File, Kind::Link, Kind::Special, Kind::Folder, Kind::Folder, Kind::File]
    );
    let may: Vec<Option<u16>> = archive.items().iter().map(Item::permissions).collect();
    assert_eq!(may, [Some(0o755), Some(0o777), Some(0o644), Some(0o700), None, None]);
    assert_eq!(read(&archive.items()[1]).unwrap(), b"../../etc");
    let t = archive.items()[4].time();
    assert_eq!((t.year, t.month, t.day, t.hour, t.minute, t.second), (1999, 12, 31, 23, 59, 58));
    assert_eq!(archive.items()[5].comment(), b"said");
}

#[test]
fn work_is_charged_before_it_is_done() {
    let files: Vec<File> =
        (0..2000).map(|i| stored(&format!("{}{i:04}", "n".repeat(500)), b"")).collect();
    let data = zip(&files);
    let mut meter = Meter::new(u64::MAX);
    Ordinary::open(&data, &mut meter).unwrap();
    let all = meter.used();
    // Each name is read in two places and compared some 50 times.
    assert!(all > 2000 * 500 * 50, "{all}");
    for allowed in [0, 100_000, all / 2, all - 1] {
        let mut meter = Meter::new(allowed);
        assert_eq!(Ordinary::open(&data, &mut meter).unwrap_err(), Error::WorkLimit);
        assert_eq!(meter.used(), allowed);
    }
}
