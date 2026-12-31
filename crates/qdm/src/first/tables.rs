//! The codes of the first format, each as those of the second: how many bits, which ones (the first is the lowest), and what they say. They were measured, for which see the README.

use crate::tables::{Code, ESCAPE, is_whole};

/// What a length says that is longer than a packet: no packet with it was ever taken.
pub(crate) const NEVER: u8 = 59;

/// How much louder a band of noise becomes: 1, 3, 5... for 1, 2, 3... steps, and 0, 2, 4... for none, and 1, 2... steps down.
pub(crate) const NOISE: &[Code] = &[
    (2, 0x0000, 0),
    (2, 0x0003, 2),
    (3, 0x0006, 4),
    (3, 0x0001, 1),
    (3, 0x0005, 3),
    (5, 0x0012, 5),
    (5, 0x000A, 6),
    (6, 0x0022, 7),
    (7, 0x0002, 9),
    (7, 0x001A, 8),
    (7, 0x003A, 11),
    (9, 0x0042, 25),
    (9, 0x0142, 21),
    (9, 0x00C2, 23),
    (9, 0x01C2, 13),
    (9, 0x005A, 29),
    (9, 0x00DA, 19),
    (9, 0x01DA, 27),
    (9, 0x017A, 17),
    (9, 0x00FA, 10),
    (9, 0x01FA, 15),
    (10, 0x015A, 31),
    (10, 0x035A, 12),
    (10, 0x027A, 33),
    (11, 0x007A, 14),
    (12, 0x047A, 35),
    (12, 0x0C7A, ESCAPE),
];

/// How long it takes for that, less one, as a far place.
pub(crate) const LENGTHS: &[Code] = &[
    (1, 0x0000, 0),
    (2, 0x0001, 1),
    (4, 0x0003, 2),
    (4, 0x0007, 3),
    (4, 0x000F, 4),
    (5, 0x001B, NEVER),
    (6, 0x002B, 5),
    (7, 0x004B, 6),
    (8, 0x008B, NEVER),
    (9, 0x000B, 7),
    (10, 0x010B, 8),
    (10, 0x030B, ESCAPE),
];

/// How loud a tone is.
pub(crate) const LEVELS: &[Code] = &[
    (2, 0x0003, 16),
    (3, 0x0000, 17),
    (3, 0x0004, 15),
    (3, 0x0001, 18),
    (3, 0x0005, 14),
    (4, 0x000A, 19),
    (4, 0x000E, 13),
    (5, 0x0012, 20),
    (5, 0x0016, 12),
    (6, 0x0026, 11),
    (7, 0x0002, 21),
    (7, 0x0062, 10),
    (7, 0x0006, 0),
    (8, 0x00C2, 1),
    (8, 0x0022, 22),
    (8, 0x00A2, 9),
    (9, 0x0142, 2),
    (9, 0x0146, 8),
    (9, 0x01C6, 23),
    (10, 0x0042, 7),
    (10, 0x0242, 3),
    (10, 0x0046, 6),
    (10, 0x0246, 4),
    (10, 0x00C6, 5),
    (11, 0x02C6, 24),
    (12, 0x06C6, 25),
    (13, 0x0EC6, 26),
    (13, 0x1EC6, ESCAPE),
];

/// How far the next tone is from the last, as a far place. The longest code goes on: see `place` in `first.rs`.
pub(crate) const PLACES: &[Code] = &[
    (2, 0x0001, 0),
    (4, 0x0000, 1),
    (4, 0x000A, 4),
    (4, 0x000E, 8),
    (4, 0x0003, 2),
    (4, 0x0007, 5),
    (5, 0x0018, 6),
    (5, 0x0004, 9),
    (5, 0x000C, 3),
    (5, 0x001C, 12),
    (5, 0x0012, 7),
    (5, 0x0016, 10),
    (5, 0x000F, 11),
    (6, 0x0008, 13),
    (6, 0x0002, 16),
    (6, 0x0022, 14),
    (6, 0x0026, 15),
    (6, 0x002B, 22),
    (6, 0x001B, 23),
    (6, 0x003B, 17),
    (6, 0x001F, 20),
    (6, 0x003F, 24),
    (7, 0x0028, 25),
    (7, 0x0014, 21),
    (7, 0x0054, 26),
    (7, 0x0034, 18),
    (7, 0x0074, 19),
    (7, 0x0006, 27),
    (7, 0x000B, 29),
    (7, 0x004B, 28),
    (8, 0x0068, 30),
    (8, 0x00C6, 33),
    (9, 0x00E8, 31),
    (9, 0x01E8, 34),
    (9, 0x0046, 32),
    (11, 0x0146, 35),
    (11, 0x0346, 36),
    (12, 0x0546, 37),
    (12, 0x0746, 38),
    (12, 0x0F46, 40),
    (13, 0x1D46, 39),
    (14, 0x0D46, 41),
    (15, 0x6D46, 42),
    (16, 0x2D46, 44),
    (16, 0xAD46, ESCAPE),
];

/// How much less loud a tone is in its second channel.
pub(crate) const SIDE_LEVELS: &[Code] = &[
    (1, 0x0001, 1),
    (2, 0x0000, 0),
    (3, 0x0002, 2),
    (4, 0x0006, 3),
    (5, 0x000E, 4),
    (6, 0x001E, 5),
    (7, 0x003E, 6),
    (8, 0x007E, 7),
    (8, 0x00FE, ESCAPE),
];

/// How far behind its wave is there, in eighths of a round.
pub(crate) const SIDE_PHASES: &[Code] = &[
    (2, 0x0000, 1),
    (2, 0x0002, 0),
    (2, 0x0003, 7),
    (4, 0x0001, 2),
    (4, 0x0009, 6),
    (4, 0x000D, 3),
    (5, 0x0005, 5),
    (6, 0x0015, 4),
    (6, 0x0035, ESCAPE),
];

/// No code is compiled that is not whole.
const _: () = {
    assert!(is_whole(NOISE) && is_whole(LENGTHS), "a code of noise is not whole");
    assert!(is_whole(LEVELS) && is_whole(PLACES), "a code of tones is not whole");
    assert!(is_whole(SIDE_LEVELS) && is_whole(SIDE_PHASES), "a code of two channels is not whole");
};
