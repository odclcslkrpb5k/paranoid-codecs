//! The numbers of the format. All but the ways of blocks are those of ITU-T H.26L's fifth test model, a public draft that this
//! format was made from (docs/provenance.md).

/// By how much numbers are multiplied, for each scale, in 2^20ths of a sample after both turns of the transform.
pub(crate) const SCALES: [i32; 32] = [
    3881, 4351, 4890, 5481, 6154, 6914, 7761, 8718, 9781, 10_987, 12_339, 13_828, 15_523, 17_435,
    19_561, 21_873, 24_552, 27_656, 30_847, 34_870, 38_807, 43_747, 49_103, 54_683, 61_694, 68_745,
    77_615, 89_113, 100_253, 109_366, 126_635, 141_533,
];

/// Which scale the colours have, for each of brightness.
pub(crate) const OF_COLOUR: [u8; 32] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 17, 18, 19, 20, 20, 21, 22, 22,
    23, 23, 24, 24, 25, 25,
];

/// Which blocks have numbers, by the number that says it: a bit for each quarter of brightness, and above them 1 for the first numbers of colours, or 2 for all of
/// theirs. Of macroblocks made of nothing else, and of others.
pub(crate) const PATTERNS: [[u8; 48]; 2] = [
    [
        47, 31, 15, 0, 23, 27, 29, 30, 7, 11, 13, 14, 39, 43, 45, 46, 16, 3, 5, 10, 12, 19, 21, 26,
        28, 35, 37, 42, 44, 1, 2, 4, 8, 17, 18, 20, 24, 6, 9, 22, 25, 32, 33, 34, 36, 40, 38, 41,
    ],
    [
        0, 16, 1, 2, 4, 8, 32, 3, 5, 10, 12, 15, 47, 7, 11, 13, 14, 6, 9, 31, 35, 37, 42, 44, 33,
        34, 36, 40, 39, 43, 45, 46, 17, 18, 20, 24, 19, 21, 26, 28, 23, 27, 29, 30, 22, 25, 38, 41,
    ],
];

/// The ways of two blocks, told as one number: how unlikely each is beside its neighbours.
pub(crate) const PAIRS: [(u8, u8); 25] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (0, 2),
    (1, 1),
    (2, 0),
    (3, 0),
    (2, 1),
    (1, 2),
    (0, 3),
    (0, 4),
    (1, 3),
    (2, 2),
    (3, 1),
    (4, 0),
    (4, 1),
    (3, 2),
    (2, 3),
    (1, 4),
    (2, 4),
    (3, 3),
    (4, 2),
    (4, 3),
    (3, 4),
    (4, 4),
];

/// No way there is: what it would be made of is not there.
const NONE: u8 = 9;
/// The ways of a block, the likeliest first, by that of the block above (the first row: there is none) and that on its left (the
/// same). 0 goes on from above, 1 from the left, 2 is the mean of both, 3 the mean of each pair, and 4 goes on slantwise.
pub(crate) const WAYS: [[[u8; 5]; 6]; 6] = [
    [
        [2, NONE, NONE, NONE, NONE],
        [2, 1, NONE, NONE, NONE],
        [1, 2, NONE, NONE, NONE],
        [2, 1, NONE, NONE, NONE],
        [1, 2, NONE, NONE, NONE],
        [1, 2, NONE, NONE, NONE],
    ],
    [
        [0, 2, NONE, NONE, NONE],
        [0, 2, 1, 4, 3],
        [0, 1, 2, 4, 3],
        [0, 2, 1, 4, 3],
        [2, 0, 1, 3, 4],
        [0, 4, 2, 1, 3],
    ],
    [
        [2, 0, NONE, NONE, NONE],
        [2, 1, 0, 4, 3],
        [1, 2, 4, 0, 3],
        [2, 1, 0, 4, 3],
        [2, 1, 4, 3, 0],
        [1, 2, 4, 0, 3],
    ],
    [
        [2, 0, NONE, NONE, NONE],
        [2, 0, 1, 4, 3],
        [1, 2, 0, 4, 3],
        [2, 1, 0, 4, 3],
        [2, 1, 3, 4, 0],
        [2, 4, 1, 0, 3],
    ],
    [
        [0, 2, NONE, NONE, NONE],
        [0, 2, 1, 3, 4],
        [1, 2, 3, 0, 4],
        [2, 0, 1, 3, 4],
        [2, 1, 3, 0, 4],
        [2, 0, 4, 3, 1],
    ],
    [
        [0, 2, NONE, NONE, NONE],
        [0, 2, 4, 1, 3],
        [1, 4, 2, 0, 3],
        [4, 2, 0, 1, 3],
        [2, 0, 1, 4, 3],
        [4, 2, 1, 0, 3],
    ],
];

/// The order of the numbers of a block: for each how far across, and how far down.
pub(crate) const ORDER: [(u8, u8); 16] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (0, 2),
    (1, 1),
    (2, 0),
    (3, 0),
    (2, 1),
    (1, 2),
    (0, 3),
    (1, 3),
    (2, 2),
    (3, 1),
    (3, 2),
    (2, 3),
    (3, 3),
];
/// The same where a block is told in two halves.
pub(crate) const HALVES: [(u8, u8); 16] = [
    (0, 0),
    (1, 0),
    (2, 0),
    (2, 1),
    (2, 2),
    (3, 0),
    (3, 1),
    (3, 2),
    (0, 1),
    (0, 2),
    (1, 1),
    (1, 2),
    (0, 3),
    (1, 3),
    (2, 3),
    (3, 3),
];

/// The order of the blocks of a macroblock: for each how far across, and how far down.
pub(crate) const BLOCKS: [(u8, u8); 16] = [
    (0, 0),
    (1, 0),
    (0, 1),
    (1, 1),
    (2, 0),
    (3, 0),
    (2, 1),
    (3, 1),
    (0, 2),
    (1, 2),
    (0, 3),
    (1, 3),
    (2, 2),
    (3, 2),
    (2, 3),
    (3, 3),
];

/// What the numbers of a block are told as: how many noughts come before one, and its size.
#[derive(Debug)]
pub(crate) struct Codes {
    /// Of the first sixteen.
    pub(crate) first: [(u8, u8); 16],
    /// Of all others so many of the lowest bits say how many noughts; and what is left is the size, less this for so many.
    pub(crate) low: u32,
    pub(crate) less: [i8; 16],
}

/// The first numbers of colours. (The draft has the size of most in a formula: these are its first values.)
pub(crate) const COLOURS: Codes = Codes {
    first: [
        (0, 0),
        (0, 1),
        (0, 2),
        (1, 1),
        (0, 3),
        (1, 2),
        (2, 1),
        (3, 1),
        (0, 4),
        (1, 3),
        (2, 2),
        (3, 2),
        (0, 5),
        (1, 4),
        (2, 3),
        (3, 3),
    ],
    low: 2,
    less: [2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
};
/// The halves of a block that is made of nothing else, where the scale is small.
pub(crate) const FINE: Codes = Codes {
    first: [
        (0, 0),
        (0, 1),
        (1, 1),
        (0, 2),
        (2, 1),
        (0, 3),
        (0, 4),
        (0, 5),
        (3, 1),
        (4, 1),
        (1, 2),
        (1, 3),
        (0, 6),
        (0, 7),
        (0, 8),
        (0, 9),
    ],
    low: 3,
    less: [8, 2, 0, 0, 0, -1, -1, -1, 0, 0, 0, 0, 0, 0, 0, 0],
};
/// All others.
pub(crate) const PLAIN: Codes = Codes {
    first: [
        (0, 0),
        (0, 1),
        (1, 1),
        (2, 1),
        (0, 2),
        (3, 1),
        (4, 1),
        (5, 1),
        (0, 3),
        (1, 2),
        (2, 2),
        (6, 1),
        (7, 1),
        (8, 1),
        (9, 1),
        (0, 4),
    ],
    low: 4,
    less: [4, 2, 2, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0],
};
/// Below which scale blocks made of nothing else are told in halves.
pub(crate) const FINE_BELOW: u8 = 24;
