//! Codes, runs and steps. Where they come from: see the README.

use crate::Error;

/// Why a picture could not be read whose own codes are none.
pub(crate) const NO_BOOK: Error = Error::Corrupt("codes that are none");

/// The codes of heads of blocks: how many bits come after in each row. The last is used if none is named.
pub(crate) static HEADS: [&[u8]; 8] = [
    &[0, 4, 5, 4, 4, 4, 6, 6],
    &[0, 2, 2, 3, 3, 3, 3, 5, 3, 2, 2, 2],
    &[0, 2, 3, 4, 3, 3, 3, 3, 4, 3, 2, 2],
    &[0, 3, 4, 4, 3, 3, 3, 3, 3, 2, 2, 2],
    &[0, 4, 4, 3, 3, 3, 3, 2, 3, 3, 2, 1, 1],
    &[0, 4, 4, 4, 4, 3, 3, 3, 2],
    &[0, 4, 4, 4, 4, 3, 3, 2, 2, 2],
    &[0, 4, 4, 4, 3, 3, 2, 3, 2, 2, 2, 2],
];

/// And those of what is in blocks.
pub(crate) static BLOCKS: [&[u8]; 8] = [
    &[1, 2, 3, 4, 4, 7, 5, 5, 4, 1],
    &[2, 3, 4, 4, 4, 7, 5, 4, 3, 3, 2],
    &[2, 4, 5, 5, 5, 5, 6, 4, 4, 3, 1, 1],
    &[3, 3, 4, 4, 5, 6, 6, 4, 4, 3, 2, 1, 1],
    &[3, 4, 4, 5, 5, 5, 6, 5, 4, 2, 2],
    &[3, 4, 5, 5, 5, 5, 6, 4, 3, 3, 2, 1, 1],
    &[3, 4, 5, 5, 5, 6, 5, 4, 3, 3, 2, 1, 1],
    &[3, 4, 4, 5, 5, 5, 6, 5, 5],
];

/// How many symbols there are.
pub(crate) const SYMBOLS: usize = 256;
/// The table of runs and numbers that is used if none is named.
pub(crate) const USUAL: usize = 8;
/// The bytes of all nine.
const RUNS: usize = 4608;
/// What is stored for the symbol after which nothing more comes in a block,
pub(crate) const END: u8 = 255;
/// for the one after which a run and a number come as they are,
pub(crate) const TOLD: u8 = 254;
/// and from here on no run has any value: one that is none, too.
pub(crate) const RUN_END: u8 = 64;

/// For each symbol how many places stay empty, and the number of what comes then: 1, -1, 2, -2 and so on, from 1.
static STORED: [u8; RUNS] = *include_bytes!("runs.bin");

/// For each symbol how many places stay empty, and the number of what comes then.
pub(crate) type Symbols = [[u8; 2]; SYMBOLS];

/// One of the tables of runs and numbers, as it is without pairs of symbols that change places.
pub(crate) fn runs(table: usize) -> Symbols {
    let mut own = [[END, 0]; SYMBOLS];
    let from = STORED.as_chunks::<2>().0.chunks(SYMBOLS).nth(table).unwrap_or_default();
    for (to, from) in own.iter_mut().zip(from) {
        *to = *from;
    }
    own
}

/// How many steps Indeo 5 has: those above the last are as the last.
const LEVELS: usize = 24;
/// The places of a block.
pub(crate) const PLACES: usize = 64;
/// And of one of 4 by 4.
pub(crate) const FEW: usize = 16;
/// How many tables there are for blocks of 8 by 8: of light, and of the four bands of it; each for blocks that stand alone, and for others.
const LARGE: usize = 10;
/// The bytes of those.
const BEFORE: usize = LARGE * LEVELS * PLACES;
/// And of all.
const ALL: usize = BEFORE + 2 * LEVELS * FEW;

/// How far apart the values are that a number at each place tells, in Indeo 5: twice that much less two, in the order they are
/// stored. (None is less than two; so the file has zeros, by which tools see that it is no text.)
static STEPS: [u8; ALL] = *include_bytes!("steps.bin");

/// The last step of Indeo 4.
const LAST: i32 = 31;
/// How many of its tables there are for blocks of 8 by 8, and as many again for those that are made of others.
const OLD_LARGE: usize = 9;
/// The numbers of those before the ones for blocks of 4 by 4.
const OLD_BEFORE: usize = 2 * OLD_LARGE * PLACES;
/// The bytes of all: five tables are there for blocks of 4 by 4 too.
const OLD: usize = 2 * (OLD_BEFORE + 2 * 5 * FEW);
/// How many bits of a product with those are less than one.
const PARTS: u32 = 9;

/// How far apart the values of Indeo 4 are at step 1, in parts of 512: row by row, two bytes each, the low one first.
static BASES: [u8; OLD] = *include_bytes!("bases.bin");

/// How far apart values are, for each place in the order they are stored.
pub(crate) type Steps = [u16; PLACES];

/// How a block is made of its values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    /// They are its samples.
    Plain,
    /// Columns and then rows of slanted lines, or only one of them.
    Slant,
    SlantRows,
    SlantColumns,
    /// The same of what is as high up to the middle as it is low from there on.
    Haar,
    HaarRows,
    HaarColumns,
}

/// Where the steps of a band are from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Table {
    /// Of light in Indeo 5: all, or one of the bands 1 to 4.
    Light(u8),
    /// Of its colours.
    Colours,
    /// One of those of Indeo 4.
    Old(u8),
}

/// What the blocks of a band are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Way {
    pub(crate) turn: Turn,
    pub(crate) table: Table,
    /// They are of 4 by 4, and not of 8 by 8.
    pub(crate) is_small: bool,
    /// The first value of those that stand alone is told as how much it is above that of the block before.
    pub(crate) is_carried: bool,
    /// In which order values are stored: see [`ORDERS`].
    pub(crate) order: u8,
}

impl Way {
    /// Those of light in Indeo 5: all, or one of its four bands.
    pub(crate) fn light(band: Option<u8>) -> Self {
        let (turn, order) = match band {
            None | Some(0) => (Turn::Slant, 0),
            Some(1) => (Turn::SlantRows, 3),
            Some(2) => (Turn::SlantColumns, 2),
            Some(_) => (Turn::Plain, 2),
        };
        let table = Table::Light(band.map_or(0, |own| own.saturating_add(1)));
        Self { turn, table, is_small: false, is_carried: band.unwrap_or(0) == 0, order }
    }

    /// And those of its colours.
    pub(crate) const COLOURS: Self = Self {
        turn: Turn::Slant,
        table: Table::Colours,
        is_small: true,
        is_carried: true,
        order: 5,
    };

    /// Those of Indeo 4, by the numbers of the transform, the order and the steps.
    pub(crate) fn old(turn: u8, order: u8, table: u8) -> Result<Self, Error> {
        let (turn, is_small) = match turn {
            0 => (Turn::Haar, false),
            1 => (Turn::HaarRows, false),
            2 => (Turn::HaarColumns, false),
            3 => (Turn::Plain, false),
            4 => (Turn::Slant, false),
            5 => (Turn::SlantRows, false),
            6 => (Turn::SlantColumns, false),
            10 => (Turn::Haar, true),
            11 => (Turn::Slant, true),
            13 => (Turn::HaarRows, true),
            14 => (Turn::HaarColumns, true),
            15 => (Turn::SlantRows, true),
            16 => (Turn::SlantColumns, true),
            _ => return Err(Error::Unsupported("a transform that is not known")),
        };
        // (Many numbers mean the same.)
        let table = match table {
            0 | 2 | 6 | 10 | 15 => 0,
            1 | 4 | 8 | 11 | 16 => 1,
            3 | 17 | 18 => 2,
            5 | 19 | 20 => 3,
            7 | 21 => 4,
            9 => 5,
            12 => 6,
            13 => 7,
            14 => 8,
            _ => return Err(Error::Unsupported("steps that are not known")),
        };
        if is_small && table > 4 {
            return Err(Error::Corrupt("steps of other blocks"));
        }
        let order = match order {
            10..=14 => 2,
            own => own,
        };
        match ORDERS.get(usize::from(order)) {
            None => Err(Error::Unsupported("an order that is not known")),
            Some(_) if (order >= 5) != is_small => Err(Error::Corrupt("the order of other blocks")),
            Some(_) => {
                Ok(Self { turn, table: Table::Old(table), is_small, is_carried: true, order })
            }
        }
    }

    /// How many values a block has.
    pub(crate) fn count(self) -> usize {
        if self.is_small { FEW } else { PLACES }
    }

    /// How far apart values are, for each place in the order they are stored.
    pub(crate) fn steps(self, is_moved: bool, step: i32, to: &mut Steps) {
        let moved = usize::from(is_moved);
        let (first, table) = match self.table {
            Table::Light(0) => (0, moved),
            Table::Light(own) => {
                (0, moved.wrapping_mul(4).wrapping_add(1).wrapping_add(own.into()))
            }
            Table::Colours => (BEFORE, moved),
            Table::Old(own) => {
                self.old_steps(usize::from(own).wrapping_mul(2).wrapping_add(moved), step, to);
                return;
            }
        };
        let level = usize::try_from(step.max(0)).unwrap_or(0).min(LEVELS.wrapping_sub(1));
        let at = table.wrapping_mul(LEVELS).wrapping_add(level).wrapping_mul(self.count());
        let from = STEPS.get(first.wrapping_add(at)..).unwrap_or_default();
        for (to, from) in to.iter_mut().zip(from) {
            *to = u16::from(*from).wrapping_shr(1).wrapping_add(1);
        }
    }

    fn old_steps(self, table: usize, step: i32, to: &mut Steps) {
        let step = u32::try_from(step.clamp(0, LAST)).unwrap_or(0);
        let first = if self.is_small { OLD_BEFORE } else { 0 };
        let first = first.wrapping_add(table.wrapping_mul(self.count()));
        let all = BASES.as_chunks::<2>().0.get(first..).unwrap_or_default();
        for (to, place) in to.iter_mut().zip(self.places()).take(self.count()) {
            // (Rows of small blocks are of four.)
            let row = if self.is_small { place.wrapping_shr(1) & !3 } else { place & !7 };
            let base = all.get(usize::from(row | (place & 7))).copied().unwrap_or_default();
            let own = u32::from(u16::from_le_bytes(base)).wrapping_mul(step).wrapping_shr(PARTS);
            *to = u16::try_from(own.max(1)).unwrap_or(1);
        }
    }

    /// Where each value goes, in the order they are stored: 8 to a row, in blocks of 4 by 4 too.
    pub(crate) fn places(self) -> &'static [u8; PLACES] {
        ORDERS.get(usize::from(self.order)).unwrap_or(&ORDERS[0])
    }
}

/// The orders in which values are stored, as Indeo 4 numbers them; those from 5 on are of blocks of 4 by 4.
static ORDERS: [[u8; PLACES]; 10] = [
    slanted(8),
    FOLDED,
    straight(8, 8, 1),
    straight(8, 1, 8),
    slanted(8),
    slanted(4),
    FOLDED_FEW,
    straight(4, 1, 8),
    straight(4, 8, 1),
    slanted(4),
];

/// From large squares to small ones, and there and back along rows.
#[rustfmt::skip]
const FOLDED: [u8; PLACES] = [
    0, 8, 1, 9, 16, 24, 2, 3, 17, 25, 10, 11, 32, 40, 48, 56,
    4, 5, 6, 7, 33, 41, 49, 57, 18, 19, 26, 27, 12, 13, 14, 15,
    34, 35, 43, 42, 50, 51, 59, 58, 20, 21, 22, 23, 31, 30, 29, 28,
    36, 37, 38, 39, 47, 46, 45, 44, 52, 53, 54, 55, 63, 62, 61, 60,
];
/// The same in a block of 4 by 4.
const FOLDED_FEW: [u8; PLACES] = {
    let mut all = [0; PLACES];
    let few = [0, 1, 8, 9, 16, 24, 2, 3, 17, 25, 10, 11, 18, 19, 26, 27];
    let (first, _) = all.split_at_mut(FEW);
    first.copy_from_slice(&few);
    all
};

/// Row by row, or column by column: so many lines of as many places, and how far apart lines and places are.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "done while it is compiled, where what goes wrong stops the build"
)]
const fn straight(side: u8, line: u8, place: u8) -> [u8; PLACES] {
    let mut all = [0; PLACES];
    let (mut y, mut at) = (0, 0);
    while y < side {
        let mut x = 0;
        while x < side {
            all[at] = y * line + x * place;
            (x, at) = (x + 1, at + 1);
        }
        y += 1;
    }
    all
}

/// From the first place to the right, then down to the left, and so on to the last.
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "done while it is compiled, where what goes wrong stops the build"
)]
const fn slanted(side: u8) -> [u8; PLACES] {
    let mut all = [0; PLACES];
    let (mut line, mut at) = (0, 0);
    while line < 2 * side - 1 {
        let mut own = 0;
        while own <= line {
            // (Every other one goes up, and those between down.)
            let (x, y) = if line % 2 == 0 { (own, line - own) } else { (line - own, own) };
            if x < side && y < side {
                all[at] = y * 8 + x;
                at += 1;
            }
            own += 1;
        }
        line += 1;
    }
    all
}
