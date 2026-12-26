//! Vectors that a frame leaves for those after it (§7.19), and what those make of them (§7.9): how what is at a place now
//! moved, as far as frames shown before and after this one can tell.

use crate::frame::Uses;
use crate::refs::{BACKWARD, GOLDEN, KEPT, Known, OTHER, SECOND_OTHER, later};
use crate::sequence::Sequence;
use crate::tables::DIV_MULT;
use crate::tile::{Map, at, size};
use crate::vectors::Moves;
use crate::{Error, many};

/// Down and across, in eighths of a sample.
pub(crate) type Vector = (i32, i32);

/// Vectors longer than this are not kept.
const LONGEST_KEPT: i16 = (1 << 12) - 1;
/// Frames further apart than this are of no use to each other.
const FURTHEST: i32 = 31;
/// So many more frames' vectors are looked at after the last one's; the first of those after this one always is.
const MORE_FIELDS: i32 = 1;
/// A vector is not taken further across than so many squares of 8, from the 64 it is in; nor any further down.
const FURTHEST_ACROSS: i32 = 8;

/// One for each 8 by 8 samples: which frame it is from (0: none), and how far.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Left {
    from: u8,
    vector: (i16, i16),
}

/// A frame's vectors, as it leaves them.
pub(crate) fn left(
    map: &Map,
    uses: &Uses,
    sequence: &Sequence,
    order: u32,
) -> Result<Vec<Left>, Error> {
    let (wide, high) = (map.across / 2, map.down / 2);
    let mut all = many(size(wide.saturating_mul(high)), Left::default())?;
    let before = are_before(sequence, uses.orders, order);
    let places = (0..high).flat_map(|y| (0..wide).map(move |x| (y, x)));
    for (slot, (y, x)) in all.iter_mut().zip(places) {
        let own = map.moves(y.wrapping_mul(2).wrapping_add(1), x.wrapping_mul(2).wrapping_add(1));
        *slot = left_by(own, before);
    }
    Ok(all)
}

/// Which of the frames used are shown before this one: only vectors to those are kept.
fn are_before(sequence: &Sequence, orders: [u32; KEPT], order: u32) -> [bool; KEPT] {
    orders.map(|own| later(sequence, own, order) < 0)
}

/// What is kept of a block: the last of its vectors that may be.
fn left_by(own: Moves, before: [bool; KEPT]) -> Left {
    let mut left = Left::default();
    for (from, vector) in own.from.into_iter().zip(own.vectors) {
        let from = u8::try_from(from).unwrap_or(0);
        let short = |v: i16| v.saturating_abs() <= LONGEST_KEPT;
        if from > 0 && at(&before, from) && short(vector.0) && short(vector.1) {
            left = Left { from, vector };
        }
    }
    left
}

/// `get_mv_projection` (§7.9.3): how far it is in so many frames, if it is so far in others.
fn stretched((down, over): Vector, frames: i32, of: i32) -> Vector {
    let share = i32::from(at(&DIV_MULT, usize::try_from(of.clamp(0, FURTHEST)).unwrap_or(0)));
    let much = frames.clamp(-FURTHEST, FURTHEST).wrapping_mul(share);
    let one = |v: i32| {
        // (No vector here is longer than 2^12, so it fits.)
        let v = v.wrapping_mul(much);
        let own = v.wrapping_abs().wrapping_add(1 << 13).wrapping_shr(14);
        let own = if v < 0 { own.wrapping_neg() } else { own };
        own.clamp(-(1 << 14) + 1, (1 << 14) - 1)
    };
    (one(down), one(over))
}

/// One for each 8 by 8 samples: a vector, and how many frames it is for; 0: there is none.
#[derive(Debug, Clone, Copy, Default)]
struct Path {
    vector: (i16, i16),
    frames: i8,
}

/// How what is at each place moved.
#[derive(Debug, Default)]
pub(crate) struct Field {
    wide: u32,
    all: Vec<Path>,
}

impl Field {
    /// `motion_field_estimation` (§7.9.1). `known`: for each frame used, what is known of it and its vectors.
    pub(crate) fn new(
        (across, down): (u32, u32),
        sequence: &Sequence,
        (order, orders): (u32, [u32; KEPT]),
        known: &[Option<(&Known, &[Left])>; KEPT],
    ) -> Result<Self, Error> {
        let (wide, high) = (across / 2, down / 2);
        let mut field = Self { wide, all: many(size(wide.saturating_mul(high)), Path::default())? };
        let mut take = |name: usize, back: bool| {
            let Some((own, vectors)) = known.get(name).copied().flatten() else { return false };
            // (Those of a frame of another size are of no use; one that uses no others has none.)
            if own.kind.is_intra() || own.fours() != (across, down) {
                return false;
            }
            let time = at(&orders, name);
            field.take((own, vectors), sequence, (time, order), back);
            true
        };
        // The last frame, unless what it was made with is the golden one of this.
        let last = known.get(1).copied().flatten();
        if last.is_some_and(|own| at(&own.0.orders, OTHER) != at(&orders, GOLDEN)) {
            take(1, true);
        }
        let mut more = MORE_FIELDS;
        for name in [BACKWARD, SECOND_OTHER, OTHER] {
            let after = later(sequence, at(&orders, name), order) > 0;
            if after && (name != OTHER || more >= 0) && take(name, false) {
                more = more.wrapping_sub(1);
            }
        }
        if more >= 0 {
            take(2, true);
        }
        Ok(field)
    }

    /// The projection process (§7.9.2). `back`: the frame is of a time before this one.
    fn take(
        &mut self,
        (known, vectors): (&Known, &[Left]),
        sequence: &Sequence,
        (time, order): (u32, u32),
        back: bool,
    ) {
        let to_this = later(sequence, time, order);
        if to_this.wrapping_abs() > FURTHEST {
            return;
        }
        let far = known.orders.map(|own| later(sequence, time, own));
        let wide = self.wide.cast_signed();
        let rows = vectors.chunks_exact(size(self.wide.max(1)));
        let high = i32::try_from(rows.len()).unwrap_or(0);
        for (y, row) in (0..high).zip(rows) {
            for (x, own) in (0..wide).zip(row) {
                let frames = at(&far, own.from);
                if own.from == 0 || !(1..=FURTHEST).contains(&frames) {
                    continue;
                }
                let vector = (i32::from(own.vector.0), i32::from(own.vector.1));
                let signed = if back { to_this.wrapping_neg() } else { to_this };
                let (down, over) = stretched(vector, signed, frames);
                let moved = |from: i32, by: i32, end: i32, most: i32| {
                    let eights = by.wrapping_abs().wrapping_shr(6);
                    let less = (by < 0) != back;
                    let to = from.wrapping_add(if less { eights.wrapping_neg() } else { eights });
                    let first = from & !7;
                    let allowed =
                        first.wrapping_sub(most)..first.wrapping_add(8).wrapping_add(most);
                    ((0..end).contains(&to) && allowed.contains(&to)).then_some(to.cast_unsigned())
                };
                let (Some(y), Some(x)) =
                    (moved(y, down, high, 0), moved(x, over, wide, FURTHEST_ACROSS))
                else {
                    continue;
                };
                let place = size(y.wrapping_mul(self.wide).wrapping_add(x));
                if let Some(slot) = self.all.get_mut(place) {
                    *slot = Path { vector: own.vector, frames: i8::try_from(frames).unwrap_or(0) };
                }
            }
        }
    }

    /// The vector at a place, in squares of 8, to a frame so many before this one.
    pub(crate) fn get(&self, (y, x): (u32, u32), frames: i32) -> Option<Vector> {
        let own = self.all.get(size(y.wrapping_mul(self.wide).wrapping_add(x)))?;
        let vector = (i32::from(own.vector.0), i32::from(own.vector.1));
        (own.frames != 0).then(|| stretched(vector, frames, own.frames.into()))
    }
}

#[cfg(test)]
mod tests {
    use super::{Field, Left, Moves, Path, are_before, left_by, stretched};
    use crate::frame::tests::{KEY, read, sequence};
    use crate::refs::{KEPT, Known8};
    use crate::sequence::Sequence;

    #[test]
    fn a_frame_leaves_short_vectors_to_those_before_it() {
        let sequence = Sequence { order_bits: 7, ..sequence() };
        // The third is of its own time, and the fourth after it.
        let before = are_before(&sequence, [0, 9, 4, 10, 12, 0, 0, 0], 10);
        assert_eq!(before, [true, true, true, false, false, true, true, true]);
        for (from, vectors, wanted) in [
            ([1, -1], [(5, 6), (0, 0)], (1, (5, 6))),
            ([1, 2], [(5, 6), (7, 8)], (2, (7, 8))),
            ([1, 3], [(5, 6), (7, 8)], (1, (5, 6))),
            ([1, 0], [(5, 6), (7, 8)], (1, (5, 6))),
            ([4, -1], [(5, 6), (0, 0)], (0, (0, 0))),
            ([0, -1], [(5, 6), (0, 0)], (0, (0, 0))),
            // `REFMVS_LIMIT`: 2^12 is too long, either way.
            ([1, -1], [(4095, -4095), (0, 0)], (1, (4095, -4095))),
            ([1, -1], [(4096, 0), (0, 0)], (0, (0, 0))),
            ([1, -1], [(0, -4096), (0, 0)], (0, (0, 0))),
            ([1, 2], [(5, 6), (-4096, 0)], (1, (5, 6))),
        ] {
            let own = left_by(Moves { from, vectors, ..Moves::default() }, before);
            assert_eq!((own.from, own.vector), wanted, "{from:?} {vectors:?}");
        }
    }

    #[test]
    fn vectors_are_stretched_as_far_as_they_may_be() {
        for (vector, frames, of, wanted) in [
            ((8, -8), 2, 1, (16, -16)),
            ((8, -8), -1, 2, (-4, 4)),
            // Halves go away from 0.
            ((1, -1), 1, 2, (1, -1)),
            ((4095, -4095), 4, 1, (16_380, -16_380)),
            // Less than 2^14, both ways.
            ((4096, -4096), 4, 1, (16_383, -16_383)),
            ((4095, -4095), 31, 1, (16_383, -16_383)),
            // No more than 31 frames.
            ((8, -8), 40, 1, (248, -248)),
        ] {
            assert_eq!(stretched(vector, frames, of), wanted, "{vector:?} {frames} {of}");
        }
    }

    #[test]
    fn frames_too_far_away_leave_nothing() {
        let mut known =
            read(KEY, &sequence(), &mut Known8::default()).unwrap().1.all[0].take().unwrap();
        let sequence = Sequence { order_bits: 7, ..sequence() };
        let order = 64;
        for (time, there) in [(33, true), (32, false), (95, true), (96, false)] {
            // It is of the frame just before it.
            known.orders = [time - 1; KEPT];
            let mut field = Field { wide: 1, all: vec![Path::default()] };
            let vectors = [Left { from: 1, vector: (0, 0) }];
            field.take((&known, &vectors), &sequence, (time, order), time < order);
            assert_eq!(field.get((0, 0), 1), there.then_some((0, 0)), "{time}");
        }
    }
}
