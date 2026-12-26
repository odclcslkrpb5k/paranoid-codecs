//! Where a block may be from in other frames, by the blocks around it (§7.10): a list of vectors, the likeliest first, and
//! what is likely to be said of them.

use crate::field::Vector;
use crate::refs::{Motion, Moved};
use crate::tile::{Block, Cell, Tile, at, block_fours, sort};

/// How a block's vector is said, by the numbers the specification has.
pub(crate) const NEAREST: u8 = 14;
pub(crate) const NEAR: u8 = 15;
pub(crate) const GLOBAL: u8 = 16;
pub(crate) const NEW: u8 = 17;
/// The same of blocks that have two.
pub(crate) const NEAREST_NEAREST: u8 = 18;
pub(crate) const NEAR_NEAR: u8 = 19;
pub(crate) const NEAREST_NEW: u8 = 20;
pub(crate) const NEW_NEAREST: u8 = 21;
pub(crate) const NEAR_NEW: u8 = 22;
pub(crate) const NEW_NEAR: u8 = 23;
pub(crate) const GLOBAL_GLOBAL: u8 = 24;
pub(crate) const NEW_NEW: u8 = 25;

/// What is found next to a block counts for more than all else.
const NEXT_TO_IT: u32 = 640;
/// Most vectors a list has.
const MOST: usize = 8;
/// Most blocks a warp is made of.
const MOST_SAMPLES: usize = 8;
/// How far from the frame a block may be, in eighths of a sample, more than it is large.
const OUTSIDE: i32 = 128;
/// Bits after the point of how a frame moved.
const WARP_BITS: u32 = 16;

/// What is kept of each four by four samples of a frame that uses others: from which it is (0: itself, -1: there is no
/// second), and the vectors.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Moves {
    pub(crate) from: [i8; 2],
    pub(crate) vectors: [(i16, i16); 2],
    pub(crate) filters: [u8; 2],
    /// It is the mean of the two nearest; two are mixed by a mask, or evenly.
    pub(crate) simple: bool,
    pub(crate) masked: bool,
    pub(crate) plain: bool,
}

impl Moves {
    fn vector(self, which: usize) -> Vector {
        let (down, over) = at(&self.vectors, which);
        (down.into(), over.into())
    }
}

/// Vectors of blocks around. Of a block that has only one the second is always 0.
#[derive(Debug, Clone, Default)]
pub(crate) struct Likely {
    all: [([Vector; 2], u32); MOST],
    pub(crate) count: usize,
    /// How the whole frame moved, here.
    pub(crate) global: [Vector; 2],
    /// Some block next to it had a vector of its own.
    new: bool,
    found: bool,
    /// Which codes are used: whether there is a new one, whether it is not that of the frame, whether not the nearest.
    pub(crate) new_code: usize,
    pub(crate) zero_code: usize,
    pub(crate) ref_code: usize,
}

impl Likely {
    pub(crate) fn get(&self, which: usize) -> [Vector; 2] {
        at(&self.all, which).0
    }

    /// Which code says whether it is further on than this one.
    pub(crate) fn further_code(&self, which: usize) -> usize {
        let next = which.wrapping_add(1);
        let much = |which: usize| at(&self.all, which).1 >= NEXT_TO_IT;
        // (It is only asked where there is a next one.)
        if much(which) { usize::from(!much(next)) } else { 2 }
    }

    fn add(&mut self, vectors: [Vector; 2], much: u32) {
        let known = self.all.iter_mut().take(self.count).find(|own| own.0 == vectors);
        if let Some(own) = known {
            own.1 = own.1.wrapping_add(much);
        } else if let Some(slot) = self.all.get_mut(self.count) {
            *slot = (vectors, much);
            self.count = self.count.wrapping_add(1);
        }
    }

    fn sort(&mut self, from: usize, to: usize) {
        sort(self.all.get_mut(from..to).unwrap_or_default(), |a, b| a.1 > b.1);
    }
}

/// Blocks a warp is made of: the middle of each, down and across, and where that is from, in eighths.
#[derive(Debug, Clone, Default)]
pub(crate) struct Samples {
    pub(crate) all: [[i32; 4]; MOST_SAMPLES],
    pub(crate) count: usize,
    seen: usize,
}

/// `has_newmv`.
fn is_new(mode: u8) -> bool {
    matches!(mode, NEW | NEAREST_NEW..=NEW_NEAR | NEW_NEW)
}

fn rounded(v: i64, bits: u32) -> i32 {
    let half = 1i64.wrapping_shl(bits) / 2;
    let own = v.wrapping_abs().wrapping_add(half).wrapping_shr(bits);
    let own = if v < 0 { own.wrapping_neg() } else { own };
    i32::try_from(own).unwrap_or(i32::MAX)
}

/// A place next to a block: it may be before the first.
type Place = (i32, i32);

fn unsigned((row, col): Place) -> (u32, u32) {
    (row.cast_unsigned(), col.cast_unsigned())
}

impl Tile<'_> {
    fn is_there(&self, (row, col): Place) -> bool {
        let within = |v: i32, (from, to): (u32, u32)| {
            u32::try_from(v).is_ok_and(|v| (from..to).contains(&v))
        };
        within(row, self.rows) && within(col, self.cols)
    }

    fn cell_at(&self, place: Place) -> Cell {
        let (row, col) = unsigned(place);
        self.map.cell(row, col)
    }

    fn moves_at(&self, place: Place) -> Moves {
        let (row, col) = unsigned(place);
        self.map.moves(row, col)
    }

    /// `lower_mv_precision` (§7.10.2.10).
    fn as_fine(&self, (down, over): Vector) -> Vector {
        let Some(uses) = &self.frame.uses else { return (down, over) };
        if uses.fine {
            return (down, over);
        }
        (coarser(down, uses.whole), coarser(over, uses.whole))
    }

    /// `setup_global_mv` (§7.10.2.1).
    fn global(&self, own: &Block, from: i8) -> Vector {
        let motion = at(&self.frame.motions, usize::try_from(from).unwrap_or(0));
        let fine = self.frame.uses.as_ref().is_some_and(|own| own.fine);
        let middle = |place: u32, side: u32| {
            i64::from(place.wrapping_mul(4).wrapping_add(side.wrapping_mul(2))).wrapping_sub(1)
        };
        let place = (middle(own.col, own.wide), middle(own.row, own.high));
        self.as_fine(moved_there(motion, place, fine))
    }

    /// `add_ref_mv_candidate` (§7.10.2.7 to §7.10.2.9).
    fn try_block(&self, own: &Block, found: &mut Likely, place: Place, much: u32) {
        let cell = self.cell_at(place);
        if !cell.copied {
            return;
        }
        let there = self.moves_at(place);
        let (wide, high) = block_fours(cell.block);
        let moved = |which: usize| {
            let from = usize::try_from(at(&own.from, which)).unwrap_or(0);
            at(&self.frame.motions, from).kind > Moved::Along
        };
        let global = matches!(cell.mode, GLOBAL | GLOBAL_GLOBAL) && wide.min(high) >= 2;
        let vector = |which: usize, there_which: usize| {
            self.as_fine(if global && moved(which) {
                at(&found.global, which)
            } else {
                there.vector(there_which)
            })
        };
        let mut all = [None; 2];
        if own.from[1] > 0 {
            if there.from == own.from {
                all[0] = Some([vector(0, 0), vector(1, 1)]);
            }
        } else {
            for (which, slot) in (0..2).zip(&mut all) {
                *slot = (at(&there.from, which) == own.from[0]).then(|| [vector(0, which), (0, 0)]);
            }
        }
        for vectors in all.into_iter().flatten() {
            found.new |= is_new(cell.mode);
            found.found = true;
            found.add(vectors, much);
        }
    }

    /// `Scan row` and `scan col` (§7.10.2.2, §7.10.2.3): along the block, `far` before it. Whether any was of use.
    fn try_side(&self, own: &Block, found: &mut Likely, far: i32, across: bool) -> bool {
        found.found = false;
        let (row, col) = (own.row.cast_signed(), own.col.cast_signed());
        // (Of lines that are further only every second is looked at.)
        let further = far < -1;
        let (along, from_edge) = if across { (col, row) } else { (row, col) };
        let (side, end) =
            if across { (own.wide, self.map.across) } else { (own.high, self.map.down) };
        let first = along.wrapping_add(if further { 1i32.wrapping_sub(along & 1) } else { 0 });
        let line =
            from_edge.wrapping_add(far).wrapping_add(if further { from_edge & 1 } else { 0 });
        let end = side.min(end.saturating_sub(along.cast_unsigned())).min(16);
        let mut i = 0u32;
        while i < end {
            let along = first.wrapping_add(i.cast_signed());
            let place = if across { (line, along) } else { (along, line) };
            if !self.is_there(place) {
                break;
            }
            let (wide, high) = block_fours(self.cell_at(place).block);
            let mut len = side.min(if across { wide } else { high });
            if further {
                len = len.max(2);
            }
            if side >= 16 {
                len = len.max(4);
            }
            self.try_block(own, found, place, len.wrapping_mul(2));
            i = i.wrapping_add(len.max(1));
        }
        found.found
    }

    /// `Scan point` (§7.10.2.4).
    fn try_corner(&self, own: &Block, found: &mut Likely, over: i32) -> bool {
        found.found = false;
        let place =
            (own.row.cast_signed().wrapping_sub(1), own.col.cast_signed().wrapping_add(over));
        if self.is_there(place) && self.cell_at(place).there {
            self.try_block(own, found, place, 4);
        }
        found.found
    }

    /// `Temporal scan` (§7.10.2.5, §7.10.2.6): what older vectors say.
    fn try_times(&self, own: &Block, found: &mut Likely) {
        let step = |side: u32| if side >= 16 { 4 } else { 2usize };
        for down in (0..own.high.min(16)).step_by(step(own.high)) {
            for over in (0..own.wide.min(16)).step_by(step(own.wide)) {
                self.try_time(own, found, (down.cast_signed(), over.cast_signed()));
            }
        }
        let (wide, high) = (own.wide.cast_signed(), own.high.cast_signed());
        if (2..16).contains(&wide) && (2..16).contains(&high) {
            for (down, over) in [(high, -2), (high, wide), (high.wrapping_sub(2), wide)] {
                // (Only in the same square of 64.)
                let inside = |place: u32, by: i32| {
                    (0..16).contains(&(place & 15).cast_signed().wrapping_add(by))
                };
                if inside(own.row, down) && inside(own.col, over) {
                    self.try_time(own, found, (down, over));
                }
            }
        }
    }

    fn try_time(&self, own: &Block, found: &mut Likely, by: Place) {
        let place = (
            own.row.cast_signed().wrapping_add(by.0) | 1,
            own.col.cast_signed().wrapping_add(by.1) | 1,
        );
        if !self.is_there(place) {
            return;
        }
        let first = by == (0, 0);
        if first {
            found.zero_code = 1;
        }
        let (row, col) = unsigned(place);
        let mut vectors = [(0, 0); 2];
        for (slot, &from) in vectors.iter_mut().zip(own.from.iter().take_while(|own| **own > 0)) {
            let frames = at(&self.past.frames, usize::try_from(from).unwrap_or(0));
            let Some(vector) = self.past.field.get((row / 2, col / 2), frames) else { return };
            *slot = self.as_fine(vector);
        }
        if first {
            let far = |a: Vector, b: Vector| {
                a.0.wrapping_sub(b.0).wrapping_abs().max(a.1.wrapping_sub(b.1).wrapping_abs()) >= 16
            };
            // (Of a block that has only one the second is 0 in both.)
            let any = vectors.iter().zip(found.global).any(|(own, global)| far(*own, global));
            found.zero_code = any.into();
        }
        found.add(vectors, 2);
    }

    /// `Extra search` (§7.10.2.12, §7.10.2.13): vectors to other frames than those wanted.
    fn try_others(&self, own: &Block, found: &mut Likely) {
        let two = own.from[1] > 0;
        let frames = |from: i8| at(&self.past.frames, usize::try_from(from).unwrap_or(0));
        let turned = |vector, from, wanted| turned(vector, frames(from), frames(wanted));
        // For each of two frames wanted, those from it, and those from others.
        let mut same = [([(0, 0); 2], 0usize); 2];
        let mut other = same;
        let push = |to: &mut ([Vector; 2], usize), vector: Vector| {
            let slot = to.0.get_mut(to.1);
            let room = slot.is_some();
            if let Some(slot) = slot {
                *slot = vector;
                to.1 = to.1.wrapping_add(1);
            }
            room
        };
        let end = own
            .wide
            .min(self.map.across.saturating_sub(own.col))
            .min(own.high.min(self.map.down.saturating_sub(own.row)))
            .min(16);
        for across in [true, false] {
            let mut i = 0u32;
            while i < end && found.count < 2 {
                let (row, col) = (own.row.cast_signed(), own.col.cast_signed());
                let place = if across {
                    (row.wrapping_sub(1), col.wrapping_add_unsigned(i))
                } else {
                    (row.wrapping_add_unsigned(i), col.wrapping_sub(1))
                };
                if !self.is_there(place) {
                    break;
                }
                let there = self.moves_at(place);
                for (which, from) in (0..2usize).zip(there.from).filter(|own| own.1 > 0) {
                    let vector = there.vector(which);
                    if two {
                        for (wanted, (same, other)) in
                            own.from.into_iter().zip(same.iter_mut().zip(&mut other))
                        {
                            if from != wanted || !push(same, vector) {
                                push(other, turned(vector, from, wanted));
                            }
                        }
                    } else {
                        let vectors = [turned(vector, from, own.from[0]), (0, 0)];
                        // (One that is there already does not count for more; and no order is made after this.)
                        if !found.all.iter().take(found.count).any(|own| own.0 == vectors) {
                            found.add(vectors, 2);
                        }
                    }
                }
                let (wide, high) = block_fours(self.cell_at(place).block);
                i = i.wrapping_add(if across { wide } else { high });
            }
        }
        if two {
            let mut both = [[(0, 0); 2]; 2];
            let each = same.into_iter().zip(other).zip(found.global);
            for (list, ((same, other), global)) in (0..2usize).zip(each) {
                let all = same.0.into_iter().take(same.1).chain(other.0.into_iter().take(other.1));
                for (slot, vector) in both.iter_mut().zip(all.chain([global; 2])) {
                    if let Some(slot) = slot.get_mut(list) {
                        *slot = vector;
                    }
                }
            }
            let first = usize::from(found.count == 1 && both[0] == found.get(0));
            let from = found.count;
            let rest = both.into_iter().skip(first).take(2usize.wrapping_sub(from));
            for (slot, vectors) in found.all.iter_mut().skip(from).zip(rest) {
                *slot = (vectors, 2);
            }
            found.count = 2;
        } else {
            // (These are there, but do not count.)
            let global = found.global[0];
            for slot in found.all.iter_mut().take(2).skip(found.count) {
                *slot = ([global, (0, 0)], 0);
            }
        }
    }

    /// `find_mv_stack` (§7.10.2).
    pub(crate) fn likely_vectors(&self, own: &Block) -> Likely {
        let mut found = Likely::default();
        for (slot, &from) in found.global.iter_mut().zip(&own.from) {
            if from > 0 {
                *slot = self.global(own, from);
            }
        }
        let mut above = self.try_side(own, &mut found, -1, true);
        let mut before = self.try_side(own, &mut found, -1, false);
        if own.wide.max(own.high) <= 16 {
            above |= self.try_corner(own, &mut found, own.wide.cast_signed());
        }
        let close = usize::from(above).wrapping_add(before.into());
        let near = found.count;
        let new = found.new;
        for own in found.all.iter_mut().take(near) {
            own.1 = own.1.wrapping_add(NEXT_TO_IT);
        }
        if self.frame.uses.as_ref().is_some_and(|own| own.old_vectors) {
            self.try_times(own, &mut found);
        }
        above |= self.try_corner(own, &mut found, -1);
        above |= self.try_side(own, &mut found, -3, true);
        before |= self.try_side(own, &mut found, -3, false);
        if own.high > 1 {
            above |= self.try_side(own, &mut found, -5, true);
        }
        if own.wide > 1 {
            before |= self.try_side(own, &mut found, -5, false);
        }
        let all = usize::from(above).wrapping_add(before.into());
        found.sort(0, near);
        found.sort(near, found.count);
        if found.count < 2 {
            self.try_others(own, &mut found);
        }
        (found.new_code, found.ref_code) = match close {
            0 => (all.min(1), all),
            1 => (3usize.wrapping_sub(new.into()), all.wrapping_add(2)),
            _ => (5usize.wrapping_sub(new.into()), 5),
        };
        // None goes far outside of the frame.
        let within = |v: i32, place: u32, side: u32, end: u32| {
            let far = |fours: i32| fours.wrapping_mul(32);
            let (place, side) = (place.cast_signed(), side.cast_signed());
            let more = far(side).wrapping_add(OUTSIDE);
            let least = far(place).wrapping_neg().wrapping_sub(more);
            let left = end.cast_signed().wrapping_sub(side).wrapping_sub(place);
            v.min(far(left).wrapping_add(more)).max(least)
        };
        let (down, across) = (self.map.down, self.map.across);
        let lists = if own.from[1] > 0 { 2 } else { 1 };
        for (vectors, _) in found.all.iter_mut().take(found.count) {
            for vector in vectors.iter_mut().take(lists) {
                *vector = (
                    within(vector.0, own.row, own.high, down),
                    within(vector.1, own.col, own.wide, across),
                );
            }
        }
        found
    }

    /// `has_overlappable_candidates` (§7.10.3).
    pub(crate) fn has_moving_neighbours(&self, own: &Block) -> bool {
        let moves = |row: u32, col: u32| self.map.moves(row, col).from[0] > 0;
        let (right, bottom) = (
            own.col.saturating_add(own.wide).min(self.map.across),
            own.row.saturating_add(own.high).min(self.map.down),
        );
        let above =
            || (own.col..right).step_by(2).any(|col| moves(own.row.wrapping_sub(1), col | 1));
        let before =
            || (own.row..bottom).step_by(2).any(|row| moves(row | 1, own.col.wrapping_sub(1)));
        own.up && above() || own.left && before()
    }

    /// `find_warp_samples` (§7.10.4).
    pub(crate) fn warp_samples(&self, own: &Block) -> Samples {
        let mut found = Samples::default();
        let (row, col) = (own.row.cast_signed(), own.col.cast_signed());
        let (mut corner_left, mut corner_right) = (true, true);
        for across in [true, false] {
            if !(if across { own.up } else { own.left }) {
                continue;
            }
            let (along, side, end) = if across {
                (own.col, own.wide, self.map.across)
            } else {
                (own.row, own.high, self.map.down)
            };
            let place = |i: u32| {
                if across {
                    (row.wrapping_sub(1), col.wrapping_add_unsigned(i))
                } else {
                    (row.wrapping_add_unsigned(i), col.wrapping_sub(1))
                }
            };
            let there = |i: u32| {
                let (wide, high) = block_fours(self.cell_at(place(i)).block);
                if across { wide } else { high }
            };
            let first = there(0);
            if side <= first {
                let into = along & first.wrapping_sub(1);
                corner_left &= into == 0;
                if across && first.wrapping_sub(into) > side {
                    corner_right = false;
                }
                self.try_sample(own, &mut found, place(0));
            } else {
                let mut i = 0u32;
                while i < side.min(end.saturating_sub(along)) {
                    self.try_sample(own, &mut found, place(i));
                    i = i.wrapping_add(side.min(there(i)).max(1));
                }
            }
        }
        let above = row.wrapping_sub(1);
        if corner_left {
            self.try_sample(own, &mut found, (above, col.wrapping_sub(1)));
        }
        if corner_right && own.wide.max(own.high) <= 16 {
            self.try_sample(own, &mut found, (above, col.wrapping_add_unsigned(own.wide)));
        }
        if found.count == 0 && found.seen > 0 {
            found.count = 1;
        }
        found
    }

    /// `add_sample` (§7.10.4.2).
    fn try_sample(&self, own: &Block, found: &mut Samples, place: Place) {
        if found.seen >= MOST_SAMPLES || !self.is_there(place) {
            return;
        }
        let (cell, there) = (self.cell_at(place), self.moves_at(place));
        if !cell.there || there.from != [own.from[0], -1] {
            return;
        }
        let (wide, high) = block_fours(cell.block);
        let (row, col) = unsigned(place);
        let middle = |place: u32, side: u32| {
            let first = place & !side.wrapping_sub(1);
            first.wrapping_mul(4).wrapping_add(side.wrapping_mul(2)).cast_signed().wrapping_sub(1)
        };
        let (y, x) = (middle(row, high).wrapping_mul(8), middle(col, wide).wrapping_mul(8));
        let (down, over) = there.vector(0);
        let far = down
            .wrapping_sub(own.vectors[0].0)
            .wrapping_abs()
            .wrapping_add(over.wrapping_sub(own.vectors[0].1).wrapping_abs());
        let most = own.wide.max(own.high).wrapping_mul(4).clamp(16, 112).cast_signed();
        found.seen = found.seen.wrapping_add(1);
        if far > most && found.seen > 1 {
            return;
        }
        if let Some(slot) = found.all.get_mut(found.count) {
            *slot = [y, x, y.wrapping_add(down), x.wrapping_add(over)];
        }
        found.count = found.count.wrapping_add((far <= most).into());
    }
}

/// How far a frame's motion takes what is at a place, across and down.
fn moved_there(motion: Motion, (x, y): (i64, i64), fine: bool) -> Vector {
    let by = motion.by.map(i64::from);
    match motion.kind {
        Moved::Not => (0, 0),
        Moved::Along => {
            let [down, over, ..] = motion.by;
            (down.wrapping_shr(WARP_BITS - 3), over.wrapping_shr(WARP_BITS - 3))
        }
        Moved::Turned | Moved::Affine => {
            let one = 1i64.wrapping_shl(WARP_BITS);
            let sum = |a: i64, b: i64, c: i64| {
                a.wrapping_mul(x).wrapping_add(b.wrapping_mul(y)).wrapping_add(c)
            };
            let over = sum(by[2].wrapping_sub(one), by[3], by[0]);
            let down = sum(by[4], by[5].wrapping_sub(one), by[1]);
            let fit = |v: i64| {
                if fine {
                    rounded(v, WARP_BITS - 3)
                } else {
                    rounded(v, WARP_BITS - 2).wrapping_mul(2)
                }
            };
            (fit(down), fit(over))
        }
    }
}

/// Eighths of a sample as quarters, towards 0; or, of a frame of `whole` vectors, as the nearest sample, halves towards 0.
fn coarser(v: i32, whole: bool) -> i32 {
    let much = v.wrapping_abs();
    let much = if whole { much.wrapping_add(3) & !7 } else { much & !1 };
    if v < 0 { much.wrapping_neg() } else { much }
}

/// A vector to a frame so many before this one, as one to another: turned round if one is after this and the other is not.
fn turned(vector: Vector, frames: i32, wanted: i32) -> Vector {
    if (frames < 0) == (wanted < 0) {
        vector
    } else {
        (vector.0.wrapping_neg(), vector.1.wrapping_neg())
    }
}

#[cfg(test)]
mod tests {
    use super::{Motion, Moved, coarser, moved_there, turned};

    #[test]
    fn a_frame_moves_what_is_at_a_place() {
        const ONE: i32 = 1 << 16;
        // 3 samples and an eighth down, one and a half back: wherever it is.
        let along = [3 * ONE + ONE / 8, -ONE * 3 / 2, 0, 0, 0, 0];
        // A 64th larger, and at the first place 1 sample to the right and 2 up.
        let larger = [ONE, -2 * ONE, ONE + ONE / 64, 0, 0, ONE + ONE / 64];
        for (kind, by, place, fine, wanted) in [
            (Moved::Not, along, (64, 64), true, (0, 0)),
            (Moved::Along, along, (64, 64), true, (25, -12)),
            (Moved::Along, along, (0, 9), false, (25, -12)),
            (Moved::Turned, larger, (0, 0), true, (-16, 8)),
            (Moved::Turned, larger, (64, 128), true, (0, 16)),
            // An eighth more, which is no quarter: halves go away from 0.
            (Moved::Turned, larger, (8, 120), true, (-1, 9)),
            (Moved::Turned, larger, (8, 120), false, (-2, 10)),
        ] {
            let own = moved_there(Motion { kind, by }, place, fine);
            assert_eq!(own, wanted, "{kind:?} {place:?} {fine}");
        }
    }

    #[test]
    fn vectors_are_no_finer_than_a_frame_has_them() {
        // `lower_mv_precision` (§7.10.2.10). No film shows those of whole samples, for `aomenc` makes none.
        for (v, quarters, whole) in [
            (0, 0, 0),
            (1, 0, 0),
            (2, 2, 0),
            (3, 2, 0),
            (4, 4, 0),
            (5, 4, 8),
            (8, 8, 8),
            (12, 12, 8),
            (13, 12, 16),
        ] {
            assert_eq!((coarser(v, false), coarser(v, true)), (quarters, whole), "{v}");
            assert_eq!((coarser(-v, false), coarser(-v, true)), (-quarters, -whole), "-{v}");
        }
    }

    #[test]
    fn a_vector_to_the_other_side_is_turned_round() {
        // One of this frame's own time is not after it.
        for (frames, wanted, same) in [
            (1, 2, true),
            (-1, -2, true),
            (1, -1, false),
            (-3, 1, false),
            (0, 1, true),
            (1, 0, true),
            (0, -1, false),
            (-1, 0, false),
        ] {
            let own = turned((3, -5), frames, wanted);
            assert_eq!(own, if same { (3, -5) } else { (-3, 5) }, "{frames} {wanted}");
        }
    }
}
