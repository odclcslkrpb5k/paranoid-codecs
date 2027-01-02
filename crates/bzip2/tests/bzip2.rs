//! Files of libbzip2, whole and harmed.

#![expect(
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "tests: a failure is a panic, and the numbers are the tests' own"
)]

use paranoid_bzip2::{Error, Limits, Unpacked, unpack};

/// What the tests allow: more than any of them needs.
const ENOUGH: Limits = Limits { max_output: 1 << 24, max_work: 1 << 32 };

static SMALL: &[u8] = include_bytes!("small.bin");
static TEXT: &[u8] = include_bytes!("text.bin");
static RUNS: &[u8] = include_bytes!("runs.bin");
static BLOCKS: &[u8] = include_bytes!("blocks.bin");
static NOISE: &[u8] = include_bytes!("noise.bin");
/// A file with nothing in it.
const NOTHING: [u8; 14] = *b"BZh9\x17\x72\x45\x38\x50\x90\0\0\0\0";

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

#[test]
fn files_of_the_program() {
    let runs =
        (1..40).chain(254..=260).chain([1000]).flat_map(|n| vec![65 + (n % 7) as u8; n]).collect();
    for (file, wanted) in [
        (SMALL, text(100)),
        (TEXT, text(20_000)),
        (RUNS, runs),
        (BLOCKS, text(150_000)),
        (NOISE, noise(3000)),
        (&NOTHING[..], vec![]),
    ] {
        let out = open(file);
        assert_eq!((out.problem, out.streams, out.behind), (None, 1, 0));
        same(&out.data, &wanted);
    }
}

#[test]
fn streams_behind_each_other_are_one_file() {
    let out = open(&[SMALL, &NOTHING, TEXT, b"BZh0"].concat());
    same(&out.data, &[text(100), text(20_000)].concat());
    assert_eq!((out.problem, out.streams, out.behind), (None, 3, 4));
    assert_eq!(open(&[SMALL, &[0; 100]].concat()).behind, 0);
    for none in [&b""[..], b"BZh", b"BZh0abcdefgh", b"BZ0", &SMALL[1..]] {
        assert_eq!(open(none).problem, Some(Error::NotBzip2));
    }
}

#[test]
fn harm_is_found() {
    for file in [SMALL, NOISE] {
        for len in 4..file.len() {
            assert_eq!(
                (open(&file[..len]).problem, open(&file[..len]).streams),
                (Some(Error::CutShort), 0),
                "{len}"
            );
        }
    }
    // What passes is no harm: the bits that fill up the last byte, how long a block may be, and codes that do not come.
    let wanted = text(20_000);
    let mut passed = 0;
    for bit in (32..TEXT.len() * 8).step_by(7) {
        let mut harmed = TEXT.to_vec();
        harmed[bit / 8] ^= 128 >> (bit % 8);
        let out = open(&harmed);
        assert!(out.problem.is_some() || out.data == wanted, "{bit}");
        passed += usize::from(out.problem.is_none());
    }
    assert!(passed < 40, "{passed}");
    // The checksum of a stream is that of all its blocks, also if there are none. It ends in the last byte.
    for (file, before) in [(&NOTHING[..], 1), (SMALL, 2)] {
        let mut sum = file.to_vec();
        sum[file.len() - before] ^= 1;
        assert_eq!(open(&sum).problem, Some(Error::Sum));
    }
    let mut mixed = SMALL.to_vec();
    mixed[14] |= 128;
    assert!(matches!(open(&mixed).problem, Some(Error::Unsupported(_))));
}

#[test]
fn limits_hold() {
    let out = unpack(BLOCKS, Limits { max_output: 1000, ..ENOUGH });
    assert_eq!((out.problem, out.data.len() <= 1000), (Some(Error::Limit), true));
    assert_eq!(unpack(BLOCKS, Limits { max_output: 150_000, ..ENOUGH }).problem, None);
    let all = open(BLOCKS).spent;
    for max_work in [0, 1000, all / 2, all - 1] {
        assert_eq!(unpack(BLOCKS, Limits { max_work, ..ENOUGH }).problem, Some(Error::WorkLimit));
    }
    assert_eq!(unpack(BLOCKS, Limits { max_work: all, ..ENOUGH }).problem, None);
    let many = open(&NOTHING.repeat(1000));
    assert!(many.streams == 1000 && many.spent >= 500_000);
}
