//! The code tables of ITU-T T.4, as the Recommendation prints them, and the lookup tables made from
//! them when compiling.

/// White runs of 0 to 63 (T.4, Table 2, terminating codes).
pub(crate) const WHITE: [&str; 64] = [
    "00110101", "000111", "0111", "1000", "1011", "1100", "1110", "1111", "10011", "10100",
    "00111", "01000", "001000", "000011", "110100", "110101", "101010", "101011", "0100111",
    "0001100", "0001000", "0010111", "0000011", "0000100", "0101000", "0101011", "0010011",
    "0100100", "0011000", "00000010", "00000011", "00011010", "00011011", "00010010", "00010011",
    "00010100", "00010101", "00010110", "00010111", "00101000", "00101001", "00101010", "00101011",
    "00101100", "00101101", "00000100", "00000101", "00001010", "00001011", "01010010", "01010011",
    "01010100", "01010101", "00100100", "00100101", "01011000", "01011001", "01011010", "01011011",
    "01001010", "01001011", "00110010", "00110011", "00110100",
];
/// White runs of 64 to 1728 in steps of 64 (T.4, Table 3a, make-up codes).
pub(crate) const WHITE_LONG: [&str; 27] = [
    "11011",
    "10010",
    "010111",
    "0110111",
    "00110110",
    "00110111",
    "01100100",
    "01100101",
    "01101000",
    "01100111",
    "011001100",
    "011001101",
    "011010010",
    "011010011",
    "011010100",
    "011010101",
    "011010110",
    "011010111",
    "011011000",
    "011011001",
    "011011010",
    "011011011",
    "010011000",
    "010011001",
    "010011010",
    "011000",
    "010011011",
];
/// Black runs of 0 to 63 (T.4, Table 2).
pub(crate) const BLACK: [&str; 64] = [
    "0000110111",
    "010",
    "11",
    "10",
    "011",
    "0011",
    "0010",
    "00011",
    "000101",
    "000100",
    "0000100",
    "0000101",
    "0000111",
    "00000100",
    "00000111",
    "000011000",
    "0000010111",
    "0000011000",
    "0000001000",
    "00001100111",
    "00001101000",
    "00001101100",
    "00000110111",
    "00000101000",
    "00000010111",
    "00000011000",
    "000011001010",
    "000011001011",
    "000011001100",
    "000011001101",
    "000001101000",
    "000001101001",
    "000001101010",
    "000001101011",
    "000011010010",
    "000011010011",
    "000011010100",
    "000011010101",
    "000011010110",
    "000011010111",
    "000001101100",
    "000001101101",
    "000011011010",
    "000011011011",
    "000001010100",
    "000001010101",
    "000001010110",
    "000001010111",
    "000001100100",
    "000001100101",
    "000001010010",
    "000001010011",
    "000000100100",
    "000000110111",
    "000000111000",
    "000000100111",
    "000000101000",
    "000001011000",
    "000001011001",
    "000000101011",
    "000000101100",
    "000001011010",
    "000001100110",
    "000001100111",
];
/// Black runs of 64 to 1728 in steps of 64 (T.4, Table 3a).
pub(crate) const BLACK_LONG: [&str; 27] = [
    "0000001111",
    "000011001000",
    "000011001001",
    "000001011011",
    "000000110011",
    "000000110100",
    "000000110101",
    "0000001101100",
    "0000001101101",
    "0000001001010",
    "0000001001011",
    "0000001001100",
    "0000001001101",
    "0000001110010",
    "0000001110011",
    "0000001110100",
    "0000001110101",
    "0000001110110",
    "0000001110111",
    "0000001010010",
    "0000001010011",
    "0000001010100",
    "0000001010101",
    "0000001011010",
    "0000001011011",
    "0000001100100",
    "0000001100101",
];
/// Runs of 1792 to 2560 in steps of 64, for both colours (T.4, Table 3b).
pub(crate) const EXTENDED: [&str; 13] = [
    "00000001000",
    "00000001100",
    "00000001101",
    "000000010010",
    "000000010011",
    "000000010100",
    "000000010101",
    "000000010110",
    "000000010111",
    "000000011100",
    "000000011101",
    "000000011110",
    "000000011111",
];

/// The longest run code (T.4, Table 3a: the black make-up codes from 512).
pub(crate) const LONGEST: u32 = 13;
/// The entries of a lookup table: one for each value of the next [`LONGEST`] bits.
const ENTRIES: usize = 1 << LONGEST;

/// For each value of the next [`LONGEST`] bits, the run its code stands for (at most 2560: 12 bits)
/// above the code's length (at most 13: 4 bits); 0 where no code begins so.
pub(crate) type Lookup = [u16; ENTRIES];
/// White runs.
pub(crate) static WHITE_RUNS: Lookup = lookup(&WHITE, &WHITE_LONG);
/// Black runs.
pub(crate) static BLACK_RUNS: Lookup = lookup(&BLACK, &BLACK_LONG);

const fn lookup(short: &[&str; 64], long: &[&str; 27]) -> Lookup {
    let mut table = [0u16; ENTRIES];
    fill(&mut table, short, 0, 1);
    fill(&mut table, long, 64, 64);
    fill(&mut table, &EXTENDED, 1792, 64);
    table
}

/// Enters `codes`, which stand for `first`, `first + step`, ...
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "when compiling only, where a mistake is a build error"
)]
const fn fill<const N: usize>(table: &mut Lookup, codes: &[&str; N], first: u16, step: u16) {
    let (mut n, mut run) = (0, first);
    while n < N {
        let code = codes[n].as_bytes();
        // The code's bits as a number, then every value of LONGEST bits that begins with them.
        let (mut value, mut len) = (0usize, 0u16);
        let mut i = 0;
        while i < code.len() {
            value = value * 2 + if code[i] == b'1' { 1 } else { 0 };
            len += 1;
            i += 1;
        }
        let share = ENTRIES >> code.len();
        let mut at = value * share;
        let end = at + share;
        while at < end {
            // Two codes cannot begin alike.
            assert!(table[at] == 0);
            table[at] = run << 4 | len;
            at += 1;
        }
        run += step;
        n += 1;
    }
}
