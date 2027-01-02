//! Archives of 7-Zip 25.01, whole and harmed, with one content packed in many ways.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "tests: a failure is a panic, and the numbers are the tests' own"
)]

use paranoid_7z::{Error, Kind, Limits, Oddity, SevenZip};

/// What the tests allow: more than any of them needs.
const ENOUGH: Limits = Limits { max_output: 1 << 24, max_work: 1 << 32 };

static PLAIN_HEAD: &[u8] = include_bytes!("plainhead.bin");
static BLOCKS: &[u8] = include_bytes!("blocks.bin");

/// Words by a small generator, as the files were made of: they pack well, and not by one rule alone.
fn text(len: usize) -> Vec<u8> {
    const WORDS: [&[u8]; 8] =
        [b"hello", b"paranoid", b"a", b"of the", b"\xFF\xFE", b"12", b"line\n", b"window "];
    let (mut state, mut out) = (1u32, Vec::new());
    while out.len() < len {
        state = next(state);
        out.extend(WORDS[(state >> 16 & 7) as usize]);
        if (state >> 20).trailing_zeros() >= 4 {
            out.push((state >> 8 & 255) as u8);
        }
    }
    out.truncate(len);
    out
}

/// The generator of the C standard's example.
fn next(state: u32) -> u32 {
    state.wrapping_mul(1_103_515_245).wrapping_add(12345) & 0x7FFF_FFFF
}

/// All names with their kinds and contents.
fn all(data: &[u8]) -> Result<Vec<(String, Kind, Vec<u8>)>, Error> {
    let archive = SevenZip::open(data, ENOUGH)?;
    let blocks: Vec<_> = (0..archive.blocks()).map(|at| archive.block(at, ENOUGH)).collect();
    let item = |item: paranoid_7z::Item<'_>| {
        let data = match item.block() {
            Some(at) => match blocks[at].problem {
                Some(problem) => return Err(problem),
                None => item.cut(&blocks[at].data)?.to_vec(),
            },
            None => Vec::new(),
        };
        if u64::try_from(data.len()) != Ok(item.size()) {
            return Err(Error::Sum);
        }
        Ok((item.name().to_owned(), item.kind(), data))
    };
    archive.items().map(item).collect()
}

#[test]
fn files_packed_in_many_ways() {
    let wanted = [
        ("a.txt", Kind::File, text(5000)),
        ("empty", Kind::File, vec![]),
        ("hollow", Kind::Folder, vec![]),
        ("link", Kind::Link, b"a.txt".to_vec()),
        ("sub", Kind::Folder, vec![]),
        ("sub/b \u{e4}\u{4e2d}.txt", Kind::File, text(300)),
    ];
    let ways: [&[u8]; 10] = [
        include_bytes!("lzma.bin"),
        include_bytes!("lzma2.bin"),
        include_bytes!("deflate.bin"),
        include_bytes!("deflate64.bin"),
        include_bytes!("ppmd.bin"),
        include_bytes!("bzip2.bin"),
        include_bytes!("copy.bin"),
        include_bytes!("delta.bin"),
        PLAIN_HEAD,
        BLOCKS,
    ];
    for (i, way) in ways.iter().enumerate() {
        let mut own = all(way).unwrap();
        own.sort_by(|a, b| a.0.cmp(&b.0));
        let own: Vec<_> =
            own.iter().map(|(name, kind, data)| (name.as_str(), *kind, data.clone())).collect();
        assert!(own == wanted, "{i}");
        let archive = SevenZip::open(way, ENOUGH).unwrap();
        let first = archive.items().find(|item| item.name() == "a.txt").unwrap();
        assert_eq!((first.seconds(), first.permissions()), (Some(1_600_000_000), Some(0o640)));
        assert!(
            archive.items().all(
                |item| item.oddities().is_none() && item.path().as_deref() == Some(item.name())
            )
        );
    }
    assert_eq!(SevenZip::open(BLOCKS, ENOUGH).unwrap().blocks(), 3);
}

#[test]
fn four_parts_of_one_program() {
    let own = all(include_bytes!("bcj2.bin")).unwrap();
    assert!(
        own.len() == 2 && own.iter().any(|(name, _, data)| name == "a.txt" && *data == text(5000))
    );
}

#[test]
fn what_is_not_read_is_told() {
    let archive = SevenZip::open(include_bytes!("aes.bin"), ENOUGH).unwrap();
    let wanted = Some(Error::Unsupported("encryption"));
    assert!((0..archive.blocks()).any(|at| archive.block(at, ENOUGH).problem == wanted));
    for none in [&b""[..], b"7z\xBC\xAF", b"PK\x03\x04abcdefghijklmnopqrstuvwxyzabcdef"] {
        assert_eq!(SevenZip::open(none, ENOUGH).unwrap_err(), Error::NotSevenZip);
    }
}

/// An archive of this head, and this packed data before it.
fn archive(packed: &[u8], head: &[u8]) -> Vec<u8> {
    let sum = |data: &[u8]| paranoid_inflate::crc32(&[data]).to_le_bytes();
    let begin =
        [&(packed.len() as u64).to_le_bytes()[..], &(head.len() as u64).to_le_bytes(), &sum(head)]
            .concat();
    [&b"7z\xBC\xAF\x27\x1C\0\x04"[..], &sum(&begin), &begin, packed, head].concat()
}

/// Names as they stand in a head.
fn names(all: &[&str]) -> Vec<u8> {
    let units =
        all.iter().flat_map(|name| name.encode_utf16().chain([0])).flat_map(u16::to_le_bytes);
    let own: Vec<u8> = [0].into_iter().chain(units).collect();
    [&[17, own.len() as u8][..], &own].concat()
}

/// The head of an archive of `all`, one block for `packed` bytes that are as they are, cut into `sizes` bytes.
fn head(packed: u8, sizes: &[u8], all: &[&str]) -> Vec<u8> {
    let (last, others) = sizes.split_last().unwrap();
    let begin = [
        1,
        4,
        6,
        0,
        1,
        9,
        packed,
        0,
        7,
        11,
        1,
        0,
        1,
        1,
        0,
        12,
        others.iter().sum::<u8>() + last,
        0,
        8,
        13,
        sizes.len() as u8,
        9,
    ];
    [&begin[..], others, &[0, 0, 5, all.len() as u8], &names(all), &[0, 0]].concat()
}

#[test]
fn heads_by_hand() {
    let name = |names: &[&str]| archive(b"abcdef", &head(6, &[1, 2, 3], names));
    let own = all(&name(&["x", "y", "z"])).unwrap();
    assert_eq!(own.iter().map(|one| &one.2[..]).collect::<Vec<_>>(), [&b"a"[..], b"bc", b"def"]);
    // Nobody can say whether they are right, and their names are odd.
    let data = name(&["../x", "Y", "y/b"]);
    let odd: Vec<Vec<Oddity>> = SevenZip::open(&data, ENOUGH)
        .unwrap()
        .items()
        .map(|item| item.oddities().iter().collect())
        .collect();
    assert_eq!(
        odd,
        [
            vec![Oddity::NoSum, Oddity::LeadsOutside, Oddity::OddPart],
            vec![Oddity::NoSum, Oddity::FileAndFolder],
            vec![Oddity::NoSum]
        ]
    );
    let data = name(&["a", "b\\c", "A"]);
    let odd: Vec<Vec<Oddity>> = SevenZip::open(&data, ENOUGH)
        .unwrap()
        .items()
        .map(|item| item.oddities().iter().collect())
        .collect();
    assert_eq!(
        odd,
        [
            vec![Oddity::NoSum, Oddity::SameName],
            vec![Oddity::NoSum, Oddity::Backslash],
            vec![Oddity::NoSum, Oddity::SameName]
        ]
    );
    // Fewer files than pieces, and more; pieces that are more than all; more packed data than there is.
    for (packed, sizes, names) in
        [(6, &[1, 2, 3][..], &["x", "y"][..]), (6, &[6], &["x", "y"]), (127, &[6], &["x"])]
    {
        assert!(all(&archive(b"abcdef", &head(packed, sizes, names))).is_err());
    }
    let mut more = head(6, &[1, 2, 3], &["x", "y", "z"]);
    more[22] = 7;
    assert_eq!(
        all(&archive(b"abcdef", &more)).unwrap_err(),
        Error::Damaged("how folders are cut into files")
    );
}

#[test]
fn steps_that_go_round() {
    // Three steps of differences. Which leads to which: one behind the other, and then two ways that make a ring, or use one twice.
    let steps = |joined: [u8; 4]| {
        let begin = [1, 4, 6, 0, 1, 9, 3, 0, 7, 11, 1, 0, 3];
        let step = [0x21, 3, 1, 0].repeat(3);
        let end = [12, 3, 3, 3, 0, 0, 5, 1];
        archive(&[1, 1, 1], &[&begin[..], &step, &joined, &end, &names(&["x"]), &[0, 0]].concat())
    };
    assert_eq!(all(&steps([0, 1, 1, 2])).unwrap()[0].2, [1, 4, 10]);
    for joined in [[0, 1, 1, 1], [0, 1, 0, 2], [0, 1, 3, 2], [0, 3, 1, 2]] {
        assert_eq!(
            all(&steps(joined)).unwrap_err(),
            Error::Damaged("the steps of a folder"),
            "{joined:?}"
        );
    }
    // A ring apart from the last step: it is never reached, and its input is never packed data.
    assert_eq!(all(&steps([0, 1, 1, 0])).map(|own| own[0].2.clone()), Ok(vec![1, 2, 3]));
}

#[test]
fn harm_is_found() {
    let whole = all(PLAIN_HEAD).unwrap();
    for len in 6..PLAIN_HEAD.len() {
        assert_eq!(
            SevenZip::open(&PLAIN_HEAD[..len], ENOUGH).unwrap_err(),
            Error::CutShort,
            "{len}"
        );
    }
    for at in 0..PLAIN_HEAD.len() {
        let mut harmed = PLAIN_HEAD.to_vec();
        harmed[at] ^= 1;
        // (The seventh byte but one is a version that means nothing.)
        assert!(at == 7 || all(&harmed).is_err(), "{at}");
    }
    // The same with the sums put right: nothing panics, and what is given is the same or something else.
    let from = 32 + u64::from_le_bytes(PLAIN_HEAD[12..20].try_into().unwrap()) as usize;
    let mut same = 0;
    for at in from..PLAIN_HEAD.len() {
        for bit in 0..8 {
            let mut head = PLAIN_HEAD[from..].to_vec();
            head[at - from] ^= 1 << bit;
            same += usize::from(
                all(&archive(&PLAIN_HEAD[32..from], &head)).is_ok_and(|own| own == whole),
            );
        }
    }
    // (Times, rights, and sums of what is packed.)
    assert!(same < 700, "{same}");
}

#[test]
fn limits_hold() {
    let spent = SevenZip::open(PLAIN_HEAD, ENOUGH).unwrap().spent();
    for max_work in [0, 100, spent / 2, spent - 1] {
        assert_eq!(
            SevenZip::open(PLAIN_HEAD, Limits { max_work, ..ENOUGH }).unwrap_err(),
            Error::WorkLimit
        );
    }
    let archive = SevenZip::open(PLAIN_HEAD, Limits { max_work: spent, ..ENOUGH }).unwrap();
    let size = archive.block_size(0).and_then(|size| usize::try_from(size).ok()).unwrap();
    assert_eq!(
        archive.block(0, Limits { max_output: size - 1, ..ENOUGH }).problem,
        Some(Error::Limit)
    );
    let whole = archive.block(0, Limits { max_output: size, ..ENOUGH });
    assert_eq!((whole.problem, whole.data.len()), (None, size));
    assert_eq!(
        archive.block(0, Limits { max_work: whole.spent - 1, ..ENOUGH }).problem,
        Some(Error::WorkLimit)
    );
    assert!(archive.block(9, ENOUGH).problem.is_some());
}
