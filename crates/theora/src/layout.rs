//! Which blocks a frame has, and in which order they are told (2.3, 2.4).
//!
//! A block has a number: rows of blocks of a plane one after the other, the lowest first, and planes after each other.

use crate::setup::Head;
use crate::{Error, many, size};

/// The blocks of a square of 4 by 4 in the order in which they are told: columns and rows (figure 2.4).
#[rustfmt::skip]
const CURVE: [(usize, usize); 16] = [
    (0, 0), (1, 0), (1, 1), (0, 1), (0, 2), (0, 3), (1, 3), (1, 2),
    (2, 2), (2, 3), (3, 3), (3, 2), (3, 1), (2, 1), (2, 0), (3, 0),
];
/// The same for the squares of 16 by 16 samples in one (figure 2.6).
const TURN: [(usize, usize); 4] = [(0, 0), (0, 1), (1, 1), (1, 0)];

/// The blocks of a plane.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Plane {
    pub(crate) wide: usize,
    pub(crate) high: usize,
    /// The number of its first block.
    pub(crate) from: usize,
    /// Whether it has half the columns, and half the rows.
    pub(crate) halves: (bool, bool),
}

/// A square of 16 by 16 samples.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Square {
    pub(crate) column: u32,
    pub(crate) row: u32,
}

#[derive(Debug)]
pub(crate) struct Layout {
    pub(crate) planes: [Plane; 3],
    /// All blocks as they are told.
    pub(crate) blocks: Vec<u32>,
    /// How many of them each square of 4 by 4 has: fewer at the edges.
    pub(crate) groups: Vec<u8>,
    pub(crate) squares: Vec<Square>,
}

impl Layout {
    pub(crate) fn new(head: &Head) -> Result<Self, Error> {
        let (across, down) = (size(head.squares.0), size(head.squares.1));
        let mut planes = [Plane::default(); 3];
        let (mut count, mut groups) = (0usize, 0usize);
        for (to, plane) in planes.iter_mut().zip(0..3) {
            let halves = if plane > 0 { head.halves } else { (false, false) };
            let (wide, high) = (across << u32::from(!halves.0), down << u32::from(!halves.1));
            *to = Plane { wide, high, from: count, halves };
            count = count.saturating_add(wide.saturating_mul(high));
            groups = groups.saturating_add(wide.div_ceil(4).saturating_mul(high.div_ceil(4)));
        }
        if u32::try_from(count).is_err() {
            return Err(Error::TooLarge { width: head.width, height: head.height });
        }
        let mut own = Self {
            planes,
            blocks: many(count, 0)?,
            groups: many(groups, 0)?,
            squares: many(across.saturating_mul(down), Square::default())?,
        };
        let mut blocks = own.blocks.iter_mut();
        let mut groups = own.groups.iter_mut();
        for plane in &planes {
            for row in (0..plane.high).step_by(4) {
                for column in (0..plane.wide).step_by(4) {
                    let mut here = 0;
                    for (x, y) in CURVE {
                        let (x, y) = (column.wrapping_add(x), row.wrapping_add(y));
                        if x < plane.wide
                            && y < plane.high
                            && let Some(to) = blocks.next()
                        {
                            let at = y.wrapping_mul(plane.wide).wrapping_add(x);
                            *to = u32::try_from(at.wrapping_add(plane.from)).unwrap_or(0);
                            here = u8::wrapping_add(here, 1);
                        }
                    }
                    if let Some(to) = groups.next() {
                        *to = here;
                    }
                }
            }
        }
        let mut squares = own.squares.iter_mut();
        for row in (0..head.squares.1).step_by(2) {
            for column in (0..head.squares.0).step_by(2) {
                for (x, y) in TURN {
                    let place =
                        |from: u32, more| from.wrapping_add(u32::try_from(more).unwrap_or(0));
                    let (column, row) = (place(column, x), place(row, y));
                    if column < head.squares.0
                        && row < head.squares.1
                        && let Some(to) = squares.next()
                    {
                        *to = Square { column, row };
                    }
                }
            }
        }
        Ok(own)
    }

    /// The blocks of a square in a plane, from the lowest row and in it from the left: with one, two or four of them.
    #[inline]
    pub(crate) fn of(&self, square: Square, plane: usize) -> [Option<usize>; 4] {
        let Some(own) = self.planes.get(plane) else { return [None; 4] };
        let across = if own.halves.0 { 1usize } else { 2 };
        let down = if own.halves.1 { 1usize } else { 2 };
        let row = size(square.row).wrapping_mul(down).wrapping_mul(own.wide);
        let first =
            size(square.column).wrapping_mul(across).wrapping_add(row).wrapping_add(own.from);
        let second = (across == 2).then(|| first.wrapping_add(1));
        let above = (down == 2).then(|| first.wrapping_add(own.wide));
        [Some(first), second, above, above.zip(second).map(|own| own.0.wrapping_add(1))]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::tests::head;

    /// The example of 2.3 and 2.4: a frame of 240 by 48.
    #[test]
    fn blocks_are_told_as_in_the_example() {
        let own = Layout::new(&head((15, 3), (true, true))).unwrap();
        let place = |at: usize| own.blocks.iter().position(|own| size(*own) == at).unwrap();
        let row = |row: usize| [0, 1, 2, 3, 28, 29].map(|at| place(row * 30 + at));
        assert_eq!(row(0), [0, 1, 14, 15, 112, 113]);
        assert_eq!(row(1), [3, 2, 13, 12, 115, 114]);
        assert_eq!(row(2), [4, 7, 8, 11, 116, 119]);
        assert_eq!(row(3), [5, 6, 9, 10, 117, 118]);
        assert_eq!(row(4), [120, 121, 126, 127, 176, 177]);
        assert_eq!(row(5), [123, 122, 125, 124, 179, 178]);
        let square = |column: u32, row: u32| {
            own.squares.iter().position(|own| (own.column, own.row) == (column, row)).unwrap()
        };
        assert_eq!([0, 1, 2, 3, 12, 13, 14].map(|at| square(at, 0)), [0, 3, 4, 7, 24, 27, 28]);
        assert_eq!([0, 1, 2, 3, 12, 13, 14].map(|at| square(at, 1)), [1, 2, 5, 6, 25, 26, 29]);
        assert_eq!([0, 1, 2, 3, 12, 13, 14].map(|at| square(at, 2)), [30, 31, 32, 33, 42, 43, 44]);
        assert_eq!(own.blocks.len(), 180 * 3 / 2);
        // (15 by 3 blocks of colours are four squares of 4 by 4.)
        assert_eq!((own.groups.len(), own.groups[16], own.groups[19]), (24, 12, 9));
        let last = own.squares[28];
        assert_eq!(own.of(last, 0), [28, 29, 58, 59].map(Some));
        assert_eq!(own.of(last, 2), [Some(180 + 45 + 14), None, None, None]);
    }
}
