//! Tables of codes (H.262, Annex B, as it writes them), and other tables.

/// What a code stands for, and how many bits it has: none where no code begins so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Code {
    pub(crate) value: u8,
    pub(crate) long: u8,
}

/// What a code of a coefficient stands for: how many zeros come before a number, and the number, without its sign. Its
/// length has the bit of the sign. A `run` of [`END`] or [`ESCAPE`] is no number of zeros.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Step {
    pub(crate) run: u8,
    pub(crate) level: u8,
    pub(crate) long: u8,
}

/// "End of Block". (64 or more: with it no coefficient of a block's 64 can be meant.)
pub(crate) const END: u8 = 64;
/// Run and level come after it, as numbers.
pub(crate) const ESCAPE: u8 = 65;
/// No code at all.
const NONE: Step = Step { run: 66, level: 0, long: 0 };

/// The bits of a code as they are written, as a number, and how many there are.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "when compiling only, where a mistake is a build error"
)]
const fn read(code: &str) -> (usize, u32) {
    let code = code.as_bytes();
    let (mut value, mut long, mut i) = (0, 0, 0);
    while i < code.len() {
        if code[i] != b' ' {
            assert!(code[i] == b'0' || code[i] == b'1');
            value = value * 2 + if code[i] == b'1' { 1 } else { 0 };
            long += 1;
        }
        i += 1;
    }
    (value, long)
}

/// For each value of the next bits (as many as `SIZE` says) the code that they begin with.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "when compiling only, where a mistake is a build error"
)]
const fn lookup<const SIZE: usize, const N: usize>(codes: &[&str; N], first: u8) -> [Code; SIZE] {
    let mut table = [Code { value: 0, long: 0 }; SIZE];
    let mut n = 0;
    while n < N {
        let (value, long) = read(codes[n]);
        let share = SIZE >> long;
        let mut at = value * share;
        assert!(share > 0);
        while at < (value + 1) * share {
            // Two codes cannot begin alike.
            assert!(table[at].long == 0);
            table[at] = Code { value: first + n as u8, long: long as u8 };
            at += 1;
        }
        n += 1;
    }
    table
}

/// The codes of coefficients, in three tables by how many zeros they begin with, so that most of them are found in the first,
/// which is small.
#[derive(Debug)]
pub(crate) struct Steps {
    /// Those with a 1 among the first 6 bits, which have at most 8: by the first 8.
    short: [Step; 256],
    /// Those that have it in the 7th, and at most 10: by the first 10.
    middle: [Step; 16],
    /// All others: by all 16, the first 7 of which are 0.
    long: [Step; 512],
}

impl Steps {
    /// What the next bits begin with.
    #[inline]
    pub(crate) fn get(&self, next: u32) -> Step {
        let sixteen = usize::try_from(next.wrapping_shr(16)).unwrap_or(0);
        let own = if sixteen >= 1 << 10 {
            self.short.get(sixteen.wrapping_shr(8))
        } else if sixteen >= 1 << 9 {
            self.middle.get(sixteen.wrapping_shr(6))
        } else {
            self.long.get(sixteen)
        };
        own.copied().unwrap_or(NONE)
    }
}

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "when compiling only, where a mistake is a build error"
)]
const fn steps(codes: &[(&str, u8, u8); 111], end: &str) -> Steps {
    let mut all = Steps { short: [NONE; 256], middle: [NONE; 16], long: [NONE; 512] };
    let mut n = 0;
    while n < codes.len() + 2 {
        let (code, own) = if n < codes.len() {
            (codes[n].0, Step { run: codes[n].1, level: codes[n].2, long: 1 })
        } else if n == codes.len() {
            (end, Step { run: END, level: 0, long: 0 })
        } else {
            ("0000 01", Step { run: ESCAPE, level: 0, long: 0 })
        };
        let (value, long) = read(code);
        let own = Step { long: own.long + long as u8, ..own };
        let sixteen = value << (16 - long);
        let (table, bits): (&mut [Step], u32) = if sixteen >= 1 << 10 {
            (&mut all.short, 8)
        } else if sixteen >= 1 << 9 {
            (&mut all.middle, 10)
        } else {
            (&mut all.long, 16)
        };
        assert!(long <= bits);
        let mut at = sixteen >> (16 - bits);
        let past = at + (1 << (bits - long));
        while at < past {
            // Two codes cannot begin alike.
            assert!(table[at].run == NONE.run);
            table[at] = own;
            at += 1;
        }
        n += 1;
    }
    all
}

/// Table B.14.
pub(crate) static STEPS_ZERO: Steps = steps(&ZERO, "10");
/// Table B.15.
pub(crate) static STEPS_ONE: Steps = steps(&ONE, "0110");

/// How far on the next macroblock is, by 11 bits: 1 to 33, and then [`FAR`].
pub(crate) static ADDRESSES: [Code; 1 << 11] = lookup(&ADDRESS, 1);
/// 33 further.
pub(crate) const FAR: u8 = 34;
/// Table B.1.
const ADDRESS: [&str; 34] = [
    "1",
    "011",
    "010",
    "0011",
    "0010",
    "0001 1",
    "0001 0",
    "0000 111",
    "0000 110",
    "0000 1011",
    "0000 1010",
    "0000 1001",
    "0000 1000",
    "0000 0111",
    "0000 0110",
    "0000 0101 11",
    "0000 0101 10",
    "0000 0101 01",
    "0000 0101 00",
    "0000 0100 11",
    "0000 0100 10",
    "0000 0100 011",
    "0000 0100 010",
    "0000 0100 001",
    "0000 0100 000",
    "0000 0011 111",
    "0000 0011 110",
    "0000 0011 101",
    "0000 0011 100",
    "0000 0011 011",
    "0000 0011 010",
    "0000 0011 001",
    "0000 0011 000",
    "0000 0001 000",
];

/// What a macroblock is, by 6 bits, for each kind of picture (I, P, B): a number for [`QUANT`] and those after it.
pub(crate) static KINDS: [[Code; 64]; 3] = [
    kinds(&[("1", INTRA), ("01", INTRA | QUANT)]),
    kinds(&[
        ("1", FORWARD | PATTERN),
        ("01", PATTERN),
        ("001", FORWARD),
        ("0001 1", INTRA),
        ("0001 0", QUANT | FORWARD | PATTERN),
        ("0000 1", QUANT | PATTERN),
        ("0000 01", QUANT | INTRA),
    ]),
    kinds(&[
        ("10", FORWARD | BACKWARD),
        ("11", FORWARD | BACKWARD | PATTERN),
        ("010", BACKWARD),
        ("011", BACKWARD | PATTERN),
        ("0010", FORWARD),
        ("0011", FORWARD | PATTERN),
        ("0001 1", INTRA),
        ("0001 0", QUANT | FORWARD | BACKWARD | PATTERN),
        ("0000 11", QUANT | FORWARD | PATTERN),
        ("0000 10", QUANT | BACKWARD | PATTERN),
        ("0000 01", QUANT | INTRA),
    ]),
];
/// A new scale of the numbers comes with it.
pub(crate) const QUANT: u8 = 1;
/// It is made of an earlier picture.
pub(crate) const FORWARD: u8 = 2;
/// It is made of a later one.
pub(crate) const BACKWARD: u8 = 4;
/// Which of its blocks have numbers is said.
pub(crate) const PATTERN: u8 = 8;
/// It is made of nothing else.
pub(crate) const INTRA: u8 = 16;

/// Tables B.2 to B.4.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "when compiling only, where a mistake is a build error"
)]
const fn kinds<const N: usize>(codes: &[(&str, u8); N]) -> [Code; 64] {
    let mut table = [Code { value: 0, long: 0 }; 64];
    let mut n = 0;
    while n < N {
        let (value, long) = read(codes[n].0);
        let mut at = value << (6 - long);
        while at < (value + 1) << (6 - long) {
            assert!(table[at].long == 0);
            table[at] = Code { value: codes[n].1, long: long as u8 };
            at += 1;
        }
        n += 1;
    }
    table
}

/// Which blocks of a macroblock are there, by 9 bits: a bit for each, the first the highest of 6.
pub(crate) static PATTERN_CODES: [Code; 1 << 9] = lookup(&PATTERNS, 0);
/// Table B.9: which blocks are there, by their number.
const PATTERNS: [&str; 64] = [
    "0000 0000 1",
    "0101 1",
    "0100 1",
    "0011 01",
    "1101",
    "0010 111",
    "0010 011",
    "0001 1111",
    "1100",
    "0010 110",
    "0010 010",
    "0001 1110",
    "1001 1",
    "0001 1011",
    "0001 0111",
    "0001 0011",
    "1011",
    "0010 101",
    "0010 001",
    "0001 1101",
    "1000 1",
    "0001 1001",
    "0001 0101",
    "0001 0001",
    "0011 11",
    "0000 1111",
    "0000 1101",
    "0000 0001 1",
    "0111 1",
    "0000 1011",
    "0000 0111",
    "0000 0011 1",
    "1010",
    "0010 100",
    "0010 000",
    "0001 1100",
    "0011 10",
    "0000 1110",
    "0000 1100",
    "0000 0001 0",
    "1000 0",
    "0001 1000",
    "0001 0100",
    "0001 0000",
    "0111 0",
    "0000 1010",
    "0000 0110",
    "0000 0011 0",
    "1001 0",
    "0001 1010",
    "0001 0110",
    "0001 0010",
    "0110 1",
    "0000 1001",
    "0000 0101",
    "0000 0010 1",
    "0110 0",
    "0000 1000",
    "0000 0100",
    "0000 0010 0",
    "111",
    "0101 0",
    "0100 0",
    "0011 00",
];

/// How far a motion vector is from the last, without its sign, by 10 bits.
pub(crate) static MOTIONS: [Code; 1 << 10] = lookup(&MOTION, 0);
/// Table B.10: 0 to 16, each without the bit of its sign.
const MOTION: [&str; 17] = [
    "1",
    "01",
    "001",
    "0001",
    "0000 11",
    "0000 101",
    "0000 100",
    "0000 011",
    "0000 0101 1",
    "0000 0101 0",
    "0000 0100 1",
    "0000 0100 01",
    "0000 0100 00",
    "0000 0011 11",
    "0000 0011 10",
    "0000 0011 01",
    "0000 0011 00",
];

/// How many bits the first number of a block has: of brightness, by 9 bits, and of colour, by 10.
pub(crate) static SIZES_LUMA: [Code; 1 << 9] = lookup(&SIZE_LUMA, 0);
pub(crate) static SIZES_CHROMA: [Code; 1 << 10] = lookup(&SIZE_CHROMA, 0);
/// Table B.12.
const SIZE_LUMA: [&str; 12] = [
    "100",
    "00",
    "01",
    "101",
    "110",
    "1110",
    "1111 0",
    "1111 10",
    "1111 110",
    "1111 1110",
    "1111 1111 0",
    "1111 1111 1",
];
/// Table B.13.
const SIZE_CHROMA: [&str; 12] = [
    "00",
    "01",
    "10",
    "110",
    "1110",
    "1111 0",
    "1111 10",
    "1111 110",
    "1111 1110",
    "1111 1111 0",
    "1111 1111 10",
    "1111 1111 11",
];

/// In which order the numbers of a block come (Figures 7-2 and 7-3): for each place, a row after the other, its turn.
const ZIGZAG: [u8; 64] = [
    0, 1, 5, 6, 14, 15, 27, 28, //
    2, 4, 7, 13, 16, 26, 29, 42, //
    3, 8, 12, 17, 25, 30, 41, 43, //
    9, 11, 18, 24, 31, 40, 44, 53, //
    10, 19, 23, 32, 39, 45, 52, 54, //
    20, 22, 33, 38, 46, 51, 55, 60, //
    21, 34, 37, 47, 50, 56, 59, 61, //
    35, 36, 48, 49, 57, 58, 62, 63,
];
const ALTERNATE: [u8; 64] = [
    0, 4, 6, 20, 22, 36, 38, 52, //
    1, 5, 7, 21, 23, 37, 39, 53, //
    2, 8, 19, 24, 34, 40, 50, 54, //
    3, 9, 18, 25, 35, 41, 51, 55, //
    10, 17, 26, 30, 42, 46, 56, 60, //
    11, 16, 27, 31, 43, 47, 57, 61, //
    12, 15, 28, 32, 44, 48, 58, 62, //
    13, 14, 29, 33, 45, 49, 59, 63,
];

/// For each turn the place, where a block is kept a column after the other; the second for `alternate_scan`.
pub(crate) static SCANS: [[u8; 64]; 2] = [places(&ZIGZAG), places(&ALTERNATE)];

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "when compiling only, where a mistake is a build error"
)]
const fn places(turns: &[u8; 64]) -> [u8; 64] {
    let mut all = [64; 64];
    let mut at = 0;
    while at < 64 {
        let turn = turns[at] as usize;
        // Each turn is there once.
        assert!(all[turn] == 64);
        all[turn] = (at % 8 * 8 + at / 8) as u8;
        at += 1;
    }
    all
}

/// The weights of a block that is made of nothing else (§6.3.11), kept as [`SCANS`] says.
pub(crate) const INTRA_WEIGHTS: [u8; 64] = [
    8, 16, 19, 22, 22, 26, 26, 27, //
    16, 16, 22, 22, 26, 27, 27, 29, //
    19, 22, 26, 26, 27, 29, 29, 35, //
    22, 24, 27, 27, 29, 32, 34, 38, //
    26, 27, 29, 29, 32, 35, 38, 46, //
    27, 29, 34, 34, 35, 40, 46, 56, //
    29, 34, 34, 37, 40, 48, 56, 69, //
    34, 37, 38, 40, 48, 58, 69, 83,
];
/// And of all others.
pub(crate) const OTHER_WEIGHTS: [u8; 64] = [16; 64];

/// The scale of the numbers for each code (Table 7-6); the second for `q_scale_type`.
pub(crate) const SCALES: [[u8; 32]; 2] = [
    [
        0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30, 32, 34, 36, 38, 40, 42, 44, 46,
        48, 50, 52, 54, 56, 58, 60, 62,
    ],
    [
        0, 1, 2, 3, 4, 5, 6, 7, 8, 10, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 44, 48, 52, 56,
        64, 72, 80, 88, 96, 104, 112,
    ],
];

/// Table B.14: codes, each without the bit of its sign; how many zeros come before a number, and the number.
const ZERO: [(&str, u8, u8); 111] = [
    ("11", 0, 1),
    ("011", 1, 1),
    ("0100", 0, 2),
    ("0101", 2, 1),
    ("0010 1", 0, 3),
    ("0011 1", 3, 1),
    ("0011 0", 4, 1),
    ("0001 10", 1, 2),
    ("0001 11", 5, 1),
    ("0001 01", 6, 1),
    ("0001 00", 7, 1),
    ("0000 110", 0, 4),
    ("0000 100", 2, 2),
    ("0000 111", 8, 1),
    ("0000 101", 9, 1),
    ("0010 0110", 0, 5),
    ("0010 0001", 0, 6),
    ("0010 0101", 1, 3),
    ("0010 0100", 3, 2),
    ("0010 0111", 10, 1),
    ("0010 0011", 11, 1),
    ("0010 0010", 12, 1),
    ("0010 0000", 13, 1),
    ("0000 0010 10", 0, 7),
    ("0000 0011 00", 1, 4),
    ("0000 0010 11", 2, 3),
    ("0000 0011 11", 4, 2),
    ("0000 0010 01", 5, 2),
    ("0000 0011 10", 14, 1),
    ("0000 0011 01", 15, 1),
    ("0000 0010 00", 16, 1),
    ("0000 0001 1101", 0, 8),
    ("0000 0001 1000", 0, 9),
    ("0000 0001 0011", 0, 10),
    ("0000 0001 0000", 0, 11),
    ("0000 0001 1011", 1, 5),
    ("0000 0001 0100", 2, 4),
    ("0000 0001 1100", 3, 3),
    ("0000 0001 0010", 4, 3),
    ("0000 0001 1110", 6, 2),
    ("0000 0001 0101", 7, 2),
    ("0000 0001 0001", 8, 2),
    ("0000 0001 1111", 17, 1),
    ("0000 0001 1010", 18, 1),
    ("0000 0001 1001", 19, 1),
    ("0000 0001 0111", 20, 1),
    ("0000 0001 0110", 21, 1),
    ("0000 0000 1101 0", 0, 12),
    ("0000 0000 1100 1", 0, 13),
    ("0000 0000 1100 0", 0, 14),
    ("0000 0000 1011 1", 0, 15),
    ("0000 0000 1011 0", 1, 6),
    ("0000 0000 1010 1", 1, 7),
    ("0000 0000 1010 0", 2, 5),
    ("0000 0000 1001 1", 3, 4),
    ("0000 0000 1001 0", 5, 3),
    ("0000 0000 1000 1", 9, 2),
    ("0000 0000 1000 0", 10, 2),
    ("0000 0000 1111 1", 22, 1),
    ("0000 0000 1111 0", 23, 1),
    ("0000 0000 1110 1", 24, 1),
    ("0000 0000 1110 0", 25, 1),
    ("0000 0000 1101 1", 26, 1),
    ("0000 0000 0111 11", 0, 16),
    ("0000 0000 0111 10", 0, 17),
    ("0000 0000 0111 01", 0, 18),
    ("0000 0000 0111 00", 0, 19),
    ("0000 0000 0110 11", 0, 20),
    ("0000 0000 0110 10", 0, 21),
    ("0000 0000 0110 01", 0, 22),
    ("0000 0000 0110 00", 0, 23),
    ("0000 0000 0101 11", 0, 24),
    ("0000 0000 0101 10", 0, 25),
    ("0000 0000 0101 01", 0, 26),
    ("0000 0000 0101 00", 0, 27),
    ("0000 0000 0100 11", 0, 28),
    ("0000 0000 0100 10", 0, 29),
    ("0000 0000 0100 01", 0, 30),
    ("0000 0000 0100 00", 0, 31),
    ("0000 0000 0011 000", 0, 32),
    ("0000 0000 0010 111", 0, 33),
    ("0000 0000 0010 110", 0, 34),
    ("0000 0000 0010 101", 0, 35),
    ("0000 0000 0010 100", 0, 36),
    ("0000 0000 0010 011", 0, 37),
    ("0000 0000 0010 010", 0, 38),
    ("0000 0000 0010 001", 0, 39),
    ("0000 0000 0010 000", 0, 40),
    ("0000 0000 0011 111", 1, 8),
    ("0000 0000 0011 110", 1, 9),
    ("0000 0000 0011 101", 1, 10),
    ("0000 0000 0011 100", 1, 11),
    ("0000 0000 0011 011", 1, 12),
    ("0000 0000 0011 010", 1, 13),
    ("0000 0000 0011 001", 1, 14),
    ("0000 0000 0001 0011", 1, 15),
    ("0000 0000 0001 0010", 1, 16),
    ("0000 0000 0001 0001", 1, 17),
    ("0000 0000 0001 0000", 1, 18),
    ("0000 0000 0001 0100", 6, 3),
    ("0000 0000 0001 1010", 11, 2),
    ("0000 0000 0001 1001", 12, 2),
    ("0000 0000 0001 1000", 13, 2),
    ("0000 0000 0001 0111", 14, 2),
    ("0000 0000 0001 0110", 15, 2),
    ("0000 0000 0001 0101", 16, 2),
    ("0000 0000 0001 1111", 27, 1),
    ("0000 0000 0001 1110", 28, 1),
    ("0000 0000 0001 1101", 29, 1),
    ("0000 0000 0001 1100", 30, 1),
    ("0000 0000 0001 1011", 31, 1),
];

/// Table B.15.
const ONE: [(&str, u8, u8); 111] = [
    ("10", 0, 1),
    ("010", 1, 1),
    ("110", 0, 2),
    ("0010 1", 2, 1),
    ("0111", 0, 3),
    ("0011 1", 3, 1),
    ("0001 10", 4, 1),
    ("0011 0", 1, 2),
    ("0001 11", 5, 1),
    ("0000 110", 6, 1),
    ("0000 100", 7, 1),
    ("1110 0", 0, 4),
    ("0000 111", 2, 2),
    ("0000 101", 8, 1),
    ("1111 000", 9, 1),
    ("1110 1", 0, 5),
    ("0001 01", 0, 6),
    ("1111 001", 1, 3),
    ("0010 0110", 3, 2),
    ("1111 010", 10, 1),
    ("0010 0001", 11, 1),
    ("0010 0101", 12, 1),
    ("0010 0100", 13, 1),
    ("0001 00", 0, 7),
    ("0010 0111", 1, 4),
    ("1111 1100", 2, 3),
    ("1111 1101", 4, 2),
    ("0000 0010 0", 5, 2),
    ("0000 0010 1", 14, 1),
    ("0000 0011 1", 15, 1),
    ("0000 0011 01", 16, 1),
    ("1111 011", 0, 8),
    ("1111 100", 0, 9),
    ("0010 0011", 0, 10),
    ("0010 0010", 0, 11),
    ("0010 0000", 1, 5),
    ("0000 0011 00", 2, 4),
    ("0000 0001 1100", 3, 3),
    ("0000 0001 0010", 4, 3),
    ("0000 0001 1110", 6, 2),
    ("0000 0001 0101", 7, 2),
    ("0000 0001 0001", 8, 2),
    ("0000 0001 1111", 17, 1),
    ("0000 0001 1010", 18, 1),
    ("0000 0001 1001", 19, 1),
    ("0000 0001 0111", 20, 1),
    ("0000 0001 0110", 21, 1),
    ("1111 1010", 0, 12),
    ("1111 1011", 0, 13),
    ("1111 1110", 0, 14),
    ("1111 1111", 0, 15),
    ("0000 0000 1011 0", 1, 6),
    ("0000 0000 1010 1", 1, 7),
    ("0000 0000 1010 0", 2, 5),
    ("0000 0000 1001 1", 3, 4),
    ("0000 0000 1001 0", 5, 3),
    ("0000 0000 1000 1", 9, 2),
    ("0000 0000 1000 0", 10, 2),
    ("0000 0000 1111 1", 22, 1),
    ("0000 0000 1111 0", 23, 1),
    ("0000 0000 1110 1", 24, 1),
    ("0000 0000 1110 0", 25, 1),
    ("0000 0000 1101 1", 26, 1),
    ("0000 0000 0111 11", 0, 16),
    ("0000 0000 0111 10", 0, 17),
    ("0000 0000 0111 01", 0, 18),
    ("0000 0000 0111 00", 0, 19),
    ("0000 0000 0110 11", 0, 20),
    ("0000 0000 0110 10", 0, 21),
    ("0000 0000 0110 01", 0, 22),
    ("0000 0000 0110 00", 0, 23),
    ("0000 0000 0101 11", 0, 24),
    ("0000 0000 0101 10", 0, 25),
    ("0000 0000 0101 01", 0, 26),
    ("0000 0000 0101 00", 0, 27),
    ("0000 0000 0100 11", 0, 28),
    ("0000 0000 0100 10", 0, 29),
    ("0000 0000 0100 01", 0, 30),
    ("0000 0000 0100 00", 0, 31),
    ("0000 0000 0011 000", 0, 32),
    ("0000 0000 0010 111", 0, 33),
    ("0000 0000 0010 110", 0, 34),
    ("0000 0000 0010 101", 0, 35),
    ("0000 0000 0010 100", 0, 36),
    ("0000 0000 0010 011", 0, 37),
    ("0000 0000 0010 010", 0, 38),
    ("0000 0000 0010 001", 0, 39),
    ("0000 0000 0010 000", 0, 40),
    ("0000 0000 0011 111", 1, 8),
    ("0000 0000 0011 110", 1, 9),
    ("0000 0000 0011 101", 1, 10),
    ("0000 0000 0011 100", 1, 11),
    ("0000 0000 0011 011", 1, 12),
    ("0000 0000 0011 010", 1, 13),
    ("0000 0000 0011 001", 1, 14),
    ("0000 0000 0001 0011", 1, 15),
    ("0000 0000 0001 0010", 1, 16),
    ("0000 0000 0001 0001", 1, 17),
    ("0000 0000 0001 0000", 1, 18),
    ("0000 0000 0001 0100", 6, 3),
    ("0000 0000 0001 1010", 11, 2),
    ("0000 0000 0001 1001", 12, 2),
    ("0000 0000 0001 1000", 13, 2),
    ("0000 0000 0001 0111", 14, 2),
    ("0000 0000 0001 0110", 15, 2),
    ("0000 0000 0001 0101", 16, 2),
    ("0000 0000 0001 1111", 27, 1),
    ("0000 0000 0001 1110", 28, 1),
    ("0000 0000 0001 1101", 29, 1),
    ("0000 0000 0001 1100", 30, 1),
    ("0000 0000 0001 1011", 31, 1),
];
