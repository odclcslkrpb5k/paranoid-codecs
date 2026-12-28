//! The standard's tables (SMPTE 314M, §5), taken out of its text by a program.

/// What a number is multiplied by to undo its weight (§5.2.2), and to make eighths of it: 1024 times 16 by the weight across and that down, a column after the
/// other; first of blocks of lines, then of those of two fields. The first number has a weight of its own.
pub(crate) const WEIGHTS: [[u16; 64]; 2] = [
    [
        32768, 16705, 17734, 18205, 18725, 19266, 21407, 22725, 16705, 17032, 18081, 18562, 19091,
        19643, 21826, 23170, 17734, 18081, 19195, 19705, 20267, 20853, 23170, 24598, 18205, 18562,
        19705, 20228, 20806, 21407, 23786, 25251, 18725, 19091, 20267, 20806, 21400, 22018, 24465,
        25972, 19266, 19643, 20853, 21407, 22018, 22654, 25172, 26722, 21407, 21826, 23170, 23786,
        24465, 25172, 27969, 29692, 22725, 23170, 24598, 25251, 25972, 26722, 29692, 31521,
    ],
    [
        32768, 17734, 18725, 21407, 16384, 17734, 18725, 21407, 16705, 18081, 19091, 21826, 16705,
        18081, 19091, 21826, 17734, 19195, 20267, 23170, 17734, 19195, 20267, 23170, 18205, 19705,
        20806, 23786, 18205, 19705, 20806, 23786, 18725, 20267, 21400, 24465, 18725, 20267, 21400,
        24465, 19266, 20853, 22018, 25172, 19266, 20853, 22018, 25172, 21407, 23170, 24465, 27969,
        21407, 23170, 24465, 27969, 22725, 24598, 25972, 29692, 22725, 24598, 25972, 29692,
    ],
];

/// Where the numbers belong in their order (figure 27), a column after the other, for the same two.
pub(crate) const PLACES: [[u8; 64]; 2] = [
    [
        0, 8, 1, 2, 9, 16, 24, 17, 10, 3, 4, 11, 18, 25, 32, 40, 33, 26, 19, 12, 5, 6, 13, 20, 27,
        34, 41, 48, 56, 49, 42, 35, 28, 21, 14, 7, 15, 22, 29, 36, 43, 50, 57, 58, 51, 44, 37, 30,
        23, 31, 38, 45, 52, 59, 60, 53, 46, 39, 47, 54, 61, 62, 55, 63,
    ],
    [
        0, 4, 8, 12, 1, 5, 16, 20, 9, 13, 2, 6, 3, 7, 10, 14, 17, 21, 24, 28, 32, 36, 25, 29, 18,
        22, 11, 15, 19, 23, 26, 30, 33, 37, 40, 44, 48, 52, 41, 45, 34, 38, 27, 31, 35, 39, 42, 46,
        49, 53, 56, 60, 57, 61, 50, 54, 43, 47, 51, 55, 58, 62, 59, 63,
    ],
];

/// Where each area ends in that order (figure 28): so it is with both.
pub(crate) const AREAS: [usize; 4] = [6, 21, 43, 64];
/// What each class adds to the quantization number to find its line in [`STEPS`].
pub(crate) const CLASSES: [usize; 4] = [6, 3, 0, 1];
/// By which power of two numbers of each area are multiplied (table 23), from the largest steps on.
pub(crate) const STEPS: [[u8; 4]; 22] = [
    [3, 3, 4, 4],
    [3, 3, 4, 4],
    [2, 3, 3, 4],
    [2, 3, 3, 4],
    [2, 2, 3, 3],
    [2, 2, 3, 3],
    [1, 2, 2, 3],
    [1, 2, 2, 3],
    [1, 1, 2, 2],
    [1, 1, 2, 2],
    [0, 1, 1, 2],
    [0, 1, 1, 2],
    [0, 0, 1, 1],
    [0, 0, 1, 1],
    [0, 0, 0, 1],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
    [0, 0, 0, 0],
];

/// A code, how many bits it has, how many noughts come first and what number then (table 25; of 1 and 16, 1 and 17, 7 and 1, and 8 and 1 a digit is missing in
/// print: table 24 has their lengths, and with these no code begins another and none is left over). What has a number has a bit for its sign after it.
type Row = (u16, u8, u8, u8);
/// All of table 25, in its order.
const ROWS: [Row; 88] = [
    (0x0, 2, 0, 1),
    (0x2, 3, 0, 2),
    (0x7, 4, 1, 1),
    (0x8, 4, 0, 3),
    (0x9, 4, 0, 4),
    (0x14, 5, 2, 1),
    (0x15, 5, 1, 2),
    (0x16, 5, 0, 5),
    (0x17, 5, 0, 6),
    (0x30, 6, 3, 1),
    (0x31, 6, 4, 1),
    (0x32, 6, 0, 7),
    (0x33, 6, 0, 8),
    (0x68, 7, 5, 1),
    (0x69, 7, 6, 1),
    (0x6a, 7, 2, 2),
    (0x6b, 7, 1, 3),
    (0x6c, 7, 1, 4),
    (0x6d, 7, 0, 9),
    (0x6e, 7, 0, 10),
    (0x6f, 7, 0, 11),
    (0xe0, 8, 7, 1),
    (0xe1, 8, 8, 1),
    (0xe2, 8, 9, 1),
    (0xe3, 8, 10, 1),
    (0xe4, 8, 3, 2),
    (0xe5, 8, 4, 2),
    (0xe6, 8, 2, 3),
    (0xe7, 8, 1, 5),
    (0xe8, 8, 1, 6),
    (0xe9, 8, 1, 7),
    (0xea, 8, 0, 12),
    (0xeb, 8, 0, 13),
    (0xec, 8, 0, 14),
    (0xed, 8, 0, 15),
    (0xee, 8, 0, 16),
    (0xef, 8, 0, 17),
    (0x1e0, 9, 11, 1),
    (0x1e1, 9, 12, 1),
    (0x1e2, 9, 13, 1),
    (0x1e3, 9, 14, 1),
    (0x1e4, 9, 5, 2),
    (0x1e5, 9, 6, 2),
    (0x1e6, 9, 3, 3),
    (0x1e7, 9, 4, 3),
    (0x1e8, 9, 2, 4),
    (0x1e9, 9, 2, 5),
    (0x1ea, 9, 1, 8),
    (0x1eb, 9, 0, 18),
    (0x1ec, 9, 0, 19),
    (0x1ed, 9, 0, 20),
    (0x1ee, 9, 0, 21),
    (0x1ef, 9, 0, 22),
    (0x3e0, 10, 5, 3),
    (0x3e1, 10, 3, 4),
    (0x3e2, 10, 3, 5),
    (0x3e3, 10, 2, 6),
    (0x3e4, 10, 1, 9),
    (0x3e5, 10, 1, 10),
    (0x3e6, 10, 1, 11),
    (0x7ce, 11, 0, 0),
    (0x7cf, 11, 1, 0),
    (0x7d0, 11, 6, 3),
    (0x7d1, 11, 4, 4),
    (0x7d2, 11, 3, 6),
    (0x7d3, 11, 1, 12),
    (0x7d4, 11, 1, 13),
    (0x7d5, 11, 1, 14),
    (0xfac, 12, 2, 0),
    (0xfad, 12, 3, 0),
    (0xfae, 12, 4, 0),
    (0xfaf, 12, 5, 0),
    (0xfb0, 12, 7, 2),
    (0xfb1, 12, 8, 2),
    (0xfb2, 12, 9, 2),
    (0xfb3, 12, 10, 2),
    (0xfb4, 12, 7, 3),
    (0xfb5, 12, 8, 3),
    (0xfb6, 12, 4, 5),
    (0xfb7, 12, 3, 7),
    (0xfb8, 12, 2, 7),
    (0xfb9, 12, 2, 8),
    (0xfba, 12, 2, 9),
    (0xfbb, 12, 2, 10),
    (0xfbc, 12, 2, 11),
    (0xfbd, 12, 1, 15),
    (0xfbe, 12, 1, 16),
    (0xfbf, 12, 1, 17),
];

/// How many bits the longest of those have.
pub(crate) const CODE_BITS: u32 = 12;

/// So many noughts, and then a number, or its negative; `long` is 0 where there is no such code.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Code {
    pub(crate) long: u8,
    pub(crate) run: u8,
    pub(crate) level: u8,
}

/// For the next bits, as many as the longest has.
#[expect(
    clippy::indexing_slicing,
    clippy::as_conversions,
    reason = "done when this is compiled, where a mistake is an error"
)]
pub(crate) static CODES: [Code; 1 << CODE_BITS] = {
    let mut all = [Code { long: 0, run: 0, level: 0 }; 1 << CODE_BITS];
    let mut row = 0;
    while row < ROWS.len() {
        let (code, long, run, level) = ROWS[row];
        let free = CODE_BITS - long as u32;
        let mut at = (code as usize) << free;
        let end = at + (1 << free);
        while at < end {
            all[at] = Code { long, run, level };
            at += 1;
        }
        row += 1;
    }
    all
};
