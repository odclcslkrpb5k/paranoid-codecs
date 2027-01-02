//! Files of liblzma, whole and harmed.

#![expect(
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "tests: a failure is a panic, and the numbers are the tests' own"
)]

use paranoid_lzma::{Bcj2, Error, Limits, Unpacked, unpack_bcj2, unpack_lzma, unpack_xz};

/// What the tests allow: more than any of them needs.
const ENOUGH: Limits = Limits { max_output: 1 << 24, max_work: 1 << 34 };

static SMALL: &[u8] = include_bytes!("small.bin");
static TEXT: &[u8] = include_bytes!("text.bin");
static SHA: &[u8] = include_bytes!("sha.bin");
static DELTA: &[u8] = include_bytes!("delta.bin");
/// What is undone in two steps, that of x86 behind the differences of bytes four apart.
const TWO: &[u8] = include_bytes!("two.bin");
static NOISE: &[u8] = include_bytes!("noise.bin");
static ALONE: &[u8] = include_bytes!("alone.bin");
static SIZED: &[u8] = include_bytes!("sized.bin");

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

/// What does not pack.
fn noise(len: usize) -> Vec<u8> {
    let mut state = 7;
    (0..len)
        .map(|_| {
            state = next(state);
            (state >> 16 & 255) as u8
        })
        .collect()
}

/// Says where two long things differ first, and not all that is in them.
fn same(own: &[u8], wanted: &[u8]) {
    assert_eq!(own.len(), wanted.len());
    assert_eq!(own.iter().zip(wanted).position(|(a, b)| a != b), None);
}

fn open(data: &[u8]) -> Unpacked {
    unpack_xz(data, ENOUGH)
}

#[test]
fn files_of_xz() {
    let noise = [noise(3000), text(100_000), vec![0; 100_000], noise(3000)].concat();
    let steps = (0..6000u32).map(|i| (i * i / 50 + i % 3 * 9) as u8).collect();
    let calls = (0..600u32)
        .flat_map(|i| [0xE8, (i * 7) as u8, (i >> 5) as u8, 0, 0, i as u8, (i * 3) as u8])
        .collect();
    for (file, wanted) in [
        (SMALL, text(100)),
        (TEXT, text(20_000)),
        (SHA, text(3000)),
        (DELTA, steps),
        (TWO, calls),
        (NOISE, noise),
    ] {
        let out = open(file);
        assert_eq!(out.problem, None);
        same(&out.data, &wanted);
    }
    // Two behind each other, with zeros between and behind.
    let two = [SMALL, &[0; 8], SHA, &[0; 4]].concat();
    assert_eq!((open(&two).problem, open(&two).data), (None, [text(100), text(3000)].concat()));
    assert_eq!(open(&[SMALL, &[0; 3]].concat()).problem, Some(Error::CutShort));
    for none in [&b""[..], b"abcdefghijkl", ALONE] {
        assert_eq!(open(none).problem, Some(Error::NotLzma));
    }
}

#[test]
fn files_of_lzma_alone() {
    for (file, len) in [(ALONE, 20_000), (SIZED, 3000)] {
        let out = unpack_lzma(file, ENOUGH);
        assert_eq!(out.problem, None);
        same(&out.data, &text(len));
        for cut in [3, 10, 15, file.len() / 2, file.len() - 1] {
            assert_eq!(unpack_lzma(&file[..cut], ENOUGH).problem, Some(Error::CutShort), "{cut}");
        }
    }
    // A size that is another than there is: less, and more.
    let mut wrong = SIZED.to_vec();
    wrong[5] -= 1;
    assert!(unpack_lzma(&wrong, ENOUGH).problem.is_some());
    wrong[5] += 2;
    assert!(unpack_lzma(&wrong, ENOUGH).problem.is_some());
    assert_eq!(unpack_lzma(&[225; 20], ENOUGH).problem, Some(Error::NotLzma));
    assert_eq!(unpack_lzma(b"", ENOUGH).problem, Some(Error::NotLzma));
}

#[test]
fn harm_is_found() {
    for (file, whole) in [(SMALL, text(100)), (SHA, text(3000)), (TEXT, text(20_000))] {
        for len in 6..file.len() {
            let out = open(&file[..len]);
            assert_eq!(out.problem, Some(Error::CutShort), "{len}");
            assert!(whole.starts_with(&out.data));
        }
        for at in 0..file.len() {
            let mut harmed = file.to_vec();
            harmed[at] ^= 0x10;
            assert!(open(&harmed).problem.is_some(), "{at}");
        }
    }
}

#[test]
fn the_index_says_what_the_blocks_are() {
    // The index ends before the last 12 bytes, which say how long it is; its own sum is put right.
    let end = SMALL.len() - 12;
    let begin = end - (usize::from(SMALL[end + 4]) + 1) * 4;
    for at in [begin + 2, begin + 3] {
        let mut harmed = SMALL.to_vec();
        harmed[at] ^= 1;
        let sum = paranoid_inflate::crc32(&[&harmed[begin..end - 4]]);
        harmed[end - 4..end].copy_from_slice(&sum.to_le_bytes());
        assert_eq!(open(&harmed).problem, Some(Error::Damaged("the index")));
    }
}

#[test]
fn what_is_not_read_is_told() {
    // A checksum with another number, and a filter for the code of a processor, each with the sums of their heads put right.
    let mut other = SMALL.to_vec();
    other[7] = 2;
    let sum = paranoid_inflate::crc32(&[&other[6..8]]);
    other[8..12].copy_from_slice(&sum.to_le_bytes());
    assert_eq!(open(&other).problem, Some(Error::Unsupported("a checksum that is not known")));
    let mut branch = DELTA.to_vec();
    for (kind, wanted) in [
        (0x20, Error::Unsupported("a filter that is not known")),
        (4, Error::Damaged("the filters of a block")),
    ] {
        branch[14] = kind;
        let len = usize::from(branch[12]) * 4;
        let sum = paranoid_inflate::crc32(&[&branch[12..12 + len]]);
        branch[12 + len..16 + len].copy_from_slice(&sum.to_le_bytes());
        assert_eq!(open(&branch).problem, Some(wanted));
    }
}

#[test]
fn code_of_all_processors() {
    // Half of it jumps and calls, near and far, and the rest what looks like them: the sum of each file says that all is right.
    let all: [&[u8]; 8] = [
        include_bytes!("x86.bin"),
        include_bytes!("powerpc.bin"),
        include_bytes!("ia64.bin"),
        include_bytes!("arm.bin"),
        include_bytes!("armthumb.bin"),
        include_bytes!("sparc.bin"),
        include_bytes!("arm64.bin"),
        include_bytes!("riscv.bin"),
    ];
    for (i, file) in all.iter().enumerate() {
        let out = open(file);
        assert_eq!((out.problem, out.data.len().div_ceil(4)), (None, 1500), "{i}");
    }
}

/// A packer of bits for the test of BCJ2, as the SDK's: all of them by a chance of one half, as no bit but 0 comes twice.
fn none_taken() -> Vec<u8> {
    vec![0; 5]
}

#[test]
fn bcj2_puts_parts_together() {
    // No target was taken out: then it is the first part alone.
    let main = [&b"abc\xE8\x0F\x85\xE9"[..], &[1; 5000]].concat();
    let none = none_taken();
    let parts = Bcj2 { main: &main, calls: &[], jumps: &[], which: &none };
    let out = unpack_bcj2(parts, 5007, ENOUGH);
    assert_eq!((out.problem, out.data == main), (None, true));
    for (size, which) in [(5006, &none[..]), (5008, &none), (5007, &none[..4])] {
        assert!(unpack_bcj2(Bcj2 { which, ..parts }, size, ENOUGH).problem.is_some());
    }
    // The first bit is 1: the code is at the middle of the range or behind it. Then a call to 0x01020304 from byte 5 on.
    let which = [0, 0x7F, 0xFF, 0xFC, 0];
    let parts = Bcj2 { main: &[0xE8], calls: &[1, 2, 3, 9], jumps: &[], which: &which };
    let out = unpack_bcj2(parts, 5, ENOUGH);
    assert_eq!((out.problem, &out.data[..]), (None, &[0xE8, 4, 3, 2, 1][..]));
    assert!(unpack_bcj2(Bcj2 { calls: &[], ..parts }, 5, ENOUGH).problem.is_some());
}

#[test]
fn limits_hold() {
    let out = unpack_xz(NOISE, Limits { max_output: 1000, ..ENOUGH });
    assert_eq!((out.problem, out.data.len() <= 1000), (Some(Error::Limit), true));
    assert_eq!(unpack_xz(NOISE, Limits { max_output: 206_000, ..ENOUGH }).problem, None);
    let all = open(NOISE).spent;
    for max_work in [0, 1000, all / 2, all - 1] {
        assert_eq!(unpack_xz(NOISE, Limits { max_work, ..ENOUGH }).problem, Some(Error::WorkLimit));
    }
    assert_eq!(unpack_xz(NOISE, Limits { max_work: all, ..ENOUGH }).problem, None);
    // A size of which nothing is true takes no memory: 5 bytes of data say that they are 2^62.
    let mut lie = ALONE[..18].to_vec();
    lie[5..13].copy_from_slice(&(1u64 << 62).to_le_bytes());
    let out = unpack_lzma(&lie, Limits { max_output: usize::MAX, ..ENOUGH });
    assert_eq!((out.problem, out.data.capacity() < 1 << 20), (Some(Error::CutShort), true));
}
