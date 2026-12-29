//! What a packet says of a frame, but for its samples (7.1 to 7.8).

use crate::bits::{Bits, Runs};
use crate::layout::Layout;
use crate::setup::{PLACES, Setup};
use crate::{Error, many, size};

/// A block that is as it was in the frame before: nothing is told of it.
pub(crate) const STAYS: u8 = 3;
/// Made of nothing, of the frame before, and of the last one that began anew.
pub(crate) const ALONE: u8 = 0;
pub(crate) const BEFORE: u8 = 1;
pub(crate) const GOLDEN: u8 = 2;

/// The first bits of a packet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Front {
    /// It is made of no other frame.
    pub(crate) is_key: bool,
    /// How coarse its numbers are: the first holds for the first of each block.
    pub(crate) degrees: [u8; 3],
    pub(crate) count: usize,
}

impl Front {
    pub(crate) fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        if bits.flag() {
            return Err(Error::Corrupt("a packet that is no frame"));
        }
        let is_key = !bits.flag();
        let mut degrees = [bits.byte(6), 0, 0];
        let mut count = 1;
        for to in degrees.iter_mut().skip(1) {
            if !bits.flag() {
                break;
            }
            *to = bits.byte(6);
            count = usize::wrapping_add(count, 1);
        }
        if is_key && bits.read(3) != 0 {
            return Err(Error::Unsupported("bits that are not used"));
        }
        if bits.is_over() { Err(Error::Truncated) } else { Ok(Self { is_key, degrees, count }) }
    }
}

/// How a square is made (table 7.18), in its numbers. (1 is made of nothing, and 5 of the golden frame without a vector.)
const PLAIN: u8 = 0;
const MOVED: u8 = 2;
const AS_LAST: u8 = 3;
const AS_SECOND: u8 = 4;
const GOLDEN_MOVED: u8 = 6;
const FOUR: u8 = 7;
/// What a square of each kind is made of (table 7.46).
const SOURCES: [u8; 8] = [BEFORE, ALONE, BEFORE, BEFORE, BEFORE, GOLDEN, GOLDEN, BEFORE];
/// The kinds from the most to the least frequent, in the ways that films choose from (table 7.19).
const KINDS: [[u8; 8]; 6] = [
    [3, 4, 2, 0, 1, 5, 6, 7],
    [3, 4, 0, 2, 1, 5, 6, 7],
    [3, 2, 4, 0, 1, 5, 6, 7],
    [3, 2, 0, 4, 1, 5, 6, 7],
    [0, 3, 4, 2, 1, 5, 6, 7],
    [0, 5, 3, 4, 2, 1, 6, 7],
];

/// How far a block is taken from its own place, to the right and up: in halves of a sample.
pub(crate) type Move = [i8; 2];

/// What was read of a frame. The memory of the last one is used again.
#[derive(Debug, Default)]
pub(crate) struct Read {
    pub(crate) front: Option<Front>,
    /// For each block: what it is made of, where that is, which of the three degrees it has, and how many numbers it has as those are counted.
    pub(crate) sources: Vec<u8>,
    pub(crate) moves: Vec<Move>,
    pub(crate) degrees: Vec<u8>,
    pub(crate) counts: Vec<u8>,
    /// Its numbers by their [`PLACES`]. They are all 0 again when a frame was made.
    pub(crate) levels: Vec<[i16; 64]>,
    /// All was there.
    pub(crate) is_whole: bool,
    /// The blocks that something is told of, in that order.
    told: Vec<u32>,
    /// Those of them whose numbers are not all read.
    open: Vec<Open>,
    /// What is told of each square of 4 by 4 blocks: none is told, all are, or some.
    groups: Vec<u8>,
    kinds: Vec<u8>,
}

/// See [`Read::groups`].
const SOME: u8 = 2;

impl Read {
    /// Room for frames of a film.
    pub(crate) fn begin(&mut self, layout: &Layout) -> Result<(), Error> {
        let count = layout.blocks.len();
        if self.sources.len() != count {
            *self = Self {
                sources: many(count, STAYS)?,
                moves: many(count, [0; 2])?,
                degrees: many(count, 0)?,
                counts: many(count, 0)?,
                levels: many(count, [0; 64])?,
                told: many(count, 0)?,
                open: many(count, Open::default())?,
                groups: many(layout.groups.len(), 0)?,
                kinds: many(layout.squares.len(), 0)?,
                ..Self::default()
            };
        }
        Ok(())
    }

    /// Reads a frame. What is after an error, or missing at the end, is as if nothing were told of it.
    pub(crate) fn read(
        &mut self,
        data: &[u8],
        setup: &Setup,
        layout: &Layout,
    ) -> Result<Front, Error> {
        self.begin(layout)?;
        let bits = &mut Bits::new(data);
        let front = Front::read(bits)?;
        self.front = Some(front);
        self.is_whole = true;
        self.moves.fill([0; 2]);
        self.degrees.fill(0);
        self.counts.fill(0);
        self.told.clear();
        if front.is_key {
            self.sources.fill(ALONE);
            self.told.extend_from_slice(&layout.blocks);
        } else {
            self.sources.fill(STAYS);
            self.flags(bits, layout);
            self.squares(bits, layout);
            self.places(bits, layout);
        }
        self.coarse(bits, front.count);
        let is_read = self.numbers(bits, setup, layout)?;
        self.is_whole = is_read && !bits.is_over();
        self.first_ones(layout);
        Ok(front)
    }

    /// Which blocks something is told of (7.3).
    fn flags(&mut self, bits: &mut Bits<'_>, layout: &Layout) {
        let mut runs = Runs::long();
        for to in &mut self.groups {
            *to = if runs.flag(bits) { SOME } else { 0 };
        }
        let mut runs = Runs::long();
        for to in self.groups.iter_mut().filter(|own| **own == 0) {
            *to = runs.flag(bits).into();
        }
        let mut runs = Runs::short();
        let mut blocks = layout.blocks.iter();
        for (own, count) in self.groups.iter().zip(&layout.groups) {
            for block in blocks.by_ref().take(usize::from(*count)) {
                if *own == 1 || (*own == SOME && runs.flag(bits)) {
                    self.told.push(*block);
                    if let Some(to) = self.sources.get_mut(size(*block)) {
                        *to = BEFORE;
                    }
                }
            }
        }
    }

    fn is_told(&self, block: Option<usize>) -> bool {
        block.and_then(|own| self.sources.get(own)).is_some_and(|own| *own != STAYS)
    }

    /// How each square is made (7.4).
    fn squares(&mut self, bits: &mut Bits<'_>, layout: &Layout) {
        let which = bits.read(3);
        let mut kinds = [0u8; 8];
        if which == 0 {
            for kind in 0..8 {
                let at = size(bits.read(3));
                if let Some(to) = kinds.get_mut(at) {
                    *to = kind;
                }
            }
        } else if let Some(own) = KINDS.get(size(which).wrapping_sub(1)) {
            kinds = *own;
        }
        let mut all = std::mem::take(&mut self.kinds);
        for (to, square) in all.iter_mut().zip(&layout.squares) {
            let is_told = layout.of(*square, 0).into_iter().any(|own| self.is_told(own));
            *to = if !is_told {
                PLAIN
            } else if which == 7 {
                bits.byte(3)
            } else {
                let ones = bits.next().leading_ones().min(7);
                bits.skip(ones.wrapping_add(1).min(7));
                kinds.get(size(ones)).copied().unwrap_or(0)
            };
        }
        self.kinds = all;
    }

    /// Where in other frames blocks are taken from (7.5.2).
    fn places(&mut self, bits: &mut Bits<'_>, layout: &Layout) {
        let is_plain = bits.flag();
        let one = |bits: &mut Bits<'_>| -> Move { [(); 2].map(|()| part(bits, is_plain)) };
        let (mut last, mut second): (Move, Move) = ([0; 2], [0; 2]);
        let kinds = std::mem::take(&mut self.kinds);
        for (kind, square) in kinds.iter().zip(&layout.squares) {
            let luma = layout.of(*square, 0);
            let mut four = [[0; 2]; 4];
            match *kind {
                FOUR => {
                    second = last;
                    for (to, block) in four.iter_mut().zip(luma) {
                        if self.is_told(block) {
                            *to = one(bits);
                            last = *to;
                        }
                    }
                }
                GOLDEN_MOVED => four = [one(bits); 4],
                AS_SECOND => {
                    (last, second) = (second, last);
                    four = [last; 4];
                }
                AS_LAST => four = [last; 4],
                MOVED => {
                    second = last;
                    last = one(bits);
                    four = [last; 4];
                }
                _ => {}
            }
            let source = SOURCES.get(usize::from(*kind)).copied().unwrap_or(BEFORE);
            self.put(luma, source, four);
            for plane in 1..3 {
                let halves = layout.planes.get(plane).map_or((true, true), |own| own.halves);
                let own = if *kind == FOUR { mixed(four, halves) } else { four };
                self.put(layout.of(*square, plane), source, own);
            }
        }
        self.kinds = kinds;
    }

    #[inline]
    fn put(&mut self, blocks: [Option<usize>; 4], source: u8, moves: [Move; 4]) {
        for (block, own) in blocks.into_iter().zip(moves) {
            let Some(at) = block else { continue };
            if let Some((to, place)) = self.sources.get_mut(at).zip(self.moves.get_mut(at))
                && *to != STAYS
            {
                (*to, *place) = (source, own);
            }
        }
    }

    /// Which degree of coarseness each block has (7.6).
    fn coarse(&mut self, bits: &mut Bits<'_>, count: usize) {
        for degree in (0u8..3).take(count.saturating_sub(1)) {
            let mut runs = Runs::long();
            for block in &self.told {
                if let Some(to) = self.degrees.get_mut(size(*block))
                    && *to == degree
                {
                    *to = degree.wrapping_add(runs.flag(bits).into());
                }
            }
        }
    }

    /// The numbers of all blocks: the first of each, then the second of each that has one, and so on (7.7). Whether all were there.
    fn numbers(
        &mut self,
        bits: &mut Bits<'_>,
        setup: &Setup,
        layout: &Layout,
    ) -> Result<bool, Error> {
        /// From which place on each group of books is used (table 7.42).
        const GROUPS: [u8; 5] = [0, 1, 6, 15, 28];
        let colours = u32::try_from(layout.planes[1].from).unwrap_or(u32::MAX);
        let mut which = [0; 2];
        // How many blocks are not done; and how many of those that come next are, of which that was told before.
        let (mut left, mut ends) = (self.told.len(), 0usize);
        self.open.clear();
        self.open.extend(self.told.iter().map(|block| Open { block: *block, next: 0 }));
        for place in 0u8..64 {
            if place < 2 {
                which = [bits.byte(4), bits.byte(4)];
            }
            let group = GROUPS.iter().rposition(|own| place >= *own).unwrap_or(0);
            let books = [setup.book(group, which[0])?, setup.book(group, which[1])?];
            // (Those that are not done stay in the list, in their order.)
            let mut stay = 0usize;
            for at in 0..self.open.len() {
                let Some(mut own) = self.open.get(at).copied() else { break };
                if own.next == place {
                    let block = size(own.block);
                    let Some(count) = self.counts.get_mut(block) else { break };
                    *count = place;
                    if ends == 0 {
                        let book = if own.block >= colours { books[1] } else { books[0] };
                        match Token::read(book.token(bits), bits) {
                            Token::Ends(some) => ends = if some == 0 { left } else { size(some) },
                            Token::Zeros(some) => own.next = place.wrapping_add(some),
                            Token::Level(zeros, level) => {
                                let far = place.wrapping_add(zeros);
                                own.next = far.wrapping_add(1);
                                *count = own.next;
                                let spot = PLACES.get(usize::from(far)).copied().unwrap_or(0);
                                if let Some(to) = self.levels.get_mut(block)
                                    && let Some(to) = to.get_mut(usize::from(spot))
                                    && far < 64
                                {
                                    *to = level;
                                }
                            }
                        }
                        if own.next > 64 {
                            // (More than a block has: what is after that is not what it was.)
                            *count = place;
                            return Ok(false);
                        }
                    }
                    if ends > 0 {
                        ends = ends.wrapping_sub(1);
                        own.next = 64;
                    }
                    if own.next == 64 {
                        left = left.wrapping_sub(1);
                        continue;
                    }
                }
                if let Some(to) = self.open.get_mut(stay) {
                    *to = own;
                }
                stay = stay.wrapping_add(1);
            }
            self.open.truncate(stay);
            if bits.is_over() {
                return Ok(false);
            }
            if self.open.is_empty() && place > 0 {
                break;
            }
        }
        Ok(true)
    }

    /// The first number of a block is told as how it differs from what those beside it let expect (7.8).
    fn first_ones(&mut self, layout: &Layout) {
        for plane in &layout.planes {
            let mut last = [0i16; 4];
            for (row, column) in
                (0..plane.high).flat_map(|row| (0..plane.wide).map(move |own| (row, own)))
            {
                let at = row.wrapping_mul(plane.wide).wrapping_add(column).wrapping_add(plane.from);
                let Some(source) = self.sources.get(at).copied().filter(|own| *own != STAYS) else {
                    continue;
                };
                let under = at.wrapping_sub(plane.wide);
                let is_right = column.wrapping_add(1) < plane.wide;
                let beside = [
                    (column > 0, at.wrapping_sub(1)),
                    (column > 0 && row > 0, under.wrapping_sub(1)),
                    (row > 0, under),
                    (is_right && row > 0, under.wrapping_add(1)),
                ];
                let mut known = [0i32; 4];
                let mut mask = 0usize;
                for (((is_there, other), to), bit) in
                    beside.into_iter().zip(&mut known).zip([1, 2, 4, 8])
                {
                    if is_there && self.sources.get(other) == Some(&source) {
                        *to = self.levels.get(other).map_or(0, |own| own[0].into());
                        mask |= bit;
                    }
                }
                let slot = last.get_mut(usize::from(source));
                let guess = match slot.as_deref() {
                    Some(own) if mask == 0 => *own,
                    _ => guess(known, mask),
                };
                if let Some(to) = self.levels.get_mut(at) {
                    to[0] = to[0].wrapping_add(guess);
                    if let Some(slot) = slot {
                        *slot = to[0];
                    }
                }
            }
        }
    }
}

/// A block whose numbers are not all read, and the place of its next one.
#[derive(Clone, Copy, Debug, Default)]
struct Open {
    block: u32,
    next: u8,
}

/// What a code of a book says (tables 7.33 and 7.38).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    /// So many blocks have no more numbers; all that are left, if it is 0.
    Ends(u32),
    Zeros(u8),
    /// So many zeros, and then this.
    Level(u8, i16),
}

impl Token {
    #[inline]
    fn read(own: u8, bits: &mut Bits<'_>) -> Self {
        /// For the codes from 17 on: how many bits say how large a number is, and the least it is.
        const LARGE: [(u32, u32); 6] = [(1, 7), (2, 9), (3, 13), (4, 21), (5, 37), (9, 69)];
        match own {
            0..=2 => Self::Ends(u32::from(own).wrapping_add(1)),
            3 => Self::Ends(bits.read(2).wrapping_add(4)),
            4 => Self::Ends(bits.read(3).wrapping_add(8)),
            5 => Self::Ends(bits.read(4).wrapping_add(16)),
            6 => Self::Ends(bits.read(12)),
            7 => Self::Zeros(bits.byte(3).wrapping_add(1)),
            8 => Self::Zeros(bits.byte(6).wrapping_add(1)),
            9 => Self::Level(0, 1),
            10 => Self::Level(0, -1),
            11 => Self::Level(0, 2),
            12 => Self::Level(0, -2),
            13..=16 => Self::Level(0, signed(bits.flag(), u32::from(own).wrapping_sub(10))),
            17..=22 => {
                let kind = usize::from(own).wrapping_sub(17);
                let (long, least) = LARGE.get(kind).copied().unwrap_or((0, 0));
                let is_less = bits.flag();
                Self::Level(0, signed(is_less, bits.read(long).wrapping_add(least)))
            }
            23..=27 => Self::Level(own.wrapping_sub(22), signed(bits.flag(), 1)),
            28 | 29 => {
                let is_less = bits.flag();
                let (long, least) = if own == 28 { (2, 6) } else { (3, 10) };
                Self::Level(bits.byte(long).wrapping_add(least), signed(is_less, 1))
            }
            _ => {
                let is_less = bits.flag();
                let level = signed(is_less, bits.read(1).wrapping_add(2));
                let zeros = if own == 30 { 1 } else { bits.byte(1).wrapping_add(2) };
                Self::Level(zeros, level)
            }
        }
    }
}

fn signed(is_less: bool, own: u32) -> i16 {
    let own = i16::try_from(own).unwrap_or(0);
    if is_less { own.wrapping_neg() } else { own }
}

/// What is expected by what is to the left, below and to the left, below, and below and to the right (7.8.1); by which of them there are.
fn guess(known: [i32; 4], mask: usize) -> i16 {
    /// How much each of them counts, and what the sum is divided by (table 7.47).
    #[rustfmt::skip]
    const SHARES: [([i32; 4], i32); 16] = [
        ([0, 0, 0, 0], 1), ([1, 0, 0, 0], 1), ([0, 1, 0, 0], 1), ([1, 0, 0, 0], 1),
        ([0, 0, 1, 0], 1), ([1, 0, 1, 0], 2), ([0, 0, 1, 0], 1), ([29, -26, 29, 0], 32),
        ([0, 0, 0, 1], 1), ([75, 0, 0, 53], 128), ([0, 1, 0, 1], 2), ([75, 0, 0, 53], 128),
        ([0, 0, 1, 0], 1), ([75, 0, 0, 53], 128), ([0, 3, 10, 3], 16), ([29, -26, 29, 0], 32),
    ];
    /// Where three are there, it is one of those if it is further than so much from it.
    const FAR: u32 = 128;
    let (shares, by) = SHARES.get(mask).copied().unwrap_or(([0; 4], 1));
    let products = known.iter().zip(shares).map(|(own, share)| own.wrapping_mul(share));
    let mut own = products.fold(0i32, i32::wrapping_add).checked_div(by).unwrap_or(0);
    if mask & 7 == 7 {
        let far = [known[2], known[0], known[1]].into_iter().find(|one| own.abs_diff(*one) > FAR);
        own = far.unwrap_or(own);
    }
    crate::low(own)
}

/// Half of the vector of a block (7.5.1).
fn part(bits: &mut Bits<'_>, is_plain: bool) -> i8 {
    let own = if is_plain {
        bits.read(5)
    } else {
        match bits.read(3) {
            0 => return 0,
            1 => return 1,
            2 => return -1,
            own @ (3 | 4) => own.wrapping_sub(1),
            // (4 to 7, 8 to 15 and 16 to 31.)
            own => {
                let long = own.wrapping_sub(3);
                bits.read(long).wrapping_add(1u32.wrapping_shl(long))
            }
        }
    };
    let own = i8::try_from(own).unwrap_or(0);
    if bits.flag() { own.wrapping_neg() } else { own }
}

/// The vectors for colours, where each of the four blocks that say how light it is has its own.
fn mixed(four: [Move; 4], halves: (bool, bool)) -> [Move; 4] {
    // (To the nearest; from the middle away from 0.)
    let mean = |of: &[Move], axis: usize| -> i8 {
        let count = i32::try_from(of.len()).unwrap_or(1).max(1);
        let sum = of
            .iter()
            .filter_map(|own| own.get(axis))
            .fold(0i32, |sum, own| sum.wrapping_add((*own).into()));
        let own = sum.wrapping_abs().wrapping_add(count / 2).checked_div(count).unwrap_or(0);
        i8::try_from(own.wrapping_mul(sum.signum())).unwrap_or(0)
    };
    match halves {
        (true, true) => [[mean(&four, 0), mean(&four, 1)]; 4],
        (true, false) => {
            let (lower, upper) = ([four[0], four[1]], [four[2], four[3]]);
            let lower = [mean(&lower, 0), mean(&lower, 1)];
            let upper = [mean(&upper, 0), mean(&upper, 1)];
            [lower, lower, upper, upper]
        }
        _ => four,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[expect(clippy::unusual_byte_groupings, reason = "grouped by the codes in them")]
    fn vectors_are_read_as_the_table_has_them() {
        for (code, long, wanted) in [
            (0b000u32, 3, 0),
            (0b001, 3, 1),
            (0b010, 3, -1),
            (0b0110, 4, 2),
            (0b1001, 4, -3),
            (0b101_111, 6, -7),
            (0b110_0000, 7, 8),
            (0b111_1111_1, 8, -31),
        ] {
            let data = (code << (32 - long)).to_be_bytes();
            let bits = &mut Bits::new(&data);
            assert_eq!(part(bits, false), wanted, "{code:b}");
            assert_eq!(bits.read(1), 0);
        }
        assert_eq!(part(&mut Bits::new(&[0b10101_1_00]), true), -21);
    }

    #[test]
    fn colours_are_taken_from_the_middle_of_four() {
        let four = [[1, -1], [2, -2], [3, 0], [4, -3]];
        assert_eq!(mixed(four, (true, true))[0], [3, -2]);
        assert_eq!(mixed(four, (true, false)), [[2, -2], [2, -2], [4, -2], [4, -2]]);
        assert_eq!(mixed(four, (false, false)), four);
    }

    #[test]
    fn the_first_number_is_guessed_as_the_table_says() {
        assert_eq!(guess([10, 20, 30, 40], 0b0101), 20);
        assert_eq!(guess([10, 20, 30, 40], 0b1111), (290 - 520 + 870) / 32);
        assert_eq!(guess([-3, 0, 0, 0], 0b0101), -1);
        // Too far from the one below: that one it is.
        assert_eq!(guess([500, 0, 0, 0], 0b0111), 0);
        assert_eq!(guess([0, -300, 100, 0], 0b0111), 100);
    }
}
