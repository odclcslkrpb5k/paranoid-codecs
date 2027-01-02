//! Archives made for the purpose: each form there is, and each oddity in a file that has just that one.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "tests: a failure is a panic, and the numbers are the tests' own"
)]

use paranoid_tar::{Error, Kind, Oddity, Tar};

/// What the tests allow: more than any of them needs.
const ENOUGH: u64 = 1 << 30;

/// A head, to be changed and then sealed.
struct Head([u8; 512]);

impl Head {
    fn new(name: &str, mark: u8, size: usize) -> Self {
        let mut out = Self([0; 512]);
        out = out
            .put(0, name.as_bytes())
            .put(100, b"0000644\0")
            .put(108, b"0001750\0")
            .put(116, b"0001751\0");
        out.put(124, format!("{size:011o}\0").as_bytes())
            .put(136, b"07256746425\0")
            .put(156, &[mark])
            .put(257, b"ustar\x0000")
    }

    fn put(mut self, at: usize, bytes: &[u8]) -> Self {
        self.0[at..at + bytes.len()].copy_from_slice(bytes);
        self
    }

    /// With its sum, and its data behind it.
    fn seal(self, data: &[u8]) -> Vec<u8> {
        let this = self.put(148, b"        ");
        let sum: u32 = this.0.iter().map(|&b| u32::from(b)).sum();
        filled(&this.put(148, format!("{sum:06o}\0 ").as_bytes()).0, data)
    }
}

fn filled(head: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = [head, data].concat();
    out.resize(out.len().next_multiple_of(512), 0);
    out
}

fn entry(name: &str, mark: u8, data: &[u8]) -> Vec<u8> {
    Head::new(name, mark, data.len()).seal(data)
}

/// One line of pax, with its own length.
fn line(key: &str, value: &str) -> String {
    let rest = format!(" {key}={value}\n");
    let len = (1..100_000)
        .map(|n| n + rest.len())
        .find(|len| len.to_string().len() + rest.len() == *len)
        .unwrap();
    format!("{len}{rest}")
}

/// What is said before an entry (`x`) or for all (`g`).
fn said(mark: u8, lines: &[(&str, &str)]) -> Vec<u8> {
    let all: String = lines.iter().map(|(key, value)| line(key, value)).collect();
    entry("pax", mark, all.as_bytes())
}

/// An archive of these, with its end.
fn tar(parts: &[Vec<u8>]) -> Vec<u8> {
    [&parts.concat()[..], &[0; 1024]].concat()
}

/// What is odd: of the archive, and of each entry.
fn odd(data: &[u8]) -> (Vec<Oddity>, Vec<Vec<Oddity>>) {
    let tar = Tar::open(data, ENOUGH).unwrap();
    let of_items = tar.items().iter().map(|item| item.oddities().iter().collect()).collect();
    (tar.oddities().iter().collect(), of_items)
}

fn names(data: &[u8]) -> Vec<String> {
    Tar::open(data, ENOUGH).unwrap().items().iter().map(|item| item.name().unwrap()).collect()
}

#[test]
fn what_most_archives_have() {
    let data = tar(&[
        entry("./", b'5', b""),
        entry("./a", b'0', b"hello"),
        Head::new("link", b'2', 0).put(157, b"../a").seal(b""),
        Head::new("again", b'1', 0).put(157, b"./a").seal(b""),
        entry("pipe", b'6', b""),
        Head::new("long", b'0', 512).put(345, b"in/front").seal(&[7; 512]),
        entry("label", b'V', b""),
        // As in the seventies.
        Head::new("old/", 0, 0).put(257, &[0; 8]).seal(b""),
    ]);
    assert_eq!(odd(&data), (vec![], vec![vec![]; 8]));
    let tar = Tar::open(&data, ENOUGH).unwrap();
    let kinds: Vec<Kind> = tar.items().iter().map(paranoid_tar::Item::kind).collect();
    let wanted = [
        Kind::Folder,
        Kind::File,
        Kind::Link,
        Kind::HardLink,
        Kind::Special,
        Kind::File,
        Kind::Other,
        Kind::Folder,
    ];
    assert_eq!(kinds, wanted);
    assert_eq!(
        names(&data),
        ["./", "./a", "link", "again", "pipe", "in/front/long", "label", "old/"]
    );
    let paths: Vec<_> = tar.items().iter().map(|item| item.path().unwrap()).collect();
    assert_eq!(
        (paths[0].as_deref(), paths[1].as_deref(), paths[7].as_deref()),
        (None, Some("a"), Some("old"))
    );
    let file = tar.items()[1];
    assert_eq!((file.data().unwrap(), file.size()), (&b"hello"[..], 5));
    assert_eq!(
        (file.permissions(), file.owners(), file.seconds()),
        (0o644, [1000, 1001], 0o7_256_746_425)
    );
    assert_eq!(
        (tar.items()[2].target(), tar.items()[3].target(), file.target()),
        (&b"../a"[..], &b"./a"[..], &b""[..])
    );
    assert_eq!(tar.items()[5].data().unwrap(), [7; 512]);
    assert!(tar.spent() > 0);
    // Nothing in it, and no archive.
    assert_eq!(odd(&[0; 1024]), (vec![], vec![]));
    for none in [&b""[..], &[0; 511], &[1; 512]] {
        assert!(
            Tar::open(none, ENOUGH)
                .map_or_else(|e| e == Error::NotATar, |tar| tar.items().is_empty())
        );
    }
    assert_eq!(Tar::open(&[1; 512], ENOUGH).unwrap_err(), Error::NotATar);
}

#[test]
fn long_names_of_gnu_and_pax() {
    let long = "n".repeat(300);
    let gnu = tar(&[
        entry("././@LongLink", b'L', format!("{long}\0").as_bytes()),
        entry("././@LongLink", b'K', b"far\0"),
        entry("nnn", b'2', b""),
        entry("next", b'0', b""),
    ]);
    assert_eq!(names(&gnu), [long.as_str(), "next"]);
    assert_eq!(Tar::open(&gnu, ENOUGH).unwrap().items()[0].target(), b"far");
    let pax = tar(&[
        said(b'g', &[("uid", "7"), ("comment", "of git")]),
        said(
            b'x',
            &[("path", &long), ("mtime", "-1.5"), ("gid", "4294967296"), ("linkpath", "x=y")],
        ),
        entry("short", b'2', b""),
        said(b'x', &[("path", "no"), ("path", ""), ("uid", "8"), ("mtime", "9.75")]),
        entry("next", b'0', b""),
    ]);
    assert_eq!((names(&pax), odd(&pax)), (vec![long, "next".into()], (vec![], vec![vec![]; 2])));
    let tar = Tar::open(&pax, ENOUGH).unwrap();
    let [a, b] = tar.items() else { panic!("two") };
    assert_eq!((a.owners(), a.seconds(), a.target()), ([7, 1 << 32], -2, &b"x=y"[..]));
    assert_eq!((b.owners(), b.seconds()), ([8, 1001], 9));
}

#[test]
fn a_size_that_is_said_before_an_entry_counts_for_what_follows() {
    // In the data of the first stands what looks like an entry. One who goes by the head's size of 0 would find it.
    let inner = entry("hidden", b'0', b"");
    let data = tar(&[
        said(b'x', &[("size", "512")]),
        Head::new("a", b'0', 0).seal(&inner),
        entry("b", b'0', b""),
    ]);
    assert_eq!(
        (names(&data), odd(&data)),
        (vec!["a".into(), "b".into()], (vec![], vec![vec![]; 2]))
    );
    assert_eq!(Tar::open(&data, ENOUGH).unwrap().items()[0].data().unwrap(), inner);
    // A head between the two has its own size, and the one before it is still for the entry.
    let between = entry("././@LongLink", b'L', b"name\0");
    let data = tar(&[
        said(b'x', &[("size", "512")]),
        between,
        Head::new("a", b'0', 0).seal(&inner),
        entry("b", b'0', b""),
    ]);
    assert_eq!(names(&data), ["name", "b"]);
    let data = tar(&[
        said(b'x', &[("size", "512")]),
        Head::new("a", b'0', 5).seal(&inner),
        entry("b", b'0', b""),
    ]);
    assert_eq!(
        (names(&data), odd(&data).1),
        (vec!["a".into(), "b".into()], vec![vec![Oddity::TwoSizes], vec![]])
    );
    // One that is no number, and one for all.
    let data = tar(&[entry("z", b'0', b""), said(b'x', &[("size", "5x")]), entry("a", b'0', b"")]);
    assert_eq!((names(&data), odd(&data).0), (vec!["z".into()], vec![Oddity::Broken]));
    let data = tar(&[
        said(b'g', &[("size", "512"), ("path", "all")]),
        entry("a", b'0', b""),
        entry("b", b'0', b""),
    ]);
    assert_eq!((names(&data), odd(&data).0), (vec!["a".into(), "b".into()], vec![Oddity::ForAll]));
}

#[test]
fn numbers_of_many_kinds() {
    let big = |head: Head| {
        head.put(124, &[0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 1])
            .put(136, &[0xFF; 12])
            .put(108, b"  17 \0\0\0")
    };
    let data = tar(&[big(Head::new("a", b'0', 0)).seal(&[5; 513]), entry("b", b'0', b"")]);
    let tar_ = Tar::open(&data, ENOUGH).unwrap();
    let a = tar_.items()[0];
    assert_eq!(
        (a.size(), a.seconds(), a.owners()[0], a.oddities().is_none()),
        (513, -1, 0o17, true)
    );
    assert_eq!(names(&data), ["a", "b"]);
    for (at, bytes) in [(100, &b"8"[..]), (108, b"-1"), (116, &[0xFF; 8]), (136, b"12 3")] {
        let data = tar(&[Head::new("a", b'0', 0).put(at, bytes).seal(b"")]);
        assert_eq!(odd(&data), (vec![], vec![vec![Oddity::Number]]), "{at}");
    }
    for bytes in [&b"x"[..], &[0xFF; 12], &[0xBF; 12]] {
        let data = tar(&[entry("z", b'0', b""), Head::new("a", b'0', 0).put(124, bytes).seal(b"")]);
        assert_eq!(odd(&data), (vec![Oddity::Broken], vec![vec![]]));
    }
    for lines in [
        "5 a=b\n",
        "99 path=b\n",
        "x path=b\n",
        "7 a=bcd",
        "6 abc\n",
        "10 uid=-1\n",
        "13 mtime=1.x\n",
    ] {
        let data = tar(&[entry("pax", b'x', lines.as_bytes()), entry("a", b'0', b"")]);
        assert_eq!(odd(&data), (vec![], vec![vec![Oddity::Number]]), "{lines}");
    }
}

#[test]
fn sums_with_signs_and_wrong_ones() {
    // The sum as some programs of old had it, in which a byte above 127 is below zero.
    let head = Head::new("caf\u{e9}", b'0', 0).put(148, b"        ");
    let sum: i32 = head.0.iter().map(|&b| i32::from(b.cast_signed())).sum();
    let old = head.put(148, format!("{sum:06o}\0 ").as_bytes()).0.to_vec();
    assert_eq!(names(&tar(&[old])), ["caf\u{e9}"]);
    let mut data = tar(&[entry("a", b'0', b"x"), entry("b", b'0', b"y")]);
    data[1024] = b'c';
    assert_eq!((names(&data), odd(&data).0), (vec!["a".into()], vec![Oddity::Broken]));
    data[0] = b'c';
    assert_eq!(Tar::open(&data, ENOUGH).unwrap_err(), Error::NotATar);
}

#[test]
fn ends_of_all_kinds() {
    let whole = tar(&[entry("a", b'0', &[1; 600])]);
    let no_end = &whole[..1536];
    assert_eq!(odd(no_end), (vec![Oddity::NoEnd], vec![vec![]]));
    // Without what fills the last block, all of the data is there.
    assert_eq!(odd(&whole[..1112]), (vec![Oddity::NoEnd], vec![vec![]]));
    let cut = Tar::open(&whole[..1111], ENOUGH).unwrap();
    assert_eq!((cut.items()[0].data(), cut.items()[0].size()), (Err(Error::CutShort), 600));
    assert!(cut.oddities().has(Oddity::NoEnd) && cut.items()[0].oddities().has(Oddity::CutShort));
    let behind = [&whole[..], b"x"].concat();
    assert_eq!(odd(&behind), (vec![Oddity::Behind], vec![vec![]]));
    assert_eq!(odd(&[&whole[..], &[0; 9000]].concat()), (vec![], vec![vec![]]));
    // What is said before an entry, and then nothing.
    let said = said(b'x', &[("path", "a")]);
    assert_eq!(odd(&said[..530]), (vec![Oddity::NoEnd], vec![]));
}

#[test]
fn what_is_not_read() {
    for data in [
        tar(&[entry("a", b'S', b"12345")]),
        tar(&[entry("a", b'M', b"12345")]),
        tar(&[said(b'x', &[("GNU.sparse.major", "1")]), entry("a", b'0', b"12345")]),
    ] {
        assert_eq!(odd(&data), (vec![], vec![vec![Oddity::Sparse]]));
        assert!(matches!(
            Tar::open(&data, ENOUGH).unwrap().items()[0].data(),
            Err(Error::Unsupported(_))
        ));
    }
    // Two blocks more of where the holes are, between the head and the data.
    let mut many = entry("a", b'S', b"12345");
    many[482] = 1;
    many[148..156].fill(b' ');
    let sum: u32 = many[..512].iter().map(|&b| u32::from(b)).sum();
    many[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let (mut first, last) = ([7; 512], [0; 512]);
    first[505..].fill(0);
    many.splice(512..512, [first, last].concat());
    let data = tar(&[many, entry("b", b'0', b"1")]);
    assert_eq!(
        (names(&data), odd(&data).1),
        (vec!["a".into(), "b".into()], vec![vec![Oddity::Sparse], vec![]])
    );
    // A folder with a size: the next head follows at once.
    let data = tar(&[Head::new("d", b'5', 512).seal(b""), entry("a", b'0', b"")]);
    assert_eq!(
        (names(&data), odd(&data).1[0].clone()),
        (vec!["d".into(), "a".into()], vec![Oddity::SizeWithoutData])
    );
}

#[test]
fn names_that_are_odd() {
    use Oddity::{Backslash, Control, FileAndFolder, LeadsOutside, NotText, OddPart, SameName};
    let of = |name: &[u8]| {
        let data = tar(&[Head::new("", b'0', 0).put(0, name).seal(b"")]);
        let path = Tar::open(&data, ENOUGH).unwrap().items()[0].path().unwrap();
        (odd(&data).1.concat(), path)
    };
    assert_eq!(of(b"a\\x2db"), (vec![Backslash], Some("a\\x2db".into())));
    assert_eq!(of(b"../a"), (vec![LeadsOutside, OddPart], None));
    assert_eq!(of(b"/a"), (vec![LeadsOutside, OddPart], None));
    assert_eq!(of(b"..\\a"), (vec![Backslash, LeadsOutside, OddPart], None));
    assert_eq!(of(b"a\nb"), (vec![Control], None));
    assert_eq!(of(b"caf\xE9"), (vec![NotText], Some("caf\u{FFFD}".into())));
    assert_eq!(of(b"a//b"), (vec![OddPart], Some("a/b".into())));
    assert_eq!(of(b"././a"), (vec![OddPart], Some("a".into())));
    assert_eq!(of(b""), (vec![OddPart], None));
    let many = |names: &[&str]| {
        odd(&tar(&names.iter().map(|n| entry(n, b'0', b"")).collect::<Vec<_>>())).1
    };
    assert_eq!(many(&["a", "b", "./A"]), [vec![SameName], vec![], vec![SameName]]);
    assert_eq!(many(&["a/b", "a", "ab"]), [vec![], vec![FileAndFolder], vec![]]);
    assert_eq!(many(&["a/b", "a/", "ab"]), [const { vec![] }; 3]);
}

#[test]
fn work_is_charged_before_it_is_done() {
    let long = "n".repeat(5000);
    let parts: Vec<Vec<u8>> = (0..300)
        .flat_map(|i| [said(b'x', &[("path", &format!("{long}{i}"))]), entry("a", b'0', b"")])
        .collect();
    let data = tar(&parts);
    let all = Tar::open(&data, ENOUGH).unwrap().spent();
    // Each name is compared some 40 times.
    assert!(all > 300 * 5000 * 40, "{all}");
    for allowed in [0, 100_000, all / 2, all - 1] {
        assert_eq!(Tar::open(&data, allowed).unwrap_err(), Error::WorkLimit);
    }
    assert!(Tar::open(&data, all).is_ok());
    // A head costs something, however little is in it.
    let small = tar(&vec![entry("a", b'0', b""); 300]);
    assert!(Tar::open(&small, ENOUGH).unwrap().spent() > 300 * 1500);
}
