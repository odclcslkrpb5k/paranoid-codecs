//! What codes add to samples. All numbers were measured: see the README.

/// How many tables there are.
const COUNT: usize = 24;
/// How many codes of each add to two samples: these are the first. The others do to four.
const PAIRS: [usize; COUNT] = [
    195, 159, 133, 115, 101, 93, 87, 77, 195, 159, 133, 115, 101, 93, 87, 77, 128, 79, 79, 79, 79,
    79, 79, 79,
];
/// Those that add to four samples are two of the first pairs of the table: of so many, one after the other.
const SIDES: [usize; COUNT] =
    [7, 9, 10, 11, 12, 12, 12, 13, 7, 9, 10, 11, 12, 12, 12, 13, 11, 13, 13, 13, 13, 13, 13, 13];
/// From this table on the first of the two changes with each code, and before it the second.
const TURNED: usize = 16;
/// How many codes add something: those after them say what comes.
pub(crate) const CODES: usize = 0xF8;
/// The bytes of all pairs.
const ALL: usize = 5202;

/// What the pairs of each table add: to the left sample, and to the right one.
static STORED: [u8; ALL] = *include_bytes!("pairs.bin");

/// What a line above a cell becomes before the cell is made of it, for each of the last eight of the 16 numbers that a cell has for its table: what is
/// nearest of those that are some steps apart, but for a few at the ends.
#[expect(
    clippy::indexing_slicing,
    reason = "done while it is compiled, where what goes wrong stops the build"
)]
pub(crate) static ROUNDED: [[u8; 128]; 8] = {
    let own = *include_bytes!("rounded.bin");
    let mut all = [[0; 128]; 8];
    let mut at = 0;
    while at < own.len() {
        // (Stored as they are seen, which is twice as much.)
        all[at / 128][at % 128] = own[at] / 2;
        at += 1;
    }
    all
};

/// What a code adds.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Code {
    /// To two samples. Another has to come for the two on their left.
    Two(u16),
    /// To four: the two on the left, and the two on the right.
    Four([u16; 2]),
}

/// Two samples are added to as one number, the left one its lower half: so what goes below 0 there takes 1 from the right one.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_sign_loss,
    clippy::as_conversions,
    reason = "done while it is compiled, where what goes wrong stops the build"
)]
const fn both(at: usize) -> u16 {
    let (left, right) = (STORED[at * 2].cast_signed(), STORED[at * 2 + 1]);
    (left as u16).wrapping_add((right as u16) << 8)
}

/// What each code of each table adds.
#[expect(
    clippy::indexing_slicing,
    reason = "done while it is compiled, where what goes wrong stops the build"
)]
pub(crate) static TABLES: [[Code; CODES]; COUNT] = {
    let mut all = [[Code::Two(0); CODES]; COUNT];
    let (mut table, mut first) = (0, 0);
    while table < COUNT {
        let (pairs, side) = (PAIRS[table], SIDES[table]);
        let mut code = 0;
        while code < CODES {
            all[table][code] = if code < pairs {
                Code::Two(both(first + code))
            } else {
                let (slow, fast) = ((code - pairs) / side, (code - pairs) % side);
                let (left, right) = if table < TURNED { (slow, fast) } else { (fast, slow) };
                Code::Four([both(first + left), both(first + right)])
            };
            code += 1;
        }
        first += pairs;
        table += 1;
    }
    assert!(first * 2 == ALL);
    all
};
