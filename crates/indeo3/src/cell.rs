//! The blocks of a cell: what codes add to the line above, or to what was there in the picture before.

use crate::frame::{Bytes, GREY, Plane};
use crate::head::Head;
use crate::tables::{CODES, Code, ROUNDED, TABLES};

/// A part of a plane that is read in one way.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Cell {
    pub(crate) x: usize,
    pub(crate) y: usize,
    pub(crate) wide: usize,
    pub(crate) high: usize,
    /// Whether it is said already if it has one; and how far it is then, down and to the right.
    pub(crate) has_motion: bool,
    pub(crate) motion: Option<[i8; 2]>,
}

/// What is added to the four lines of a block that are stored: each is of four samples, or of four pairs of samples.
#[derive(Clone, Copy, Debug)]
struct Block {
    lines: [[u16; 2]; 4],
    /// From this line on nothing is said of it: it is left as it is.
    left: usize,
}

/// What goes on from one block to the next.
#[derive(Debug, Default)]
struct Blocks {
    /// So many more blocks have nothing that is stored;
    empty: u8,
    /// and are left as they are.
    is_left: bool,
}

impl Blocks {
    /// Reads a block. `tables` are those of its first line and every second one after it, and of the others.
    #[inline]
    fn read(&mut self, bytes: &mut Bytes<'_>, tables: [&[Code; CODES]; 2]) -> Option<Block> {
        let mut own = Block { lines: [[0; 2]; 4], left: 4 };
        if let Some(empty) = self.empty.checked_sub(1) {
            self.empty = empty;
            own.left = if self.is_left { 0 } else { 4 };
            return Some(own);
        }
        let mut line = 0;
        while line < 4 {
            let code = bytes.next()?;
            let [odd, even] = tables;
            let table = if line & 1 == 0 { odd } else { even };
            line = match (code, line) {
                (0..=0xF7, _) => {
                    let all = match *table.get(usize::from(code))? {
                        Code::Four(own) => own,
                        // (The one on the right comes first.)
                        Code::Two(right) => match *table.get(usize::from(bytes.next()?))? {
                            Code::Two(left) => [left, right],
                            Code::Four(_) => return None,
                        },
                    };
                    *own.lines.get_mut(line)? = all;
                    line.wrapping_add(1)
                }
                // Nothing for some lines;
                (0xFF, 0 | 1) => 2,
                (0xFE, 0..=2) => 3,
                (0xFD, _) => 4,
                // and for the block after it too, or for more.
                (0xFC, _) => {
                    (self.empty, self.is_left) = (1, false);
                    4
                }
                (0xFB, _) => {
                    let many = bytes.next()?;
                    if many >= 0x40 {
                        return None;
                    }
                    self.empty = (many & 0x1F).checked_sub(1)?;
                    self.is_left = many & 0x20 != 0;
                    if self.is_left {
                        own.left = line;
                    }
                    4
                }
                (0xFA | 0xF9, 0) => {
                    own.left = 0;
                    (self.empty, self.is_left) = (u8::from(code == 0xF9), true);
                    4
                }
                _ => return None,
            };
        }
        Some(own)
    }
}

/// Adds to two samples and two more, each two as one number. What goes beyond 127 loses that bit.
#[inline]
fn add([a, b, c, d]: [u8; 4], [left, right]: [u16; 2]) -> [u8; 4] {
    let sum =
        |two: [u8; 2], own: u16| (u16::from_le_bytes(two).wrapping_add(own) & 0x7F7F).to_le_bytes();
    let ([a, b], [c, d]) = (sum([a, b], left), sum([c, d], right));
    [a, b, c, d]
}

/// Adds to two samples that are there twice each, what a code adds to two: again as one number, now of four bytes.
#[inline]
fn add_twice(own: [u8; 4], code: u16) -> [u8; 4] {
    let [left, _] = code.to_le_bytes();
    let left = i16::from(left.cast_signed()).cast_unsigned();
    let [_, right] = code.wrapping_sub(left).to_le_bytes();
    let both = |own: i32| own.wrapping_mul(0x101);
    let right = i32::from(right.cast_signed()).wrapping_mul(0x1_0000);
    let code = both(i32::from(left.cast_signed()).wrapping_add(right)).cast_unsigned();
    (u32::from_le_bytes(own).wrapping_add(code) & 0x7F7F_7F7F).to_le_bytes()
}

/// Adds to a line of a block: of four samples, or of eight, where a code is for two that are there twice.
#[inline]
fn added<const N: usize>(mut line: [u8; N], codes: [u16; 2]) -> [u8; N] {
    let (fours, _) = line.as_chunks_mut::<4>();
    match fours {
        [one] => *one = add(*one, codes),
        [first, second] => {
            let [left, right] = codes;
            *first = add_twice(*first, left);
            *second = add_twice(*second, right);
        }
        _ => {}
    }
    line
}

/// Of eight samples the left one of each pair, twice. Four are as they were.
#[inline]
fn evened<const N: usize>(mut line: [u8; N]) -> [u8; N] {
    if N > 4 {
        for two in line.as_chunks_mut::<2>().0 {
            *two = [two[0]; 2];
        }
    }
    line
}

/// A block of a cell without a motion: each line is made of the one above it. If it `is_tall`, only every second line is stored, and those between are
/// the mean of both.
fn alone<const N: usize>(
    to: &mut Plane,
    (x, y): (usize, usize),
    block: &Block,
    (is_tall, is_first): (bool, bool),
) -> Option<()> {
    let mut above = y.checked_sub(1).map_or(Some([GREY; N]), |y| to.get((x, y)))?;
    // (Where there are two of each, the first line of a cell is made of only the left one of both above it; within the cell each goes on.)
    let mut from = if is_first { evened(above) } else { above };
    let mut y = y;
    for line in block.lines.iter().take(block.left) {
        let own = added(from, *line);
        if is_tall {
            // (Above the first there is none.)
            let mut mean = own;
            for (to, above) in mean.iter_mut().zip(above).filter(|_| y > 0) {
                *to = to.midpoint(above);
            }
            to.put((x, y), mean)?;
            y = y.wrapping_add(1);
        }
        to.put((x, y), own)?;
        y = y.wrapping_add(1);
        (above, from) = (own, own);
    }
    Some(())
}

/// A block of a cell that is there as it was in the picture before: lines are added to it, to `tall` rows each.
fn changed(
    to: &mut Plane,
    (x, y): (usize, usize),
    block: &Block,
    (is_wide, tall): (bool, usize),
) -> Option<()> {
    let mut y = y;
    for line in block.lines.iter().take(block.left) {
        for _ in 0..tall {
            if *line != [0; 2] {
                if is_wide {
                    let [left, right] = *line;
                    let four = to.get((x, y))?;
                    to.put((x, y), add_twice(four, left))?;
                    let next = (x.wrapping_add(4), y);
                    let four = to.get(next)?;
                    to.put(next, add_twice(four, right))?;
                } else {
                    let four = to.get((x, y))?;
                    to.put((x, y), add(four, *line))?;
                }
            }
            y = y.wrapping_add(1);
        }
    }
    Some(())
}

/// Reads a cell, and says whether all of it is known; `None` where it cannot be read.
pub(crate) fn cell(
    to: &mut Plane,
    own: &Cell,
    bytes: &mut Bytes<'_>,
    head: &Head<'_>,
) -> Option<bool> {
    let first = bytes.next()?;
    let (way, number) = (first.wrapping_shr(4), usize::from(first & 15));
    let has_motion = own.motion.is_some();
    let table = |own: u8| TABLES.get(usize::from(own.checked_add(head.first_table)?));
    // (And by what the line above is rounded: one that has two tables has no table's number.)
    let (tables, steps) = match way {
        1 | 4 => {
            let both = head.tables.get(number)?;
            ([table(both & 15)?, table(both.wrapping_shr(4))?], number)
        }
        _ => ([table(first & 15)?; 2], number.checked_add(head.first_table.into())?),
    };
    let (wide, high): (usize, usize) = match (way, has_motion) {
        (0 | 1, _) => (4, 4),
        (3 | 4, false) | (11, true) => (4, 8),
        (10, _) => (8, 8),
        _ => return None,
    };
    // (A block that is not all in the cell would be read after all that is.)
    if own.wide & wide.wrapping_sub(1) != 0 || own.high & high.wrapping_sub(1) != 0 {
        return None;
    }
    if let (Some(rounded), Some(above), false) =
        (ROUNDED.get(steps & 7).filter(|_| steps > 7), own.y.checked_sub(1), has_motion)
    {
        for own in to.row((own.x, above), own.wide)? {
            *own = rounded.get(usize::from(*own)).copied().unwrap_or(0);
        }
    }
    let mut blocks = Blocks::default();
    let mut is_known = true;
    for y in (own.y..own.y.checked_add(own.high)?).step_by(high.max(1)) {
        for x in (own.x..own.x.checked_add(own.wide)?).step_by(wide.max(1)) {
            let block = blocks.read(bytes, tables)?;
            is_known &= has_motion || block.left == 4;
            match (wide, has_motion) {
                (8, false) => alone::<8>(to, (x, y), &block, (true, y == own.y))?,
                (_, false) => alone::<4>(to, (x, y), &block, (high == 8, y == own.y))?,
                (_, true) => changed(to, (x, y), &block, (wide == 8, high.wrapping_shr(2)))?,
            }
        }
    }
    Some(is_known)
}
