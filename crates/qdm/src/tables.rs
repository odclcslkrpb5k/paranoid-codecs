//! The numbers of the second format: measured, by what `FFmpeg` 8.0.1 makes of packets that were made to ask for them (docs/plan.md, "`QDesign` Music").
//! Written by a program from those measurements.

/// A code: how many bits, the bits (the first is the lowest), and what it says.
pub(crate) type Code = (u8, u16, u8);

/// What a code says that is followed by the number itself: three bits for how many bits it has, less 1, and those.
pub(crate) const ESCAPE: u8 = 255;

/// How much higher a tone is than the last one, as `far` in `crate::tones` reads it: for tones of 32 steps, 16, 8 and 4.
pub(crate) const OFFSETS: [&[Code]; 4] = [
    &[
        (3, 0x0000, 4),
        (3, 0x0004, 3),
        (3, 0x0003, 8),
        (3, 0x0007, 5),
        (4, 0x000a, 6),
        (4, 0x000e, 7),
        (4, 0x0001, 9),
        (4, 0x0009, 12),
        (4, 0x000d, 10),
        (5, 0x0012, 13),
        (5, 0x0006, 11),
        (6, 0x0022, 16),
        (6, 0x0016, 0),
        (6, 0x0005, 14),
        (6, 0x0025, 15),
        (6, 0x0015, 17),
        (6, 0x0035, 20),
        (7, 0x0076, 19),
        (8, 0x0002, 18),
        (8, 0x0042, 21),
        (8, 0x00b6, 24),
        (9, 0x0182, 23),
        (9, 0x00c2, 22),
        (9, 0x0036, 25),
        (9, 0x0136, 2),
        (10, 0x01c2, 28),
        (10, 0x03c2, 26),
        (11, 0x0482, 27),
        (11, 0x0682, 29),
        (12, 0x0082, 32),
        (12, 0x0882, 30),
        (12, 0x0a82, 31),
        (14, 0x0282, 33),
        (14, 0x2282, 36),
        (14, 0x3282, 35),
        (15, 0x1282, 34),
        (15, 0x5282, ESCAPE),
    ],
    &[
        (3, 0x0006, 4),
        (3, 0x0001, 8),
        (3, 0x0003, 5),
        (4, 0x0000, 3),
        (4, 0x0008, 6),
        (4, 0x0004, 9),
        (4, 0x0002, 7),
        (4, 0x0005, 0),
        (4, 0x0007, 10),
        (4, 0x000f, 12),
        (5, 0x001c, 13),
        (5, 0x001a, 11),
        (5, 0x001d, 16),
        (6, 0x002c, 14),
        (6, 0x000a, 15),
        (6, 0x002d, 17),
        (7, 0x004c, 20),
        (7, 0x002a, 18),
        (7, 0x000d, 19),
        (8, 0x008c, 21),
        (8, 0x006a, 22),
        (8, 0x004d, 24),
        (8, 0x00cd, 23),
        (9, 0x00ea, 25),
        (10, 0x000c, 2),
        (10, 0x020c, 26),
        (10, 0x010c, 28),
        (10, 0x030c, 27),
        (10, 0x01ea, 29),
        (11, 0x07ea, 30),
        (12, 0x0bea, 31),
        (13, 0x03ea, 32),
        (14, 0x13ea, 33),
        (14, 0x33ea, ESCAPE),
    ],
    &[
        (2, 0x0001, 0),
        (3, 0x0006, 4),
        (3, 0x0003, 5),
        (3, 0x0007, 6),
        (4, 0x0008, 7),
        (4, 0x0004, 8),
        (4, 0x000c, 3),
        (5, 0x0010, 9),
        (5, 0x0012, 10),
        (5, 0x001a, 12),
        (6, 0x0022, 11),
        (7, 0x0000, 13),
        (7, 0x0040, 16),
        (7, 0x0020, 14),
        (7, 0x000a, 15),
        (7, 0x004a, 17),
        (7, 0x006a, 18),
        (8, 0x00e0, 24),
        (8, 0x0002, 21),
        (8, 0x0082, 2),
        (8, 0x0042, 20),
        (8, 0x002a, 19),
        (8, 0x00aa, 23),
        (9, 0x0060, 22),
        (9, 0x00c2, 25),
        (9, 0x01c2, 26),
        (10, 0x0160, 27),
        (11, 0x0360, 28),
        (12, 0x0f60, 30),
        (13, 0x0760, 29),
        (13, 0x1760, ESCAPE),
    ],
    &[
        (1, 0x0001, 0),
        (3, 0x0006, 5),
        (4, 0x0008, 4),
        (5, 0x0014, 8),
        (5, 0x001c, 3),
        (6, 0x0000, 7),
        (6, 0x0020, 1),
        (6, 0x0010, 6),
        (6, 0x0004, 9),
        (6, 0x000c, 12),
        (6, 0x002c, 16),
        (6, 0x0002, 13),
        (6, 0x0012, 2),
        (6, 0x0032, 10),
        (6, 0x000a, 20),
        (6, 0x002a, 17),
        (6, 0x001a, 15),
        (6, 0x003a, 14),
        (7, 0x0030, 22),
        (7, 0x0070, 11),
        (7, 0x0064, 21),
        (7, 0x0022, 18),
        (7, 0x0062, 23),
        (8, 0x0024, 19),
        (9, 0x00a4, 24),
        (10, 0x01a4, 25),
        (11, 0x03a4, 26),
        (11, 0x07a4, ESCAPE),
    ],
];

/// How loud a tone is, in parts of kinds 32 and more, and for the six levels of part 14.
pub(crate) const LEVELS: &[Code] = &[
    (3, 0x0000, 2),
    (3, 0x0002, 1),
    (3, 0x0006, 3),
    (3, 0x0001, 0),
    (3, 0x0005, 4),
    (3, 0x0007, 5),
    (4, 0x000c, 6),
    (4, 0x000b, 7),
    (5, 0x0014, 8),
    (5, 0x0013, 9),
    (6, 0x0004, 10),
    (6, 0x0003, 11),
    (6, 0x0023, 12),
    (7, 0x0064, 13),
    (8, 0x00a4, 14),
    (9, 0x0024, 15),
    (10, 0x0124, 16),
    (11, 0x0324, 17),
    (12, 0x0724, 18),
    (12, 0x0f24, ESCAPE),
];

/// How loud a tone is, in parts of kinds below 32.
pub(crate) const LEVELS_OF_FIRST: &[Code] = &[
    (2, 0x0003, 16),
    (3, 0x0000, 17),
    (3, 0x0004, 15),
    (3, 0x0001, 18),
    (3, 0x0005, 14),
    (4, 0x000a, 19),
    (4, 0x000e, 13),
    (5, 0x0012, 20),
    (5, 0x0016, 12),
    (6, 0x0026, 11),
    (7, 0x0002, 21),
    (7, 0x0062, 10),
    (7, 0x0006, 0),
    (8, 0x00c2, 1),
    (8, 0x0022, 22),
    (8, 0x00a2, 9),
    (9, 0x0142, 2),
    (9, 0x0146, 8),
    (9, 0x01c6, 23),
    (10, 0x0042, 7),
    (10, 0x0242, 3),
    (10, 0x0046, 6),
    (10, 0x0246, 4),
    (10, 0x00c6, 5),
    (11, 0x02c6, 24),
    (12, 0x06c6, 25),
    (13, 0x0ec6, 26),
    (13, 0x1ec6, ESCAPE),
];

/// How much quieter a tone is in the other channel.
pub(crate) const SIDE_LEVELS: &[Code] = &[
    (1, 0x0001, 0),
    (2, 0x0000, 1),
    (3, 0x0002, 2),
    (4, 0x0006, 3),
    (5, 0x000e, 4),
    (6, 0x001e, 5),
    (6, 0x003e, ESCAPE),
];

/// How far its wave goes before there, in eighths.
pub(crate) const SIDE_PHASES: &[Code] = &[
    (2, 0x0000, 1),
    (2, 0x0002, 0),
    (2, 0x0003, 7),
    (4, 0x0001, 2),
    (4, 0x0009, 6),
    (4, 0x000d, 3),
    (5, 0x0005, 5),
    (6, 0x0015, 4),
    (6, 0x0035, ESCAPE),
];

/// The level that an entry begins with.
pub(crate) const FIRSTS: &[Code] = &[
    (3, 0x0006, 15),
    (3, 0x0005, 14),
    (3, 0x0003, 12),
    (3, 0x0007, 13),
    (4, 0x0000, 11),
    (4, 0x0008, 16),
    (4, 0x0002, 10),
    (4, 0x0001, 9),
    (4, 0x0009, 17),
    (5, 0x0014, 8),
    (5, 0x000a, 18),
    (6, 0x0004, 0),
    (6, 0x0024, 7),
    (6, 0x002c, 4),
    (6, 0x001c, 5),
    (6, 0x001a, 6),
    (6, 0x003a, 3),
    (7, 0x000c, 19),
    (7, 0x004c, 2),
    (7, 0x003c, 1),
    (8, 0x00fc, 20),
    (9, 0x007c, 21),
    (10, 0x017c, 22),
    (10, 0x037c, ESCAPE),
];

/// Over how many eighths of a packet a level goes to the next, less 1.
pub(crate) const RUNS: &[Code] = &[
    (1, 0x0000, 0),
    (2, 0x0001, 1),
    (3, 0x0003, 2),
    (4, 0x0007, 3),
    (5, 0x000f, 4),
    (5, 0x001f, ESCAPE),
];

/// How far it goes: even numbers are half as far down, odd ones up.
pub(crate) const TURNS: &[Code] = &[
    (2, 0x0001, 2),
    (3, 0x0000, 1),
    (3, 0x0004, 0),
    (3, 0x0002, 4),
    (3, 0x0003, 3),
    (4, 0x000e, 6),
    (4, 0x000f, 5),
    (5, 0x0016, 8),
    (6, 0x0007, 7),
    (6, 0x0027, 10),
    (6, 0x0037, 9),
    (7, 0x0026, 11),
    (7, 0x0066, 12),
    (8, 0x0006, 13),
    (8, 0x0046, 15),
    (8, 0x0017, 17),
    (8, 0x0097, 14),
    (8, 0x00d7, 21),
    (9, 0x0086, 19),
    (9, 0x00c6, 23),
    (9, 0x01c6, 16),
    (10, 0x0186, 25),
    (10, 0x0257, 20),
    (10, 0x0157, 27),
    (10, 0x0357, 22),
    (11, 0x0786, 18),
    (11, 0x0057, 29),
    (12, 0x0386, 24),
    (12, 0x0b86, 31),
    (13, 0x0457, 35),
    (13, 0x1457, 33),
    (13, 0x0c57, 28),
    (13, 0x1c57, ESCAPE),
];

/// How much quieter each 64th of a packet is, for eight bands together.
pub(crate) const FINE: &[Code] = &[
    (1, 0x0001, 2),
    (2, 0x0002, 1),
    (3, 0x0000, 3),
    (4, 0x000c, 0),
    (5, 0x0004, 4),
    (6, 0x0034, 5),
    (7, 0x0054, 6),
    (8, 0x0094, 7),
    (10, 0x0014, 8),
    (10, 0x0114, 9),
    (11, 0x0214, 10),
    (11, 0x0314, 11),
    (12, 0x0614, 12),
    (12, 0x0e14, 13),
    (12, 0x0f14, 14),
    (14, 0x0714, 16),
    (14, 0x2714, 15),
    (15, 0x1714, 17),
    (15, 0x5714, ESCAPE),
    (14, 0x3714, 18),
];

/// How much quieter a band is.
pub(crate) const COARSE: &[Code] = &[
    (2, 0x0002, 15),
    (2, 0x0001, 14),
    (2, 0x0003, 16),
    (4, 0x0000, 13),
    (4, 0x000c, 17),
    (5, 0x0018, 12),
    (5, 0x0014, 11),
    (6, 0x0008, 10),
    (6, 0x0004, 9),
    (7, 0x0028, 18),
    (7, 0x0068, 8),
    (8, 0x0024, 19),
    (8, 0x00a4, 7),
    (8, 0x00e4, 6),
    (9, 0x0164, 20),
    (10, 0x0064, 5),
    (11, 0x0264, 22),
    (11, 0x0664, ESCAPE),
];

/// How much quieter each eighth of a band is.
pub(crate) const MIDDLE: &[Code] = &[
    (1, 0x0001, 16),
    (2, 0x0000, 17),
    (3, 0x0006, 15),
    (4, 0x0002, 18),
    (5, 0x001a, 14),
    (6, 0x000a, 19),
    (7, 0x002a, 13),
    (8, 0x006a, 20),
    (9, 0x00ea, 12),
    (10, 0x01ea, 21),
    (11, 0x03ea, 11),
    (12, 0x07ea, 22),
    (12, 0x0fea, ESCAPE),
];

/// A line that is one of eight: one of eight numbers.
pub(crate) const LINES: &[Code] = &[
    (2, 0x0001, 2),
    (2, 0x0003, 3),
    (3, 0x0000, 1),
    (3, 0x0002, 4),
    (3, 0x0006, 0),
    (4, 0x0004, 5),
    (5, 0x000c, 6),
    (6, 0x001c, 7),
    (6, 0x003c, ESCAPE),
];

/// A line that is told by the last one: how far it is from the last one, the number of one of ten steps.
pub(crate) const STEPS: &[Code] = &[
    (3, 0x0004, 2),
    (3, 0x0002, 6),
    (3, 0x0006, 7),
    (3, 0x0001, 1),
    (3, 0x0005, 3),
    (3, 0x0003, 5),
    (3, 0x0007, 4),
    (4, 0x0000, 0),
    (5, 0x0008, 8),
    (5, 0x0018, ESCAPE),
];

/// The spectrum of a tone that is one of 16, 8 or 4 between two lines: what it adds to the two lines below its own, to that and to three above. Those of the first
/// half; the others are the same backwards with the other sign. Good to about 1 in a million.
pub(crate) const SHAPES: [&[[f32; 6]]; 3] = [
    &[
        [0.001_842, -0.016_945, 1.008_945, -1.005_542, 0.013_704, -0.002_007],
        [0.012_345, -0.062_508, 1.020_834, -1.012_352, 0.041_667, 0.000_002],
        [0.009_746, -0.141_448, 0.983_378, -0.953_946, 0.069_197, 0.033_072],
        [0.003_704, -0.162_501, 0.969_214, -0.941_198, 0.093_748, 0.037_035],
        [-0.001_347, -0.197_327, 0.951_43, -0.920_534, 0.121_479, 0.046_3],
        [-0.007_406, -0.179_164, 0.942_128, -0.930_095, 0.137_499, 0.037_035],
        [-0.012_342, -0.191_925, 0.946_24, -0.932_101, 0.157_21, 0.032_92],
        [-0.020_574, -0.182_666, 0.937_217, -0.932_074, 0.170_038, 0.028_054],
    ],
    &[
        [-0.001_999, -0.308_033, 1.290_531, -1.017_99, 0.025, 0.012_497],
        [0.019_999, -0.070_835, 0.991_666, -0.980_002, 0.064_167, -0.025_004],
        [0.019_999, -0.175_005, 1.035_718, -1.009_995, 0.114_999, 0.014_286],
        [0.000_492, -0.156_878, 1.001_121, -1.001_119, 0.156_878, -0.000_49],
    ],
    &[
        [-0.020_833, -0.178_573, 1.064_287, -0.854_167, 0.017_858, -0.028_567],
        [-0.010_001, -0.160_542, 0.945_391, -0.931_177, 0.122_993, 0.033_334],
    ],
];

/// Whether every row of bits is one code and no more, and the codes have one [`ESCAPE`]. (One of the longest codes is seldom seen, and easily taken for
/// another: this finds it.)
pub(crate) const fn is_whole(mut codes: &[Code]) -> bool {
    /// All that 16 bits can be.
    const ALL: u32 = 1 << 16;
    let (mut sum, mut escapes) = (0u32, 0u8);
    while let [(bits, code, value), rest @ ..] = codes {
        // Two codes are not one if any of the bits that both have differ.
        let mut others = rest;
        while let [(more, other, _), left @ ..] = others {
            let both = if *more < *bits { *more } else { *bits };
            if (*code ^ *other).trailing_zeros() >= u32::from_le_bytes([both, 0, 0, 0]) {
                return false;
            }
            others = left;
        }
        sum = sum.saturating_add(ALL.wrapping_shr(u32::from_le_bytes([*bits, 0, 0, 0])));
        if *value == ESCAPE {
            escapes = escapes.saturating_add(1);
        }
        codes = rest;
    }
    sum == ALL && escapes == 1
}

/// No code is compiled that is not whole.
const _: () = {
    let mut offsets: &[&[Code]] = &OFFSETS;
    while let [own, rest @ ..] = offsets {
        assert!(is_whole(own), "a code of offsets is not whole");
        offsets = rest;
    }
    assert!(is_whole(LEVELS) && is_whole(LEVELS_OF_FIRST), "a code of tones' levels is not whole");
    assert!(is_whole(SIDE_LEVELS) && is_whole(SIDE_PHASES), "a code of two channels is not whole");
    assert!(
        is_whole(FIRSTS) && is_whole(RUNS) && is_whole(TURNS),
        "a code of entries is not whole"
    );
    assert!(is_whole(FINE) && is_whole(COARSE) && is_whole(MIDDLE), "a finer code is not whole");
    assert!(is_whole(LINES) && is_whole(STEPS), "a code of lines is not whole");
};
