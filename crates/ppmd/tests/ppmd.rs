//! What 7-Zip 25.01 packed of made-up content, with its five bytes of settings before it.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "tests: a failure is a panic, and the numbers are the tests' own"
)]

use paranoid_ppmd::{Error, Limits, Settings, Unpacked, unpack};

/// What the tests allow: more than any of them needs.
const ENOUGH: Limits = Limits { max_output: 1 << 24, max_memory: 1 << 28, max_work: 1 << 32 };

/// The generator of the C standard's example.
fn next(state: u32) -> u32 {
    state.wrapping_mul(1_103_515_245).wrapping_add(12345) & 0x7FFF_FFFF
}

/// Words by a small generator, as the files were made of.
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

/// All bytes, in runs, in order, as text and by lot: contexts that are long, short and full.
fn many() -> Vec<u8> {
    let words = text(3000);
    let (mut state, mut out) = (7u32, Vec::new());
    while out.len() < 60_000 {
        state = next(state);
        let n = (state >> 18 & 255) as usize;
        match state >> 16 & 3 {
            0 => out.extend(vec![n as u8; n + 1]),
            1 => out.extend((n..2 * n).map(|i| (i & 255) as u8)),
            2 => out.extend(&words[n * 9..n * 10]),
            _ => {
                for _ in 0..n {
                    state = next(state);
                    out.push((((state >> 16 & 255) * (state >> 8 & 255)) >> 8) as u8);
                }
            }
        }
    }
    out.truncate(60_000);
    out
}

fn open(file: &[u8], size: usize, limits: Limits) -> Unpacked {
    let (settings, packed) = file.split_first_chunk().unwrap();
    unpack(packed, Settings::from_7z(*settings), size as u64, limits)
}

static SMALL: &[u8] = include_bytes!("small.bin");
static FEW: &[u8] = include_bytes!("few.bin");

#[test]
fn files_of_7_zip() {
    let files: [(&str, &[u8], Vec<u8>); 5] = [
        ("small", SMALL, text(3000)),
        ("little memory", FEW, text(150_000)),
        ("long contexts", include_bytes!("long.bin"), text(150_000)),
        ("short contexts, and all bytes", include_bytes!("least.bin"), many()),
        ("all bytes", include_bytes!("many.bin"), many()),
    ];
    for (name, file, wanted) in &files {
        let out = open(file, wanted.len(), ENOUGH);
        assert_eq!(out.problem, None, "{name}");
        assert!(out.data == *wanted, "{name}");
    }
}

#[test]
fn cut_anywhere_it_is_told() {
    let wanted = text(3000);
    for len in 5..SMALL.len() {
        let out = open(&SMALL[..len], 3000, ENOUGH);
        assert_eq!(out.problem, Some(Error::CutShort), "{len}");
        assert!(wanted.starts_with(&out.data), "{len}");
    }
}

#[test]
fn harm_is_found() {
    // (There is no checksum: what shows it is the end, where nothing may be left.)
    let wanted = text(3000);
    for at in 5..SMALL.len() {
        let mut own = SMALL.to_vec();
        own[at] ^= 1 << (at % 8);
        let out = open(&own, 3000, ENOUGH);
        assert!(out.problem.is_some() || out.data == wanted, "{at}");
    }
    // Another size than there is. (One byte more or less may be let through, as a byte can take no room.)
    assert_eq!(
        open(SMALL, 1500, ENOUGH).problem,
        Some(Error::Damaged("the end of the packed data"))
    );
    assert!(open(SMALL, 4500, ENOUGH).problem.is_some());
    for settings in
        [[1, 0, 0, 1, 0], [65, 0, 0, 1, 0], [6, 0xFF, 7, 0, 0], [6, 0xDC, 0xFF, 0xFF, 0xFF]]
    {
        let own = [&settings[..], &SMALL[5..]].concat();
        assert_eq!(open(&own, 3000, ENOUGH).problem, Some(Error::Damaged("the settings")));
    }
}

#[test]
fn limits_hold() {
    let all = open(FEW, 150_000, ENOUGH).spent;
    let work = |max_work| Limits { max_work, ..ENOUGH };
    assert_eq!(open(FEW, 150_000, work(all)).problem, None);
    for less in [0, 1, all / 2, all - 1] {
        let out = open(FEW, 150_000, work(less));
        assert_eq!(out.problem, Some(Error::WorkLimit), "{less}");
        assert!(text(150_000).starts_with(&out.data));
    }
    let output = Limits { max_output: 149_999, ..ENOUGH };
    assert_eq!(open(FEW, 150_000, output).problem, Some(Error::Limit));
    // 3 GB of memory are said: a file of 3,000 bytes cannot fill them, and a long one may not have them.
    let mut much = SMALL.to_vec();
    much[1..5].copy_from_slice(&(3u32 << 30).to_le_bytes());
    let out = open(&much, 3000, ENOUGH);
    assert!(out.problem.is_none() && out.data == text(3000));
    assert_eq!(open(&much, 1 << 24, ENOUGH).problem, Some(Error::Limit));
    // Memory is paid for.
    let limits = Limits { max_memory: 1 << 32, max_work: 100_000_000, ..ENOUGH };
    assert_eq!(open(&much, 1 << 24, limits).problem, Some(Error::WorkLimit));
}
