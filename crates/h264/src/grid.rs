//! The macroblocks of a picture, as they were read, and which are next to one another (§6.4).

use crate::header::Lines;
use crate::split;
use std::ops::Range;

/// What a macroblock is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Made {
    /// Its own picture, in squares of 4 by 4, 8 by 8, or as a whole.
    Small,
    Large,
    Whole,
    /// Samples as they are.
    Raw,
    /// Other pictures.
    Others,
}

/// No slice has this number.
pub(crate) const NONE: u32 = u32::MAX;

/// What was read of a macroblock.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Block {
    /// The slice it is in, or [`NONE`] if it was not read.
    pub(crate) slice: u32,
    pub(crate) made: Made,
    /// Its lines are every second one.
    pub(crate) is_field: bool,
    /// Its transforms are of 8 by 8.
    pub(crate) is_large: bool,
    pub(crate) is_skipped: bool,
    pub(crate) quantizer: i8,
    /// Which parts have coefficients: bits 0 to 3 for squares of 8 by 8; 16 if colours have the slowest waves only, or 32.
    pub(crate) pattern: u8,
    /// Which squares of 8 by 8 have vectors that were not told.
    pub(crate) direct: u8,
    /// How each square of 4 by 4 is made of what is next to it, a row being 4.
    pub(crate) modes: [u8; 16],
    pub(crate) colour_mode: u8,
    /// For which planes there are slowest waves that are stored apart: a bit each.
    pub(crate) slowest: u8,
    /// And how many.
    pub(crate) firsts: [u8; 3],
    /// How many coefficients each square of 4 by 4 has, by plane, a row being 4 (2 for colours that have less of them).
    pub(crate) counts: [[u8; 16]; 3],
    /// Where its coefficients begin.
    pub(crate) from: u32,
}

impl Block {
    /// One that no slice has told yet, or that tells nothing but where it is: all counts are 0, as for one that is left out (§7.4.5).
    pub(crate) const EMPTY: Self = Self {
        slice: NONE,
        made: Made::Others,
        is_field: false,
        is_large: false,
        is_skipped: true,
        quantizer: 0,
        pattern: 0,
        direct: 0,
        modes: [2; 16],
        colour_mode: 0,
        slowest: 0,
        firsts: [0; 3],
        counts: [[0; 16]; 3],
        from: 0,
    };

    pub(crate) fn is_own(&self) -> bool {
        self.made != Made::Others
    }
}

/// A list that is not used, as the number of a picture in it.
pub(crate) const UNUSED: i8 = -1;
/// No picture ([`who`]).
pub(crate) const NOBODY: u32 = u32::MAX;

/// A picture, or a field of one, as one number: to tell whether two are the same.
pub(crate) fn who(frame: usize, lines: Lines) -> u32 {
    let frame = u32::try_from(frame).unwrap_or(0);
    frame.wrapping_mul(4) | u32::from(lines.mask())
}

/// From where in other pictures a macroblock is taken.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Motion {
    /// For each list and square of 4 by 4, a row being 4: across and down, in quarters of a pixel.
    pub(crate) vectors: [[[i16; 2]; 16]; 2],
    /// For each list and square of 8 by 8 the number in the list, and which picture that is.
    pub(crate) refs: [[i8; 4]; 2],
    pub(crate) who: [[u32; 4]; 2],
    /// As [`Block::is_field`].
    pub(crate) is_field: bool,
}

impl Motion {
    /// Whether all of it is made of the same pictures, from the same place.
    pub(crate) fn is_even(&self) -> bool {
        let one = |own: &[[i16; 2]; 16]| {
            let [x, y] = own[0];
            own.iter().fold(0, |any, to| any | (to[0] ^ x) | (to[1] ^ y)) == 0
        };
        let who = self.who.iter().all(|own| own.iter().all(|who| *who == own[0]));
        who && self.vectors.iter().all(one)
    }

    /// Made of no other picture: what a macroblock says that is not there, or that is made of its own.
    pub(crate) const NONE: Self = Self {
        vectors: [[[0; 2]; 16]; 2],
        refs: [[UNUSED; 4]; 2],
        who: [[NOBODY; 4]; 2],
        is_field: false,
    };
}

/// How far vectors were from what was expected, up to 255: for each list and square of 4 by 4.
pub(crate) type Steps = [[[u8; 2]; 16]; 2];

/// Where the macroblocks of a picture are among those of its frame, of which there are so many in a row, and so many rows. Those of a
/// field are in every second row.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Layout {
    pub(crate) across: usize,
    pub(crate) down: usize,
    pub(crate) lines: Lines,
    /// Two and two above each other are of lines of one field each, or not (MBAFF).
    pub(crate) is_mixed: bool,
}

/// What is next to a macroblock and in the same slice.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Near {
    pub(crate) left: Option<usize>,
    pub(crate) above: Option<usize>,
    pub(crate) right: Option<usize>,
    /// For each of its four rows of squares the row next to it, from the left one or, if they are of other lines, the other of its pair.
    pub(crate) rows: [(usize, usize); 4],
    /// The macroblock and the row that has the sample to the left of each row and one line above it.
    pub(crate) slant: [Option<(usize, usize)>; 4],
}

impl Layout {
    /// How many macroblocks the picture has.
    pub(crate) fn count(&self) -> usize {
        let rows = if self.lines == Lines::All { self.down } else { self.down.wrapping_div(2) };
        self.across.saturating_mul(rows)
    }

    /// From one row of the picture to the next.
    pub(crate) fn step(&self) -> usize {
        if self.lines == Lines::All { self.across } else { self.across.wrapping_mul(2) }
    }

    /// Where the macroblock with this number is.
    pub(crate) fn place(&self, number: usize) -> usize {
        let across = self.across.max(1);
        if self.is_mixed {
            let pair = number.wrapping_div(2);
            let (column, row) = split(pair, across);
            let row = row.wrapping_mul(2).wrapping_add(number & 1);
            return row.wrapping_mul(across).wrapping_add(column);
        }
        let (column, row) = split(number, across);
        let row = match self.lines {
            Lines::All => row,
            Lines::Upper => row.wrapping_mul(2),
            Lines::Lower => row.wrapping_mul(2).wrapping_add(1),
        };
        row.wrapping_mul(across).wrapping_add(column)
    }

    /// The macroblocks in some columns of a row, or of a row of pairs: where each is.
    pub(crate) fn places(&self, row: usize, columns: Range<usize>) -> impl Iterator<Item = usize> {
        let own = *self;
        let pair = if own.is_mixed { 2usize } else { 1 };
        let first = row.wrapping_mul(own.across);
        columns.flat_map(move |column| {
            let number = first.wrapping_add(column).wrapping_mul(pair);
            (0..pair).map(move |by| own.place(number.wrapping_add(by)))
        })
    }

    /// What is next to one at a place.
    #[inline]
    pub(crate) fn near(&self, at: usize, is_field: bool, blocks: &[Block], slice: u32) -> Near {
        if self.is_mixed {
            return self.near_mixed(at, is_field, blocks, slice);
        }
        let is_there = |own: &usize| blocks.get(*own).is_some_and(|own| own.slice == slice);
        let column = split(at, self.across).0;
        let up = at.checked_sub(self.step());
        let left = at.checked_sub(1).filter(|_| column > 0).filter(is_there);
        let above = up.filter(is_there);
        let right = up.map(|own| own.wrapping_add(1));
        let right = right.filter(|_| column.wrapping_add(1) < self.across).filter(is_there);
        let slant = up.and_then(|own| own.checked_sub(1)).filter(|_| column > 0).filter(is_there);
        let own = left.unwrap_or(0);
        Near {
            left,
            above,
            right,
            rows: [(own, 0), (own, 1), (own, 2), (own, 3)],
            slant: [
                slant.map(|own| (own, 3)),
                left.map(|own| (own, 0)),
                left.map(|own| (own, 1)),
                left.map(|own| (own, 2)),
            ],
        }
    }

    /// The same where pairs differ in how their lines are shared (§6.4.12.2). Table 6-4 is nothing but this: what is next to a line is
    /// what is next to it in the picture, or, in a field, the line of that field.
    fn near_mixed(&self, at: usize, is_field: bool, blocks: &[Block], slice: u32) -> Near {
        let across = self.across.max(1);
        let (column, row) = split(at, across);
        let is_lower = row & 1;
        let upper = at.wrapping_sub(is_lower.wrapping_mul(across));
        let pair = |own: Option<usize>| {
            own.filter(|own| blocks.get(*own).is_some_and(|own| own.slice == slice))
        };
        let up = upper.checked_sub(across.wrapping_mul(2));
        let left = pair(upper.checked_sub(1).filter(|_| column > 0));
        let slant = pair(up.and_then(|own| own.checked_sub(1)).filter(|_| column > 0));
        let above = pair(up);
        let right = up.map(|own| own.wrapping_add(1));
        let right = pair(right.filter(|_| column.wrapping_add(1) < across));
        // A line of a pair: which of the two has it, and which row of squares it is in there.
        let find = |upper: usize, line: usize| {
            let is_field = blocks.get(upper).is_some_and(|own| own.is_field);
            let (which, line) =
                if is_field { (line & 1, line / 2) } else { (line / 16, line % 16) };
            (upper.wrapping_add(which.wrapping_mul(across)), line / 4)
        };
        // Where a line of this macroblock is in its pair.
        let line = |own: usize| {
            if is_field {
                own.wrapping_mul(2).wrapping_add(is_lower)
            } else {
                own.wrapping_add(is_lower.wrapping_mul(16))
            }
        };
        // The line above its first: the last of its field, or of all, in the pair above.
        let before = if is_field { 30usize.wrapping_add(is_lower) } else { 31 };
        let is_inside = !is_field && is_lower == 1;
        let over = |own: Option<usize>| own.map(|own| find(own, before).0);
        let row_of = |own: usize| left.map(|upper| find(upper, line(own)));
        let rows = [0, 4, 8, 12].map(|own| row_of(own).unwrap_or_default());
        Near {
            left: left.map(|_| rows[0].0),
            above: if is_inside { Some(upper) } else { over(above) },
            right: if is_inside { None } else { over(right) },
            rows,
            slant: [
                if is_inside {
                    left.map(|own| find(own, 15))
                } else {
                    slant.map(|own| find(own, before))
                },
                row_of(3),
                row_of(7),
                row_of(11),
            ],
        }
    }
}
