//! Files of the program `zstd` 1.5.7, whole and harmed; and some made by hand.

#![expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "tests: a failure is a panic, and the numbers are the tests' own"
)]

use paranoid_zstd::{Error, Limits, Unpacked, unpack, xxh64};

/// What the tests allow: more than any of them needs.
const ENOUGH: Limits = Limits { max_output: 1 << 24, max_work: 1 << 32 };

static SMALL: &[u8] = include_bytes!("small.bin");
static TEXT: &[u8] = include_bytes!("text.bin");
static FAST: &[u8] = include_bytes!("fast.bin");
static LONG: &[u8] = include_bytes!("long.bin");
static NOISE: &[u8] = include_bytes!("noise.bin");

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
    unpack(data, ENOUGH)
}

/// A frame of these blocks (kind, size, content), with a window of 1 KB.
fn frame(blocks: &[(u32, usize, &[u8])]) -> Vec<u8> {
    let mut out = vec![0x28, 0xB5, 0x2F, 0xFD, 0, 0];
    for (i, (kind, size, content)) in blocks.iter().enumerate() {
        let word = u32::from(i + 1 == blocks.len()) | kind << 1 | (*size as u32) << 3;
        out.extend(&word.to_le_bytes()[..3]);
        out.extend(*content);
    }
    out
}

#[test]
fn files_of_the_program() {
    let noise = [noise(3000), vec![0; 200_000], noise(3000)].concat();
    for (file, wanted) in [
        (SMALL, text(100)),
        (TEXT, text(20_000)),
        (FAST, text(20_000)),
        (LONG, text(300_000)),
        (NOISE, noise),
    ] {
        let out = open(file);
        assert_eq!((out.problem, out.frames, out.behind, out.skipped), (None, 1, 0, 0));
        same(&out.data, &wanted);
    }
}

#[test]
fn frames_behind_each_other_are_one_file() {
    let passed = [&[0x53, 0x2A, 0x4D, 0x18, 3, 0, 0, 0][..], b"abc"].concat();
    let all = [&passed[..], SMALL, &passed, TEXT, b"x"].concat();
    let out = open(&all);
    same(&out.data, &[text(100), text(20_000)].concat());
    assert_eq!((out.problem, out.frames, out.skipped, out.behind), (None, 2, 22, 1));
    for none in [&b""[..], b"abc", b"abcdefgh", &SMALL[1..]] {
        assert_eq!(open(none).problem, Some(Error::NotZstd));
    }
    assert_eq!(open(&passed[..10]).problem, Some(Error::CutShort));
}

#[test]
fn blocks_by_hand() {
    // As they are, one byte many times, and packed with nothing but literals: as they are, and one byte.
    let data = frame(&[
        (0, 3, b"abc"),
        (1, 1000, b"x"),
        (2, 4, &[2 << 3, b'd', b'e', 0]),
        (2, 3, &[1 | 30 << 3, b'f', 0]),
        (0, 0, b""),
    ]);
    let wanted = [&b"abc"[..], &[b'x'; 1000], b"de", &[b'f'; 30]].concat();
    assert_eq!((open(&data).data, open(&data).problem), (wanted, None));
    // One sequence, whose three codes are one symbol each, so that no bit says anything of them: 2 literals, and 3 bytes from
    // as far back as the value of two bits says, 4 to 7 less 3; here 2. Then one literal is left.
    let sequence =
        |bits: u8| [&[3 << 3, b'a', b'b', b'c', 1, 0b0101_0100, 2, 2, 0][..], &[bits]].concat();
    for (bits, wanted) in [(0b100, &b"abbbbc"[..]), (0b101, b"ababac")] {
        let data = frame(&[(2, 10, &sequence(bits))]);
        assert_eq!((open(&data).problem, &open(&data).data[..]), (None, wanted));
    }
    // From before the beginning; a bit too many; a bit too few.
    for bits in [0b110, 0b1000, 0b10] {
        let data = frame(&[(2, 10, &sequence(bits))]);
        assert!(matches!(open(&data).problem, Some(Error::Damaged(_))), "{bits}");
    }
    // A kind that is none, and blocks that are larger than the window.
    for block in [(3, 1, &b"a"[..]), (1, 1025, b"a"), (0, 1025, &[0; 1025])] {
        assert!(matches!(open(&frame(&[block])).problem, Some(Error::Damaged(_))));
    }
    // Tables, and codes, that were never told.
    for block in
        [&[3 << 3, b'a', b'b', b'c', 1, 0b1101_0100, 2, 0, 1][..], &[3 | 1 << 4, 64, 0, 1, 0]]
    {
        assert!(matches!(
            open(&frame(&[(2, block.len(), block)])).problem,
            Some(Error::Damaged(_))
        ));
    }
}

#[test]
fn heads_that_ask_for_more() {
    let with =
        |how: u8, rest: &[u8]| [&[0x28, 0xB5, 0x2F, 0xFD, how][..], rest, &[1, 0, 0]].concat();
    assert_eq!(
        open(&with(8, &[0])).problem,
        Some(Error::Unsupported("a frame with a flag that is not known"))
    );
    for (how, rest) in [(1, &[0, 7][..]), (2, &[0, 0, 1]), (3, &[0, 0, 0, 0, 1])] {
        assert_eq!(
            open(&with(how, rest)).problem,
            Some(Error::Unsupported("a frame that needs a dictionary"))
        );
        let none = vec![0; rest.len()];
        assert_eq!(open(&with(how, &none)).problem, None);
    }
    // Another size than it has: in one byte, two, four and eight.
    for (how, rest) in [
        (0x20, &[1][..]),
        (0x60, &[0, 0]),
        (0xA0, &[1, 0, 0, 0]),
        (0xE0, &[0, 0, 0, 0, 0, 0, 0, 1]),
    ] {
        assert_eq!(open(&with(how, rest)).problem, Some(Error::Sum), "{how}");
    }
    assert_eq!(open(&with(0x20, &[0])).problem, None);
}

#[test]
fn harm_is_found() {
    for len in 4..TEXT.len() {
        let out = open(&TEXT[..len]);
        assert_eq!((out.problem, out.frames), (Some(Error::CutShort), 0), "{len}");
        assert!(text(20_000).starts_with(&out.data));
    }
    // Each byte, by one bit: nothing passes but bits that are not used.
    let (wanted, mut passed) = (text(20_000), 0);
    for at in 0..TEXT.len() {
        let mut harmed = TEXT.to_vec();
        harmed[at] ^= 0x10;
        let out = open(&harmed);
        assert!(out.problem.is_some() || out.data == wanted, "{at}");
        passed += usize::from(out.problem.is_none());
    }
    assert!(passed < 5, "{passed}");
}

#[test]
fn limits_hold() {
    let out = unpack(LONG, Limits { max_output: 1000, ..ENOUGH });
    assert_eq!((out.problem, out.data.len() <= 1000), (Some(Error::Limit), true));
    assert_eq!(unpack(LONG, Limits { max_output: 300_000, ..ENOUGH }).problem, None);
    let all = open(LONG).spent;
    for max_work in [0, 1000, all / 2, all - 1] {
        assert_eq!(unpack(LONG, Limits { max_work, ..ENOUGH }).problem, Some(Error::WorkLimit));
    }
    assert_eq!(unpack(LONG, Limits { max_work: all, ..ENOUGH }).problem, None);
    // Frames with nothing in them.
    let many = frame(&[(0, 0, b"")]).repeat(1000);
    assert!(open(&many).frames == 1000 && open(&many).spent > 3_000_000);
}

#[test]
fn sums_that_are_known() {
    // Of the description of XXH64: nothing, and with what the program `xxhsum` has for short ones.
    assert_eq!(xxh64(b"", 0), 0xEF46_DB37_51D8_E999);
    assert_eq!(xxh64(b"a", 0), 0xD24E_C4F1_A98C_6E5B);
    assert_eq!(xxh64(b"abc", 0), 0x44BC_2CF5_AD77_0999);
}
