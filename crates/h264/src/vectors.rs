//! What vectors are expected to be, by those next to them (§8.4.1.3).

use crate::grid::{Block, Motion, Near, Steps, UNUSED};

/// A square that is not there, or not read yet.
pub(crate) const MISSING: i8 = -2;
/// How many squares a row has in [`Around`]: one before the four of the macroblock, and one after them.
const ROW: usize = 6;
/// And in all, with the row above.
const ALL: usize = 30;

/// Where a square of 4 by 4 is, from the one that is left of the first and above it.
#[inline]
pub(crate) fn spot(x: usize, y: usize) -> usize {
    y.wrapping_add(1).wrapping_mul(ROW).wrapping_add(x).wrapping_add(1)
}

/// A square's place in a list, and its vector.
pub(crate) type One = (i8, [i16; 2]);

/// The squares of a macroblock, and those next to it, for one list.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Around {
    refs: [i8; ALL],
    vectors: [[i16; 2]; ALL],
    steps: [[u8; 2]; ALL],
    /// What is to the left of a row of squares and one line above it.
    slant: [One; 4],
}

/// How something counts that is of lines of the other kind (§8.4.1.3.2).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Turn {
    Same,
    /// The macroblock is of a field, and what is next to it of a frame; or the other way round.
    ToField,
    ToFrame,
}

impl Turn {
    fn of(is_field: bool, other: bool) -> Self {
        match (is_field, other) {
            (true, false) => Self::ToField,
            (false, true) => Self::ToFrame,
            _ => Self::Same,
        }
    }

    #[inline]
    fn one(self, (which, [x, y]): One) -> One {
        match self {
            Self::Same => (which, [x, y]),
            _ if which < 0 => (which, [x, y]),
            Self::ToField => (which.wrapping_mul(2), [x, y.wrapping_div(2)]),
            Self::ToFrame => (which.wrapping_shr(1), [x, y.wrapping_mul(2)]),
        }
    }

    #[inline]
    fn step(self, [x, y]: [u8; 2]) -> [u8; 2] {
        match self {
            Self::Same => [x, y],
            Self::ToField => [x, y.wrapping_shr(1)],
            Self::ToFrame => [x, y.saturating_mul(2)],
        }
    }
}

/// A square of a macroblock that was read.
#[inline]
fn get(all: &[Motion], at: usize, list: usize, spot: usize) -> One {
    let Some(own) = all.get(at) else { return (MISSING, [0; 2]) };
    // (Two squares of 4 by 4 across and down are one of 8 by 8.)
    let large = spot.wrapping_shr(2) & 2 | spot.wrapping_shr(1) & 1;
    let which = own.refs.get(list).and_then(|own| own.get(large)).copied().unwrap_or(UNUSED);
    let vector = own.vectors.get(list).and_then(|own| own.get(spot)).copied().unwrap_or_default();
    (which, if which < 0 { [0; 2] } else { vector })
}

impl Around {
    /// Nothing around: no neighbour is there, so all count as missing and as standing still (§8.4.1.3.2).
    pub(crate) const NONE: Self = Self {
        refs: [MISSING; ALL],
        vectors: [[0; 2]; ALL],
        steps: [[0; 2]; ALL],
        slant: [(MISSING, [0; 2]); 4],
    };

    /// From what is next to a macroblock. (`steps` are empty where they are of no use.)
    pub(crate) fn new(
        list: usize,
        near: &Near,
        (is_mixed, is_field): (bool, bool),
        (all, steps, blocks): (&[Motion], &[Steps], &[Block]),
    ) -> Self {
        let mut own = Self::NONE;
        if !is_mixed {
            own.plain(list, near, (all, steps));
            return own;
        }
        let turn = |at: usize| Turn::of(is_field, blocks.get(at).is_some_and(|own| own.is_field));
        let step = |at: usize, spot: usize| {
            let own = steps.get(at).and_then(|own| own.get(list)).and_then(|own| own.get(spot));
            own.copied().unwrap_or_default()
        };
        if let Some(at) = near.above {
            let turn = turn(at);
            for x in 0..4usize {
                let from = x.wrapping_add(12);
                let slot = x.wrapping_add(1);
                own.put(slot, turn.one(get(all, at, list, from)));
                if let Some(to) = own.steps.get_mut(slot) {
                    *to = turn.step(step(at, from));
                }
            }
        }
        if let Some(at) = near.right {
            own.put(5, turn(at).one(get(all, at, list, 12)));
        }
        if near.left.is_some() {
            for (&(at, row), y) in near.rows.iter().zip(0..4) {
                let from = row.wrapping_mul(4).wrapping_add(3);
                let (turn, slot) = (turn(at), spot(0, y).wrapping_sub(1));
                own.put(slot, turn.one(get(all, at, list, from)));
                if let Some(to) = own.steps.get_mut(slot) {
                    *to = turn.step(step(at, from));
                }
            }
        }
        for (to, from) in own.slant.iter_mut().zip(near.slant) {
            if let Some((at, row)) = from {
                let from = row.wrapping_mul(4).wrapping_add(3);
                *to = turn(at).one(get(all, at, list, from));
            }
        }
        own
    }

    /// What is next to a macroblock where all are of the same lines.
    #[inline]
    fn plain(&mut self, list: usize, near: &Near, (all, steps): (&[Motion], &[Steps])) {
        let get = |at: Option<usize>| {
            let own = all.get(at?)?;
            Some((own.refs.get(list)?, own.vectors.get(list)?))
        };
        let steps = |at: Option<usize>| steps.get(at?)?.get(list);
        // (Of an unused list the vectors are 0: see [`Motion::NONE`].)
        if let Some((refs, vectors)) = get(near.above) {
            for (to, from) in self.refs.iter_mut().skip(1).zip([refs[2], refs[2], refs[3], refs[3]])
            {
                *to = from;
            }
            let [.., a, b, c, d] = vectors;
            for (to, from) in self.vectors.iter_mut().skip(1).zip([*a, *b, *c, *d]) {
                *to = from;
            }
            if let Some([.., a, b, c, d]) = steps(near.above) {
                for (to, from) in self.steps.iter_mut().skip(1).zip([*a, *b, *c, *d]) {
                    *to = from;
                }
            }
        }
        if let Some((refs, vectors)) = get(near.right) {
            (self.refs[5], self.vectors[5]) = (refs[2], vectors[12]);
        }
        if let Some((refs, vectors)) = get(near.left) {
            let [a, b, c, d] = [vectors[3], vectors[7], vectors[11], vectors[15]];
            (self.refs[6], self.refs[12]) = (refs[1], refs[1]);
            (self.refs[18], self.refs[24]) = (refs[3], refs[3]);
            (self.vectors[6], self.vectors[12]) = (a, b);
            (self.vectors[18], self.vectors[24]) = (c, d);
            self.slant = [self.slant[0], (refs[1], a), (refs[1], b), (refs[3], c)];
            if let Some(own) = steps(near.left) {
                (self.steps[6], self.steps[12]) = (own[3], own[7]);
                (self.steps[18], self.steps[24]) = (own[11], own[15]);
            }
        }
        if let Some((refs, vectors)) = get(near.slant[0].map(|own| own.0)) {
            self.slant[0] = (refs[3], vectors[15]);
        }
    }

    #[inline]
    fn put(&mut self, slot: usize, (which, vector): One) {
        if let Some(to) = self.refs.get_mut(slot) {
            *to = which;
        }
        if let Some(to) = self.vectors.get_mut(slot) {
            *to = vector;
        }
    }

    #[inline]
    fn get(&self, slot: usize) -> One {
        let which = self.refs.get(slot).copied().unwrap_or(MISSING);
        (which, self.vectors.get(slot).copied().unwrap_or_default())
    }

    /// Notes what a part is: from a square on, so many across and down.
    pub(crate) fn fill(&mut self, (x, y): (usize, usize), (wide, high): (usize, usize), own: One) {
        for row in 0..high {
            for column in 0..wide {
                self.put(spot(x.wrapping_add(column), y.wrapping_add(row)), own);
            }
        }
    }

    /// The same of how far its vector was from what was expected.
    pub(crate) fn fill_steps(
        &mut self,
        (x, y): (usize, usize),
        (wide, high): (usize, usize),
        own: [u8; 2],
    ) {
        for row in 0..high {
            for column in 0..wide {
                let slot = spot(x.wrapping_add(column), y.wrapping_add(row));
                if let Some(to) = self.steps.get_mut(slot) {
                    *to = own;
                }
            }
        }
    }

    /// How far the vectors to the left of a square and above it were from what was expected, together.
    #[inline]
    pub(crate) fn sum(&self, x: usize, y: usize) -> [u16; 2] {
        let slot = spot(x, y);
        let get = |slot: usize| self.steps.get(slot).copied().unwrap_or_default();
        let (left, above) = (get(slot.wrapping_sub(1)), get(slot.wrapping_sub(ROW)));
        [0, 1].map(|at: usize| {
            let own = [left, above].map(|own| u16::from(own.get(at).copied().unwrap_or(0)));
            own[0].wrapping_add(own[1])
        })
    }

    /// What is left of a part, above it, and above it to the right, or if that is not there to the left.
    #[inline]
    pub(crate) fn next(&self, x: usize, y: usize, wide: usize) -> [One; 3] {
        let slot = spot(x, y);
        let left = self.get(slot.wrapping_sub(1));
        let above = self.get(slot.wrapping_sub(ROW));
        let mut right = self.get(slot.wrapping_sub(ROW).wrapping_add(wide));
        if right.0 == MISSING {
            right = if x == 0 {
                self.slant.get(y).copied().unwrap_or((MISSING, [0; 2]))
            } else {
                self.get(slot.wrapping_sub(ROW).wrapping_sub(1))
            };
        }
        [left, above, right]
    }

    /// What is expected of the vector of a part that is so wide (§8.4.1.3).
    pub(crate) fn guess(&self, x: usize, y: usize, wide: usize, which: i8) -> [i16; 2] {
        median(self.next(x, y, wide), which)
    }

    /// The same of one of two parts of a macroblock that lie above each other, or side by side.
    pub(crate) fn guess_half(&self, is_tall: bool, is_second: bool, which: i8) -> [i16; 2] {
        let (x, y, wide) = match (is_tall, is_second) {
            (false, false) => (0, 0, 4),
            (false, true) => (0, 2, 4),
            (true, false) => (0, 0, 2),
            (true, true) => (2, 0, 2),
        };
        let next = self.next(x, y, wide);
        let likely = match (is_tall, is_second) {
            (false, false) => next[1],
            (false, true) | (true, false) => next[0],
            (true, true) => next[2],
        };
        if likely.0 == which { likely.1 } else { median(next, which) }
    }

    /// The vector of a macroblock that is skipped (§8.4.1.1).
    pub(crate) fn guess_skipped(&self) -> [i16; 2] {
        let next = self.next(0, 0, 4);
        let is_still = |own: One| own.0 == MISSING || own == (0, [0; 2]);
        if is_still(next[0]) || is_still(next[1]) { [0; 2] } else { median(next, 0) }
    }

    /// Writes down what the macroblock's own squares are.
    pub(crate) fn store(&self, vectors: &mut [[i16; 2]; 16], refs: &mut [i8; 4]) {
        for (row, y) in vectors.as_chunks_mut::<4>().0.iter_mut().zip(0..4) {
            let slot = spot(0, y);
            for (to, from) in row.iter_mut().zip(self.vectors.iter().skip(slot)) {
                *to = *from;
            }
        }
        for (to, at) in refs.iter_mut().zip([spot(0, 0), spot(2, 0), spot(0, 2), spot(2, 2)]) {
            *to = self.refs.get(at).copied().unwrap_or(UNUSED).max(UNUSED);
        }
    }

    pub(crate) fn store_steps(&self, steps: &mut [[u8; 2]; 16]) {
        for (row, y) in steps.as_chunks_mut::<4>().0.iter_mut().zip(0..4) {
            for (to, from) in row.iter_mut().zip(self.steps.iter().skip(spot(0, y))) {
                *to = *from;
            }
        }
    }
}

/// §8.4.1.3.1.
fn median(next: [One; 3], which: i8) -> [i16; 2] {
    let [left, above, right] = next;
    if above.0 == MISSING && right.0 == MISSING && left.0 != MISSING {
        return left.1;
    }
    let mut same = next.iter().filter(|own| own.0 == which);
    if let (Some(own), None) = (same.next(), same.next()) {
        return own.1;
    }
    let middle = |a: i16, b: i16, c: i16| a.max(b).min(a.min(b).max(c));
    [middle(left.1[0], above.1[0], right.1[0]), middle(left.1[1], above.1[1], right.1[1])]
}
