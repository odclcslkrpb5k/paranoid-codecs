//! Files of `gzip` itself and of Python, whole and harmed.

#![expect(
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "tests: a failure is a panic, and the numbers are the tests' own"
)]

use paranoid_gzip::{Error, Limits, Unpacked, unpack};

/// What the tests allow: more than any of them needs.
const ENOUGH: Limits = Limits { max_output: 1 << 24, max_work: 1 << 30 };

/// A member with these flags, and after its head these bytes; its data is `text`.
fn member(flags: u8, extra: &[u8], text: &[u8]) -> Vec<u8> {
    let mut out = [&[0x1F, 0x8B, 8, flags, 0, 0, 0, 0, 0, 3][..], extra].concat();
    if flags & 2 != 0 {
        let sum = paranoid_inflate::crc32(&[&out]);
        out.extend(&sum.to_le_bytes()[..2]);
    }
    out.extend(miniz_oxide::deflate::compress_to_vec(text, 6));
    out.extend(paranoid_inflate::crc32(&[text]).to_le_bytes());
    out.extend((text.len() as u32).to_le_bytes());
    out
}

fn open(data: &[u8]) -> Unpacked {
    unpack(data, ENOUGH)
}

#[test]
fn heads_of_all_kinds() {
    let all = [&[3, 0][..], b"abc", b"name\0", b"remark\0"].concat();
    for (flags, extra) in [
        (0, &b""[..]),
        (1, b""),
        (2, b""),
        (4, &[2, 0, 0, 7]),
        (8, b"name\0"),
        (16, b"\0"),
        (31, &all),
    ] {
        let out = open(&member(flags, extra, b"hello, hello"));
        assert_eq!(
            (out.data.as_slice(), out.problem, out.members, out.behind),
            (&b"hello, hello"[..], None, 1, 0),
            "{flags}"
        );
    }
    for bit in [32, 64, 128] {
        assert_eq!(open(&member(bit, b"", b"x")).problem, Some(Error::Head));
    }
    let mut wrong = member(2, b"", b"x");
    wrong[10] ^= 1;
    assert_eq!(open(&wrong).problem, Some(Error::Head));
    for none in [&b""[..], b"\x1F\x8B", b"\x1F\x8B\x07", b"PK"] {
        assert_eq!(open(none).problem, Some(Error::NotGzip));
    }
}

#[test]
fn members_behind_each_other_are_one_file() {
    let two = [member(0, b"", b"one, "), member(8, b"b\0", b""), member(0, b"", b"two")].concat();
    let out = open(&two);
    assert_eq!((out.data.as_slice(), out.problem, out.members), (&b"one, two"[..], None, 3));
    // Zeros fill up a tape; anything else is told.
    assert_eq!(
        (
            open(&[&two[..], &[0; 99]].concat()).behind,
            open(&[&two[..], &[0, 1, 0]].concat()).behind
        ),
        (0, 3)
    );
    // What was whole before the problem is there.
    let mut wrong = two.clone();
    let last = wrong.len() - 1;
    wrong[last] = 1;
    let out = open(&wrong);
    assert_eq!(
        (out.data.as_slice(), out.problem, out.members),
        (&b"one, two"[..], Some(Error::Sum), 2)
    );
    wrong = two;
    let sum = wrong.len() - 8;
    wrong[sum] ^= 1;
    assert_eq!(open(&wrong).problem, Some(Error::Sum));
}

#[test]
fn cut_anywhere_it_is_told() {
    let whole = member(31, b"\x01\0xname\0remark\0", b"hello, hello, hello");
    for len in 3..whole.len() {
        let out = open(&whole[..len]);
        assert!(matches!(out.problem, Some(Error::Damaged(_))), "{len}: {:?}", out.problem);
        assert!(b"hello, hello, hello".starts_with(&out.data));
    }
}

#[test]
fn limits_hold() {
    let bomb = member(0, b"", &vec![0; 5_000_000]);
    let out = unpack(&bomb, Limits { max_output: 1000, ..ENOUGH });
    assert_eq!((out.data.len(), out.problem), (1000, Some(Error::Limit)));
    assert_eq!(unpack(&bomb, Limits { max_output: 5_000_000, ..ENOUGH }).problem, None);
    // Of two members, both count.
    let two = [member(0, b"", &[1; 600]), member(0, b"", &[1; 600])].concat();
    assert_eq!(unpack(&two, Limits { max_output: 1199, ..ENOUGH }).problem, Some(Error::Limit));
    assert_eq!(unpack(&two, Limits { max_output: 1200, ..ENOUGH }).problem, None);
    let all = open(&bomb).spent;
    assert!(all > 20_000_000);
    for max_work in [0, 1000, 100_000, all / 2] {
        let out = unpack(&bomb, Limits { max_work, ..ENOUGH });
        assert_eq!(out.problem, Some(Error::WorkLimit), "{max_work}");
        assert!(out.data.len() as u64 <= max_work / 4);
    }
    // Members with nothing in them.
    let many = member(0, b"", b"").repeat(10_000);
    let out = open(&many);
    assert!(out.members == 10_000 && out.spent >= 10_000_000, "{}", out.spent);
}
