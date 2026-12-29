//! How two channels of Cook share the higher bands: measured, by what `FFmpeg` makes of frames that were written for it. (G.722.1 has no pairs.)

/// Which group each band is in: a group has one share.
#[rustfmt::skip]
pub(crate) const GROUPS: [u8; 50] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 11, 12, 12, 13, 13, 14, 14, 14, 15, 15, 15, 15, 16, 16,
    16, 16, 16, 17, 17, 17, 17, 17, 17, 18, 18, 18, 18, 18, 18, 18, 19, 19, 19, 19, 19, 19, 19,
    19,
];

/// How long the code is of each share that takes two bits otherwise.
#[rustfmt::skip]
pub(crate) const PAIRS_2: [u8; 3] = [
    2, 1, 2,
];

/// How long the code is of each share that takes three bits otherwise.
#[rustfmt::skip]
pub(crate) const PAIRS_3: [u8; 7] = [
    6, 5, 2, 1, 3, 4, 6,
];

/// How long the code is of each share that takes four bits otherwise.
#[rustfmt::skip]
pub(crate) const PAIRS_4: [u8; 15] = [
    8, 8, 7, 6, 5, 4, 3, 1, 3, 4, 5, 6, 7, 8, 8,
];

/// How long the code is of each share that takes five bits otherwise.
#[rustfmt::skip]
pub(crate) const PAIRS_5: [u8; 31] = [
    10, 10, 10, 10, 9, 9, 8, 8, 7, 7, 6, 6, 5, 5, 3, 1, 3, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10,
    10, 10,
];

/// How long the code is of each share that takes six bits otherwise.
#[rustfmt::skip]
pub(crate) const PAIRS_6: [u8; 63] = [
    16, 15, 14, 13, 12, 11, 11, 11, 11, 10, 10, 10, 10, 9, 9, 9, 9, 9, 8, 8, 8, 8, 7, 7, 7, 7, 6,
    6, 5, 5, 3, 1, 4, 5, 5, 6, 6, 7, 7, 7, 7, 8, 8, 8, 8, 9, 9, 9, 9, 10, 10, 10, 10, 10, 11, 11,
    11, 11, 12, 13, 14, 14, 16,
];
