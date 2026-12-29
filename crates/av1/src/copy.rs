//! Blocks copied from what there is of the frame already (§5.11.26, §7.10.2): where from, and the copy.
//!
//! Everything here is in whole samples of light, as no such block is from between them.

use crate::make::Maker;
use crate::predict::Plane;
use crate::symbols::Symbols;
use crate::tile::{Block, Tile, at, block_fours, size, sort};

/// How far down and across.
pub(crate) type Vector = (i32, i32);

/// What is found next to a block counts for more than all else.
const NEAR: u32 = 640;
/// Between a block and what it is a copy of there are so many squares of 64.
const DELAY: i32 = 4;

/// Vectors of blocks around, and how much each counts; at most eight.
#[derive(Default)]
struct Found {
    all: [(Vector, u32); 8],
    count: usize,
}

impl Found {
    fn add(&mut self, vector: Vector, much: u32) {
        let known = self.all.iter_mut().take(self.count).find(|own| own.0 == vector);
        if let Some(own) = known {
            own.1 = own.1.wrapping_add(much);
        } else if let Some(slot) = self.all.get_mut(self.count) {
            *slot = (vector, much);
            self.count = self.count.wrapping_add(1);
        }
    }

    /// Those from one to another in order, the most first; of two that count the same the first stays first.
    fn sort(&mut self, from: usize, to: usize) {
        sort(self.all.get_mut(from..to).unwrap_or_default(), |a, b| a.1 > b.1);
    }
}

impl Tile<'_> {
    fn is_inside(&self, row: i32, col: i32) -> bool {
        let within = |v: i32, (from, to): (u32, u32)| {
            u32::try_from(v).is_ok_and(|v| (from..to).contains(&v))
        };
        within(row, self.rows) && within(col, self.cols)
    }

    fn try_place(&self, found: &mut Found, (row, col): (i32, i32), much: u32) {
        let place = (row.cast_unsigned(), col.cast_unsigned());
        if self.map.cell(place.0, place.1).copied {
            found.add(self.map.vector(place.0, place.1), much);
        }
    }

    /// `Scan row` and `scan col` (§7.10.2.2, §7.10.2.3): along the block, `far` before it.
    fn try_line(&self, own: &Block, found: &mut Found, far: i32, across: bool) {
        let (row, col) = (own.row.cast_signed(), own.col.cast_signed());
        let odd = |v: i32| v & 1;
        // (Of lines that are further only every second is looked at.)
        let further = far < -1;
        let (first, side, left) = if across {
            let down = if further { far.wrapping_add(odd(row)) } else { far };
            let over = if further { 1i32.wrapping_sub(odd(col)) } else { 0 };
            (
                (row.wrapping_add(down), col.wrapping_add(over)),
                own.wide,
                self.map.across.saturating_sub(own.col),
            )
        } else {
            let down = if further { 1i32.wrapping_sub(odd(row)) } else { 0 };
            let over = if further { far.wrapping_add(odd(col)) } else { far };
            (
                (row.wrapping_add(down), col.wrapping_add(over)),
                own.high,
                self.map.down.saturating_sub(own.row),
            )
        };
        let end = side.min(left).min(16);
        let mut i = 0u32;
        while i < end {
            let more = i.cast_signed();
            let place = if across {
                (first.0, first.1.wrapping_add(more))
            } else {
                (first.0.wrapping_add(more), first.1)
            };
            if !self.is_inside(place.0, place.1) {
                break;
            }
            let cell = self.map.cell(place.0.cast_unsigned(), place.1.cast_unsigned());
            let (wide, high) = block_fours(cell.block);
            let mut len = side.min(if across { wide } else { high });
            if further {
                len = len.max(2);
            }
            if side >= 16 {
                len = len.max(4);
            }
            self.try_place(found, place, len.wrapping_mul(2));
            i = i.wrapping_add(len.max(1));
        }
    }

    /// Where a block is likely copied from (`find_mv_stack`, of what is needed here).
    fn likely(&self, own: &Block) -> Vector {
        let mut found = Found::default();
        let (row, col) = (own.row.cast_signed(), own.col.cast_signed());
        self.try_line(own, &mut found, -1, true);
        self.try_line(own, &mut found, -1, false);
        if own.wide.max(own.high) <= 16 {
            let place = (row.wrapping_sub(1), col.wrapping_add(own.wide.cast_signed()));
            let there = || self.map.cell(place.0.cast_unsigned(), place.1.cast_unsigned()).there;
            if self.is_inside(place.0, place.1) && there() {
                self.try_place(&mut found, place, 4);
            }
        }
        let near = found.count;
        for own in found.all.iter_mut().take(near) {
            own.1 = own.1.wrapping_add(NEAR);
        }
        let corner = (row.wrapping_sub(1), col.wrapping_sub(1));
        if self.is_inside(corner.0, corner.1) {
            self.try_place(&mut found, corner, 4);
        }
        self.try_line(own, &mut found, -3, true);
        self.try_line(own, &mut found, -3, false);
        if own.high > 1 {
            self.try_line(own, &mut found, -5, true);
        }
        if own.wide > 1 {
            self.try_line(own, &mut found, -5, false);
        }
        found.sort(0, near);
        found.sort(near, found.count);
        // None goes far outside of the frame.
        let within = |v: i32, place: u32, side: u32, end: u32| {
            let far = |fours: i32| fours.wrapping_mul(4);
            let more = far(side.cast_signed()).wrapping_add(16);
            let least = far(place.cast_signed()).wrapping_neg().wrapping_sub(more);
            let left = end
                .cast_signed()
                .wrapping_sub(side.cast_signed())
                .wrapping_sub(place.cast_signed());
            v.max(least).min(far(left).wrapping_add(more).max(least))
        };
        let two = [0, 1usize].map(|which| {
            let (down, over) = at(&found.all, which).0;
            (
                within(down, own.row, own.high, self.map.down),
                within(over, own.col, own.wide, self.map.across),
            )
        });
        if let Some(&vector) =
            two.iter().zip(0..found.count).map(|(own, _)| own).find(|own| **own != (0, 0))
        {
            return vector;
        }
        // The square above, or in the first row those before it.
        let side = if self.sequence.large { 128i32 } else { 64 };
        if own.row < self.rows.0.wrapping_add(side.cast_unsigned() / 4) {
            (0, side.wrapping_add(256).wrapping_neg())
        } else {
            (side.wrapping_neg(), 0)
        }
    }

    /// `assign_mv`, `read_mv` (§5.11.26, §5.11.31); whether it may be from there.
    pub(crate) fn vector(&mut self, own: &mut Block) -> bool {
        let (down, over) = self.likely(own);
        let joint = self.symbols.read(&mut self.codes.copies.joint);
        let mut far = [0i32; 2];
        for (which, slot) in far.iter_mut().enumerate() {
            // Down is in the second and the third, across in the first and the third.
            if joint == 3 || usize::from(joint) == 2usize.wrapping_sub(which) {
                *slot = self.part(which);
            }
        }
        own.vector = (down.wrapping_add(far[0]), over.wrapping_add(far[1]));
        self.is_allowed(own)
    }

    fn part(&mut self, which: usize) -> i32 {
        let (symbols, codes): (&mut Symbols<'_>, _) = (&mut self.symbols, &mut self.codes);
        let less = codes.copies.sign.get_mut(which).is_some_and(|code| symbols.yes(code));
        let class = codes.copies.class.get_mut(which).map_or(0, |code| symbols.read(code));
        let v = if class == 0 {
            codes
                .copies
                .class0
                .get_mut(which)
                .map_or(0, |code| i32::from(symbols.read(code)))
                .wrapping_add(1)
        } else {
            let bits = codes.copies.bits.get_mut(which).map_or(&mut [][..], |own| &mut own[..]);
            let low = (0u32..)
                .zip(bits)
                .take(class.into())
                .fold(0i32, |v, (i, code)| v | i32::from(symbols.read(code)).wrapping_shl(i));
            1i32.wrapping_shl(class.into()).wrapping_add(low).wrapping_add(1)
        };
        if less { v.wrapping_neg() } else { v }
    }

    fn is_allowed(&self, own: &Block) -> bool {
        let (x, y) = self.halved(1);
        // (Colours of a lone four of samples are of the four before it, too.)
        let more = |fours: u32, halved: u32| if own.coloured && fours == 1 { halved } else { 0 };
        is_allowed(
            own.vector,
            ((own.row, own.col), (own.high, own.wide)),
            (more(own.high, y), more(own.wide, x)),
            (self.rows, self.cols),
            self.sequence.large,
        )
    }
}

impl Maker<'_> {
    /// All of a block that is copied (§7.11.3.4).
    pub(crate) fn copy(&self, planes: &mut [Plane; 3], own: &Block) {
        for plane in 0..if own.coloured { 3 } else { 1 } {
            let halved = self.halved(plane);
            // (A lone four of samples has the colours of the one before it, too.)
            let fours = |place: u32, side: u32, shift: u32| {
                (
                    size(place.wrapping_shr(shift)).wrapping_mul(4),
                    size(side.div_ceil(1u32.wrapping_shl(shift))).wrapping_mul(4),
                )
            };
            let (x, wide) = fours(own.col, own.wide, halved.0);
            let (y, high) = fours(own.row, own.high, halved.1);
            if let Some(plane) = planes.get_mut(plane) {
                copy(plane, (x, y), (wide, high), own.vector, halved);
            }
        }
    }
}

/// `is_mv_valid` (§6.10.25): only from what is there already, and not just now. All in fours of samples: where the block is and
/// its sides, how many more before it are needed, and from where to where the tile goes.
fn is_allowed(
    (down, over): Vector,
    ((own_row, own_col), (high, wide)): ((u32, u32), (u32, u32)),
    (more_up, more_left): (u32, u32),
    (rows, cols): ((u32, u32), (u32, u32)),
    large: bool,
) -> bool {
    if down.wrapping_abs().max(over.wrapping_abs()) >= 2048 {
        return false;
    }
    let far = |fours: u32| fours.cast_signed().wrapping_mul(4);
    let (top, left) = (far(own_row).wrapping_add(down), far(own_col).wrapping_add(over));
    let (bottom, right) = (top.wrapping_add(far(high)), left.wrapping_add(far(wide)));
    if top.wrapping_sub(far(more_up)) < far(rows.0)
        || left.wrapping_sub(far(more_left)) < far(cols.0)
        || bottom > far(rows.1)
        || right > far(cols.1)
    {
        return false;
    }
    let shift = if large { 7u32 } else { 6 };
    let (row, col) = (far(own_row).wrapping_shr(shift), far(own_col) / 64);
    let (from_row, from_col) =
        (bottom.wrapping_sub(1).wrapping_shr(shift), right.wrapping_sub(1) / 64);
    let count = far(cols.1.saturating_sub(cols.0)).wrapping_add(63) / 64;
    let number = |row: i32, col: i32| row.wrapping_mul(count).wrapping_add(col);
    if number(from_row, from_col) >= number(row, col).wrapping_sub(DELAY) || from_row > row {
        return false;
    }
    let gradient = DELAY.wrapping_add(1).wrapping_add(large.into());
    let more = gradient.wrapping_mul(row.wrapping_sub(from_row));
    from_col < col.wrapping_sub(DELAY).wrapping_add(more)
}

/// Colours that have half the columns or rows may be from between two, and are then as much of each.
fn copy(
    plane: &mut Plane,
    (x, y): (usize, usize),
    (wide, high): (usize, usize),
    (down, over): Vector,
    (halved_x, halved_y): (u32, u32),
) {
    let part = |far: i32, halved: u32| {
        let whole = isize::try_from(far.wrapping_shr(halved)).unwrap_or(0);
        (whole, usize::from(halved == 1 && far & 1 == 1))
    };
    let ((over, next_x), (down, next_y)) = (part(over, halved_x), part(down, halved_y));
    let (from_x, from_y) = (x.wrapping_add_signed(over), y.wrapping_add_signed(down));
    let (last_x, last_y) = (plane.wide.wrapping_sub(1), plane.high.wrapping_sub(1));
    for i in 0..high {
        for j in 0..wide {
            let (own_x, own_y) = (from_x.wrapping_add(j), from_y.wrapping_add(i));
            let look = |more_x: usize, more_y: usize| {
                u32::from(plane.sample(
                    own_x.wrapping_add(more_x).min(last_x),
                    own_y.wrapping_add(more_y).min(last_y),
                ))
            };
            let v = if next_x == 0 && next_y == 0 {
                look(0, 0)
            } else {
                let sum = look(0, 0)
                    .wrapping_add(look(next_x, 0))
                    .wrapping_add(look(0, next_y))
                    .wrapping_add(look(next_x, next_y));
                sum.wrapping_add(2) / 4
            };
            if let Some(slot) = plane.from(x.wrapping_add(j), y.wrapping_add(i)).first_mut() {
                *slot = u16::try_from(v).unwrap_or(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{copy, is_allowed};
    use crate::predict::Plane;

    #[test]
    fn copies_are_of_what_is_there_already() {
        // A block of 16 by 8 samples at (128, 512), in a tile of 1024 by 256 that begins at (64, 128).
        let block = ((32, 128), (2, 4));
        let tile = ((16, 80), (32, 288));
        let small = |vector| is_allowed(vector, block, (0, 0), tile, false);
        for (vector, allowed) in [
            // To the tile's first row and column, and no further.
            ((-64, 0), true),
            ((-65, 0), false),
            ((-64, -384), true),
            ((-64, -385), false),
            // Its last column, but there only as far as the squares above are done: five for each row of them.
            ((-64, 48), true),
            ((-64, 49), false),
            ((-8, 48), true),
            ((-7, 48), false),
            // In the same row of squares four of them are between.
            ((0, -272), true),
            ((0, -271), false),
            ((56, -272), true),
            ((57, -272), false),
        ] {
            assert_eq!(small(vector), allowed, "{vector:?}");
        }
        // Squares of 128: the row above is 64 further away, and six are done for each.
        let large = |vector| is_allowed(vector, block, (0, 0), ((0, 80), (32, 288)), true);
        for (vector, allowed) in [
            ((-8, 112), true),
            ((-8, 113), false),
            ((-7, 0), false),
            ((0, -272), true),
            ((120, -272), true),
            ((121, -272), false),
        ] {
            assert_eq!(large(vector), allowed, "{vector:?}");
        }
        // The last row and column of the tile.
        let whole =
            |vector| is_allowed(vector, ((40, 128), (2, 4)), (0, 0), ((16, 43), (32, 130)), false);
        assert!(whole((-96, -8)) && !whole((-96, -7)) && whole((4, -272)) && !whole((5, -272)));
        // Those before a lone four are needed too.
        for (more, vector, allowed) in [
            ((0, 0), (-64, -384), true),
            ((1, 0), (-64, -384), false),
            ((1, 0), (-60, -384), true),
            ((0, 1), (-64, -384), false),
            ((0, 1), (-64, -380), true),
        ] {
            assert_eq!(is_allowed(vector, ((32, 128), (1, 1)), more, tile, false), allowed);
        }
        // None is as far as 2048, wherever it leads.
        let far =
            |over| is_allowed((-64, over), ((32, 600), (1, 1)), (0, 0), ((0, 80), (0, 700)), false);
        assert!(far(-2047) && !far(-2048));
    }

    #[test]
    fn colours_may_be_from_between_two() {
        let samples: Vec<u16> = (0..64).map(|v| v * v).collect();
        let sample = |x: usize, y: usize| u32::from(samples[y * 8 + x]);
        for (vector, halved, next) in [
            ((-4, -4), (1, 1), (0, 0)),
            ((-3, -4), (1, 1), (0, 1)),
            ((-4, -3), (1, 1), (1, 0)),
            ((-3, -3), (1, 1), (1, 1)),
            // Down, colours are at all rows.
            ((-2, -3), (1, 0), (1, 0)),
            ((-3, -4), (1, 0), (0, 0)),
            ((-3, -3), (0, 0), (0, 0)),
        ] {
            let mut plane =
                Plane { samples: samples.clone(), stride: 8, before: 0, wide: 8, high: 8 };
            copy(&mut plane, (4, 4), (2, 1), vector, halved);
            let far = |v: i32, halved: u32| usize::try_from(4 + (v >> halved)).unwrap();
            let (x, y) = (far(vector.1, halved.0), far(vector.0, halved.1));
            for i in 0..2 {
                let all = [(0, 0), (next.0, 0), (0, next.1), next]
                    .map(|(over, down)| sample(x + i + over, y + down));
                let mean = (all.iter().sum::<u32>() + 2) / 4;
                assert_eq!(u32::from(plane.sample(4 + i, 4)), mean, "{vector:?} {halved:?}");
            }
        }
    }
}
