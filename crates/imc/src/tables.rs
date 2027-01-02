//! The numbers of the format. Nobody published them: they were measured, by blocks made for it and what `FFmpeg` hears in them (docs/provenance.md).

/// What a code can say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Step {
    /// So many steps of 5 dB more than the level it is counted from.
    By(i8),
    /// The level stays, and the band has nothing in it.
    Empty,
    /// It is a larger step, which 4 more bits tell.
    More,
}
use Step::{By, Empty, More};

/// Codes, short ones first: how many bits, the bits, and what they say. Every row of bits begins with one of them.
pub(crate) type Book = [(u8, u16, Step)];

/// Levels counted from the same band of the block before, first set, the first of its books.
const BEFORE_FIRST_A: &Book = &[
    (2, 0b00, By(1)),
    (2, 0b11, By(0)),
    (3, 0b010, By(2)),
    (3, 0b011, By(-1)),
    (4, 0b1000, By(3)),
    (4, 0b1001, By(-2)),
    (4, 0b1010, By(-3)),
    (6, 0b10_1100, By(4)),
    (6, 0b10_1101, By(-4)),
    (7, 0b101_1100, Empty),
    (7, 0b101_1101, By(5)),
    (7, 0b101_1110, By(-5)),
    (8, 0b1011_1110, By(-6)),
    (9, 0b1_0111_1110, By(6)),
    (10, 0b10_1111_1110, By(-7)),
    (11, 0b101_1111_1110, By(7)),
    (11, 0b101_1111_1111, By(8)),
];

/// Levels counted from the same band of the block before, first set, the second of its books.
const BEFORE_FIRST_B: &Book = &[
    (2, 0b00, By(1)),
    (2, 0b01, By(-1)),
    (2, 0b11, By(0)),
    (3, 0b101, By(2)),
    (4, 0b1000, By(-2)),
    (5, 0b10011, By(3)),
    (6, 0b10_0101, By(-3)),
    (7, 0b100_1001, By(4)),
    (8, 0b1001_0000, By(-4)),
    (9, 0b1_0010_0010, By(5)),
    (10, 0b10_0100_0111, By(-5)),
    (11, 0b100_1000_1101, By(-6)),
    (12, 0b1001_0001_1001, By(6)),
    (13, 0b1_0010_0011_0001, By(-7)),
    (14, 0b10_0100_0110_0000, Empty),
    (15, 0b100_1000_1100_0010, By(8)),
    (15, 0b100_1000_1100_0011, By(7)),
];

/// Levels counted from the same band of the block before, first set, the third of its books.
const BEFORE_FIRST_C: &Book = &[
    (1, 0b0, By(0)),
    (2, 0b10, By(1)),
    (3, 0b111, By(-1)),
    (4, 0b1101, By(2)),
    (5, 0b11000, By(-2)),
    (6, 0b11_0010, By(3)),
    (7, 0b110_0111, Empty),
    (8, 0b1100_1101, By(-3)),
    (9, 0b1_1001_1001, By(4)),
    (10, 0b11_0011_0001, By(5)),
    (11, 0b110_0110_0000, By(-4)),
    (12, 0b1100_1100_0010, By(6)),
    (13, 0b1_1001_1000_0111, By(-5)),
    (14, 0b11_0011_0000_1101, By(7)),
    (15, 0b110_0110_0001_1000, By(-6)),
    (16, 0b1100_1100_0011_0010, By(-7)),
    (16, 0b1100_1100_0011_0011, By(8)),
];

/// Levels counted from the same band of the block before, first set, the fourth of its books.
const BEFORE_FIRST_D: &Book = &[
    (1, 0b0, By(1)),
    (2, 0b11, By(0)),
    (4, 0b1000, By(-1)),
    (4, 0b1001, By(2)),
    (4, 0b1011, Empty),
    (5, 0b10101, By(3)),
    (6, 0b10_1001, By(-2)),
    (7, 0b101_0000, By(4)),
    (8, 0b1010_0011, By(-3)),
    (9, 0b1_0100_0100, By(5)),
    (10, 0b10_1000_1010, By(6)),
    (11, 0b101_0001_0111, By(-4)),
    (12, 0b1010_0010_1100, By(7)),
    (13, 0b1_0100_0101_1011, By(8)),
    (14, 0b10_1000_1011_0101, By(-5)),
    (15, 0b101_0001_0110_1000, By(-6)),
    (15, 0b101_0001_0110_1001, By(-7)),
];

/// Levels counted from the same band of the block before, second set, the first of its books.
const BEFORE_SECOND_A: &Book = &[
    (2, 0b00, By(1)),
    (2, 0b01, By(0)),
    (2, 0b11, By(-1)),
    (3, 0b100, By(2)),
    (4, 0b1010, By(-2)),
    (5, 0b10111, By(3)),
    (7, 0b101_1000, Empty),
    (7, 0b101_1001, By(-3)),
    (7, 0b101_1011, By(4)),
    (8, 0b1011_0101, By(-4)),
    (9, 0b1_0110_1001, By(5)),
    (10, 0b10_1101_0000, By(-5)),
    (11, 0b101_1010_0010, By(6)),
    (12, 0b1011_0100_0110, By(-6)),
    (13, 0b1_0110_1000_1111, By(7)),
    (14, 0b10_1101_0001_1100, By(8)),
    (14, 0b10_1101_0001_1101, By(-7)),
];

/// Levels counted from the same band of the block before, second set, the second of its books.
const BEFORE_SECOND_B: &Book = &[
    (2, 0b00, By(1)),
    (2, 0b11, By(0)),
    (3, 0b010, By(-1)),
    (3, 0b011, By(2)),
    (4, 0b1000, By(3)),
    (4, 0b1001, Empty),
    (4, 0b1011, By(-2)),
    (5, 0b10100, By(-3)),
    (6, 0b10_1011, By(4)),
    (7, 0b101_0100, By(-4)),
    (8, 0b1010_1011, By(5)),
    (9, 0b1_0101_0100, By(6)),
    (10, 0b10_1010_1011, By(-5)),
    (11, 0b101_0101_0100, By(7)),
    (12, 0b1010_1010_1010, By(-6)),
    (13, 0b1_0101_0101_0110, By(-7)),
    (13, 0b1_0101_0101_0111, By(8)),
];

/// Levels counted from the same band of the block before, second set, the third of its books.
const BEFORE_SECOND_C: &Book = &[
    (2, 0b00, By(1)),
    (2, 0b11, By(0)),
    (3, 0b010, Empty),
    (3, 0b100, By(-1)),
    (3, 0b101, By(2)),
    (4, 0b0111, By(-2)),
    (5, 0b01101, By(3)),
    (6, 0b01_1001, By(-3)),
    (7, 0b011_0001, By(4)),
    (8, 0b0110_0001, By(-4)),
    (9, 0b0_1100_0001, By(5)),
    (10, 0b01_1000_0001, By(6)),
    (11, 0b011_0000_0001, By(-5)),
    (12, 0b0110_0000_0001, By(7)),
    (13, 0b0_1100_0000_0001, By(-6)),
    (14, 0b01_1000_0000_0000, By(-7)),
    (14, 0b01_1000_0000_0001, By(8)),
];

/// Levels counted from the band below, first set, the first of its books.
const BELOW_FIRST_A: &Book = &[
    (2, 0b01, By(-1)),
    (2, 0b10, By(0)),
    (2, 0b11, By(1)),
    (3, 0b001, By(2)),
    (4, 0b0000, By(-2)),
    (5, 0b00011, By(3)),
    (6, 0b00_0101, By(-3)),
    (7, 0b000_1000, By(4)),
    (8, 0b0001_0010, By(-4)),
    (9, 0b0_0010_0111, Empty),
    (10, 0b00_0100_1100, By(5)),
    (11, 0b000_1001_1010, By(-5)),
    (12, 0b0001_0011_0110, By(6)),
    (13, 0b0_0010_0110_1111, By(-6)),
    (14, 0b00_0100_1101_1101, By(7)),
    (15, 0b000_1001_1011_1000, By(-7)),
    (16, 0b0001_0011_0111_0010, More),
    (16, 0b0001_0011_0111_0011, By(8)),
];

/// Levels counted from the band below, first set, the second of its books.
const BELOW_FIRST_B: &Book = &[
    (2, 0b00, By(1)),
    (2, 0b10, By(-1)),
    (2, 0b11, By(0)),
    (3, 0b011, By(2)),
    (4, 0b0101, By(3)),
    (5, 0b01000, By(-2)),
    (6, 0b01_0011, By(4)),
    (7, 0b010_0100, By(-3)),
    (8, 0b0100_1010, By(5)),
    (9, 0b0_1001_0111, By(-4)),
    (10, 0b01_0010_1101, Empty),
    (11, 0b010_0101_1001, By(6)),
    (12, 0b0100_1011_0001, By(-5)),
    (13, 0b0_1001_0110_0001, By(7)),
    (14, 0b01_0010_1100_0000, By(-6)),
    (15, 0b010_0101_1000_0010, By(8)),
    (16, 0b0100_1011_0000_0110, By(-7)),
    (16, 0b0100_1011_0000_0111, More),
];

/// Levels counted from the band below, first set, the third of its books.
const BELOW_FIRST_C: &Book = &[
    (1, 0b1, By(0)),
    (2, 0b01, By(1)),
    (3, 0b000, By(-1)),
    (4, 0b0011, By(2)),
    (5, 0b00100, By(-2)),
    (6, 0b00_1011, Empty),
    (7, 0b001_0101, By(3)),
    (8, 0b0010_1000, By(-3)),
    (9, 0b0_0101_0010, By(4)),
    (10, 0b00_1010_0111, By(-4)),
    (11, 0b001_0100_1101, By(5)),
    (12, 0b0010_1001_1000, By(-5)),
    (13, 0b0_0101_0011_0011, By(6)),
    (14, 0b00_1010_0110_0101, By(-6)),
    (15, 0b001_0100_1100_1000, By(7)),
    (16, 0b0010_1001_1001_0011, By(-7)),
    (17, 0b0_0101_0011_0010_0100, By(8)),
    (17, 0b0_0101_0011_0010_0101, More),
];

/// Levels counted from the band below, first set, the fourth of its books.
const BELOW_FIRST_D: &Book = &[
    (1, 0b1, By(0)),
    (2, 0b01, By(1)),
    (3, 0b001, By(-1)),
    (4, 0b0000, Empty),
    (5, 0b00010, By(2)),
    (6, 0b00_0110, By(-2)),
    (7, 0b000_1110, By(3)),
    (8, 0b0001_1111, By(-3)),
    (9, 0b0_0011_1101, By(-4)),
    (10, 0b00_0111_1001, By(4)),
    (11, 0b000_1111_0001, By(-5)),
    (12, 0b0001_1110_0000, By(-6)),
    (13, 0b0_0011_1100_0010, By(5)),
    (14, 0b00_0111_1000_0111, By(-7)),
    (15, 0b000_1111_0000_1101, By(6)),
    (16, 0b0001_1110_0001_1001, By(7)),
    (17, 0b0_0011_1100_0011_0000, By(8)),
    (17, 0b0_0011_1100_0011_0001, More),
];

/// Levels counted from the band below, second set, the first of its books.
const BELOW_SECOND_A: &Book = &[
    (3, 0b000, By(1)),
    (3, 0b011, By(6)),
    (3, 0b100, By(2)),
    (3, 0b101, By(3)),
    (3, 0b110, By(5)),
    (3, 0b111, By(4)),
    (4, 0b0100, By(0)),
    (4, 0b0101, By(7)),
    (5, 0b00100, More),
    (5, 0b00101, By(8)),
    (5, 0b00111, By(-1)),
    (6, 0b00_1101, Empty),
    (7, 0b001_1000, By(-2)),
    (8, 0b0011_0011, By(-3)),
    (9, 0b0_0110_0101, By(-4)),
    (10, 0b00_1100_1000, By(-5)),
    (11, 0b001_1001_0010, By(-6)),
    (11, 0b001_1001_0011, By(-7)),
];

/// Levels counted from the band below, second set, the second of its books.
const BELOW_SECOND_B: &Book = &[
    (2, 0b11, By(1)),
    (3, 0b011, By(2)),
    (3, 0b100, By(0)),
    (3, 0b101, By(-1)),
    (4, 0b0011, By(-2)),
    (4, 0b0100, By(5)),
    (4, 0b0101, By(3)),
    (5, 0b00000, By(-3)),
    (5, 0b00011, By(7)),
    (5, 0b00100, By(6)),
    (5, 0b00101, By(4)),
    (6, 0b00_0011, By(-4)),
    (6, 0b00_0100, More),
    (6, 0b00_0101, By(8)),
    (7, 0b000_0101, By(-5)),
    (8, 0b0000_1000, Empty),
    (9, 0b0_0001_0010, By(-7)),
    (9, 0b0_0001_0011, By(-6)),
];

/// Levels counted from the band below, second set, the third of its books.
const BELOW_SECOND_C: &Book = &[
    (2, 0b00, By(0)),
    (2, 0b11, By(1)),
    (3, 0b010, By(2)),
    (3, 0b100, By(-1)),
    (3, 0b101, By(-2)),
    (4, 0b0111, By(3)),
    (5, 0b01100, By(-3)),
    (6, 0b01_1011, Empty),
    (7, 0b011_0100, By(4)),
    (8, 0b0110_1010, By(-4)),
    (9, 0b0_1101_0111, By(5)),
    (10, 0b01_1010_1101, By(-5)),
    (11, 0b011_0101_1000, By(6)),
    (12, 0b0110_1011_0010, By(-6)),
    (13, 0b0_1101_0110_0110, By(-7)),
    (14, 0b01_1010_1100_1111, By(7)),
    (15, 0b011_0101_1001_1100, By(8)),
    (15, 0b011_0101_1001_1101, More),
];

/// Levels counted from the band below, second set, the fourth of its books.
const BELOW_SECOND_D: &Book = &[
    (2, 0b00, By(0)),
    (2, 0b10, By(1)),
    (2, 0b11, By(-1)),
    (3, 0b011, Empty),
    (4, 0b0100, By(2)),
    (5, 0b01011, By(-2)),
    (6, 0b01_0101, By(3)),
    (7, 0b010_1000, By(-3)),
    (8, 0b0101_0011, By(-4)),
    (9, 0b0_1010_0100, By(4)),
    (10, 0b01_0100_1010, By(-5)),
    (11, 0b010_1001_0111, By(-6)),
    (12, 0b0101_0010_1100, By(5)),
    (13, 0b0_1010_0101_1010, By(-7)),
    (14, 0b01_0100_1011_0111, By(6)),
    (15, 0b010_1001_0110_1100, By(7)),
    (16, 0b0101_0010_1101_1010, More),
    (16, 0b0101_0010_1101_1011, By(8)),
];

/// The book of a band.
pub(crate) fn book(is_below: bool, is_second: bool, band: usize) -> &'static Book {
    match (is_below, is_second) {
        (false, false) => match band {
            0..=5 => BEFORE_FIRST_A,
            6..=13 => BEFORE_FIRST_B,
            14..=27 => BEFORE_FIRST_C,
            _ => BEFORE_FIRST_D,
        },
        (false, true) => match band {
            0 | 2 | 7..=16 => BEFORE_SECOND_A,
            1 | 3..=6 | 17..=20 => BEFORE_SECOND_B,
            _ => BEFORE_SECOND_C,
        },
        (true, false) => match band {
            0..=6 => BELOW_FIRST_A,
            7..=20 => BELOW_FIRST_B,
            21..=27 => BELOW_FIRST_C,
            _ => BELOW_FIRST_D,
        },
        (true, true) => match band {
            0 | 1 => BELOW_SECOND_A,
            2 => BELOW_SECOND_B,
            3..=19 => BELOW_SECOND_C,
            _ => BELOW_SECOND_D,
        },
    }
}

/// What a line stands for in the first set, times how loud the band is: one size for one bit, then two, four, eight, 16 and 32 for six bits, small ones first.
const FIRST: [f32; 63] = [
    2.3884, 1.3397, 4.0971, 0.7659, 2.1060, 3.5133, 5.2204, 0.3939, 0.9916, 1.6845, 2.4263, 3.1726,
    3.9269, 4.7972, 6.0169, 0.2043, 0.5238, 0.8351, 1.1671, 1.5295, 1.9145, 2.2969, 2.6807, 3.0494,
    3.4042, 3.7828, 4.1919, 4.6391, 5.1335, 5.8560, 6.9302, 0.1062, 0.2906, 0.4532, 0.6111, 0.7703,
    0.9342, 1.1038, 1.2810, 1.4651, 1.6556, 1.8499, 2.0455, 2.2390, 2.4296, 2.6254, 2.8204, 3.0045,
    3.1841, 3.3657, 3.5532, 3.7465, 3.9476, 4.1551, 4.3706, 4.6008, 4.8414, 5.0993, 5.4035, 5.8085,
    6.2892, 7.0237, 9.2028,
];

/// What a line stands for in the second set, times how loud the band is: one size for one bit, then two, four, eight, 16 and 32 for six bits, small ones first.
const SECOND: [f32; 63] = [
    2.4575, 1.3481, 4.1816, 0.7262, 2.1440, 3.7400, 5.7548, 0.3158, 1.0027, 1.8170, 2.7193, 3.6634,
    4.5763, 5.6288, 7.1033, 0.1633, 0.4806, 0.8418, 1.2407, 1.6701, 2.1198, 2.5920, 3.0758, 3.5721,
    4.0419, 4.5377, 5.0655, 5.6595, 6.3351, 7.4945, 14.9249, 0.0841, 0.2470, 0.4086, 0.5778,
    0.7603, 0.9538, 1.1564, 1.3665, 1.5855, 1.8091, 2.0379, 2.2751, 2.5157, 2.7591, 3.0054, 3.2560,
    3.5083, 3.7529, 3.9956, 4.2445, 4.5026, 4.7704, 5.0499, 5.3498, 5.6719, 6.0186, 6.4238, 7.0034,
    7.6996, 8.7746, 13.2560, 17.6195,
];

/// The same for one to three bits, in a band of which lines are left out, first set.
const FIRST_THIN: [f32; 7] = [2.1468, 1.7616, 3.5963, 0.9841, 2.1306, 3.2552, 4.6066];

/// The same for one to three bits, in a band of which lines are left out, second set.
const SECOND_THIN: [f32; 7] = [2.1648, 1.8236, 3.5751, 0.9773, 2.1608, 3.4355, 4.9897];

/// What a code of 1 to 6 bits stands for, times how loud its band is. They go from the largest down to the smallest, and then, with the other sign, up again.
pub(crate) fn line(is_second: bool, is_thin: bool, bits: u8, code: u16) -> f32 {
    let (whole, thin) = if is_second { (&SECOND, &SECOND_THIN) } else { (&FIRST, &FIRST_THIN) };
    let half = 1usize.wrapping_shl(u32::from(bits).wrapping_sub(1));
    let own: Option<&[f32]> = match bits {
        1..=3 if is_thin => Some(thin.as_slice()),
        1..=6 => Some(whole.as_slice()),
        _ => None,
    };
    let Some(own) = own else { return 0.0 };
    // (Those of fewer bits go before them, and are one less than these.)
    let at = |own: usize| half.wrapping_sub(1).wrapping_add(own);
    let code = usize::from(code);
    match code.checked_sub(half) {
        None => own.get(at(half.wrapping_sub(1).wrapping_sub(code))).copied().unwrap_or(0.0),
        Some(small) => -own.get(at(small)).copied().unwrap_or(0.0),
    }
}
