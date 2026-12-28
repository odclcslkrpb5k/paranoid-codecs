//! From which places of other pictures a macroblock is made (§7.5, §7.6, §7.7.4).

use crate::blocks::{Reader, Task};
use crate::frame::{Shape, Was, What};
use crate::header::{Head, Kind, Sequence};
use crate::motion::{Place, Put, View, Way, halves, quarters, warped};

/// The motions of a macroblock.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Moves {
    pub(crate) what: What,
    /// The whole picture before is turned.
    pub(crate) is_warped: bool,
    /// Whether it has any, forward and backward.
    pub(crate) has: [bool; 2],
    /// Forward and backward: those of its four blocks, or those of its two fields in lines of these.
    pub(crate) vectors: [[[i32; 2]; 4]; 2],
    /// Whether each field is made of the lower one.
    pub(crate) refs: [[bool; 2]; 2],
}

/// The middle one of three, of those that are there: one that is not is 0, and if there is only one it is that (§7.5.5).
pub(crate) fn middle(three: [Option<[i16; 2]>; 3]) -> [i16; 2] {
    let mut there = three.iter().flatten();
    if let (Some(own), None) = (there.next(), there.next()) {
        return *own;
    }
    let [a, b, c] = three.map(Option::unwrap_or_default);
    let of = |a: i16, b: i16, c: i16| a.max(b).min(a.min(b).max(c));
    let ([ax, ay], [bx, by], [cx, cy]) = (a, b, c);
    [of(ax, bx, cx), of(ay, by, cy)]
}

/// In which column and row a macroblock is.
pub(crate) fn place_of(at: usize, across: usize) -> (usize, usize) {
    (at.checked_rem(across).unwrap_or(0), at.checked_div(across).unwrap_or(0))
}

/// Halves of samples of brightness as those of colour, of which there are half as many: what is right between two of these is kept there.
fn halve(own: i32) -> i32 {
    own.wrapping_shr(1) | (own & 1)
}

impl Moves {
    /// None at all, from the picture before.
    pub(crate) const STILL: Self = Self {
        what: What::Moved,
        is_warped: false,
        has: [true, false],
        vectors: [[[0; 2]; 4]; 2],
        refs: [[false; 2]; 2],
    };
    pub(crate) const WARPED: Self = Self { is_warped: true, ..Self::STILL };

    pub(crate) fn of(was: &Was) -> Self {
        let mut own = Self { what: was.what, refs: [was.refs; 2], ..Self::STILL };
        let [forward, _] = &mut own.vectors;
        *forward = if was.what == What::Fields {
            let [top, bottom] = was.fields.map(|own| own.map(i32::from));
            [top, bottom, [0; 2], [0; 2]]
        } else {
            was.vectors.map(|own| own.map(i32::from))
        };
        own
    }

    /// Made of those that the same macroblock has in the picture after this one, and of a small difference (§7.5.9.5, §7.6.2.2).
    pub(crate) fn direct(was: &Was, delta: [i16; 2], task: &Task<'_>) -> Self {
        let delta = delta.map(i32::from);
        let [before, all] = task.head.times;
        let part = |own: [i32; 2], (before, all): (i32, i32)| {
            let mut out = [[0; 2]; 2];
            let [forward, backward] = &mut out;
            for (((to, back), own), delta) in forward.iter_mut().zip(backward).zip(own).zip(delta) {
                let of = |time: i32| time.wrapping_mul(own).checked_div(all).unwrap_or(0);
                *to = of(before).wrapping_add(delta);
                *back =
                    if delta == 0 { of(before.wrapping_sub(all)) } else { to.wrapping_sub(own) };
            }
            out
        };
        let mut own = Self { has: [true; 2], ..Self::of(was) };
        let from = own.vectors;
        let [from, _] = from;
        let [forward, backward] = &mut own.vectors;
        if was.what == What::Fields {
            let [before, all] = task.head.fields;
            own.refs = [was.refs, [false, true]];
            let fields = forward.iter_mut().zip(backward).zip(from).zip(was.refs).zip([0, 1]);
            for ((((forward, backward), own), is_lower), field) in fields {
                // (How much later or earlier the field is that it is made of.)
                let apart = i32::from(is_lower).wrapping_sub(field);
                let apart = if task.head.top_first { apart.wrapping_neg() } else { apart };
                let times = (before.wrapping_add(apart), all.wrapping_add(apart));
                [*forward, *backward] = part(own, times);
            }
            return own;
        }
        if task.film.is_quarter {
            own.what = What::Four;
        }
        for ((forward, backward), own) in forward.iter_mut().zip(backward).zip(from) {
            [*forward, *backward] = part(own, (before, all));
        }
        own
    }
}

/// How the picture before is turned and stretched, for brightness and for colour.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shift {
    light: Way,
    colour: Way,
    is_quarter: bool,
    /// The farthest a motion can be said to go.
    most: i64,
}

/// Divided to the nearest, and what is right between two away from 0.
fn nearest(own: i64, by: i64) -> i64 {
    let half = by.wrapping_shr(1);
    let own = if own < 0 { own.wrapping_sub(half) } else { own.wrapping_add(half) };
    own.checked_div(by).unwrap_or(0)
}

impl Shift {
    /// By where the corners of a picture go (§7.7.4, §7.7.5).
    pub(crate) fn new(film: &Sequence, head: &Head) -> Option<Self> {
        let warp = film.warp.filter(|_| head.kind == Kind::Warped)?;
        // Parts of a sample, and how many of those make sixteenths.
        let s = 1i64.wrapping_shl(warp.finer);
        let r = 16i64.checked_div(s)?;
        let (w, h) = (i64::from(film.size.0), i64::from(film.size.1));
        let [c0, c1, c2] = head.corners.map(|own| own.map(i64::from));
        let ([dx0, dy0], [dx1, dy1], [dx2, dy2]) = (c0, c1, c2);
        let half = s.wrapping_shr(1);
        let [i0, j0] = [dx0.wrapping_mul(half), dy0.wrapping_mul(half)];
        let most = 1i64.wrapping_shl(head.reach.first()?.wrapping_add(4));
        let is_quarter = film.is_quarter;
        let straight = |first: [i64; 2]| Way {
            first,
            across: [s, 0],
            down: [0, s],
            bits: 0,
            finer: warp.finer,
        };
        if warp.points < 2 {
            let colour = [i0, j0].map(|own| own.wrapping_shr(1) | (own & 1));
            let (light, colour) = (straight([i0, j0]), straight(colour));
            return Some(Self { light, colour, is_quarter, most });
        }
        // Where the corners would go if the picture had sides of powers of two, in sixteenths.
        let up = |own: i64| {
            (1i64.wrapping_shl(own.wrapping_sub(1).max(1).checked_ilog2().unwrap_or(0)))
                .wrapping_mul(2)
        };
        let up = |own: i64| if own <= 2 { 2 } else { up(own) };
        let (wide, high) = (up(w), up(h));
        let corner =
            |far: i64, whole: i64| far.wrapping_mul(r).wrapping_sub(whole.wrapping_mul(16));
        let between = |first: i64, last: i64, long: i64, all: i64| {
            let sum = long.wrapping_sub(all).wrapping_mul(first);
            nearest(sum.wrapping_add(all.wrapping_mul(last)), long)
        };
        let i1 = half.wrapping_mul(w.wrapping_mul(2).wrapping_add(dx1).wrapping_add(dx0));
        let j1 = half.wrapping_mul(dy1.wrapping_add(dy0));
        let (first_x, first_y) = (corner(i0, 0), corner(j0, 0));
        // How far across a sample goes, times 16 and the width; and how far down.
        let across = [
            wide.wrapping_mul(16)
                .wrapping_add(between(first_x, corner(i1, w), w, wide))
                .wrapping_sub(first_x),
            between(first_y, corner(j1, 0), w, wide).wrapping_sub(first_y),
        ];
        let log = |own: i64| own.checked_ilog2().unwrap_or(0);
        let [ax, ay] = across;
        let (across, down, size) = if warp.points == 2 {
            (across, [ay.wrapping_neg(), ax], log(wide))
        } else {
            let i2 = half.wrapping_mul(dx2.wrapping_add(dx0));
            let j2 = half.wrapping_mul(h.wrapping_mul(2).wrapping_add(dy2).wrapping_add(dy0));
            let down = [
                between(first_x, corner(i2, 0), h, high).wrapping_sub(first_x),
                high.wrapping_mul(16)
                    .wrapping_add(between(first_y, corner(j2, h), h, high))
                    .wrapping_sub(first_y),
            ];
            let across = across.map(|own| own.wrapping_mul(high));
            (across, down.map(|own| own.wrapping_mul(wide)), log(wide).wrapping_add(log(high)))
        };
        let bits = size.wrapping_add(log(r));
        let round = 1i64.wrapping_shl(bits.wrapping_sub(1));
        let light = Way {
            first: [i0, j0].map(|own| own.wrapping_shl(bits).wrapping_add(round)),
            across,
            down,
            bits,
            finer: warp.finer,
        };
        // (Four times as finely: a sample of colour lies between four of brightness.)
        let ([ax, ay], [bx, by]) = (across, down);
        let unit = 16i64.wrapping_shl(size);
        let first = |own: i64, a: i64, b: i64| {
            let own = own.wrapping_shl(bits.wrapping_add(1)).wrapping_sub(unit);
            own.wrapping_add(a).wrapping_add(b).wrapping_add(round.wrapping_mul(4))
        };
        let colour = Way {
            first: [first(i0, ax, bx), first(j0, ay, by)],
            across: across.map(|own| own.wrapping_mul(4)),
            down: down.map(|own| own.wrapping_mul(4)),
            bits: bits.wrapping_add(2),
            finer: warp.finer,
        };
        Some(Self { light, colour, is_quarter, most })
    }

    /// How far the samples of a macroblock go on average: what motions beside it are told as differences to.
    pub(crate) fn mean(&self, x: usize, y: usize) -> [i16; 2] {
        let way = self.light.at(x.saturating_mul(16), y.saturating_mul(16));
        let one = 1i64.wrapping_shl(way.finer);
        let finer = way.finer.wrapping_sub(1).wrapping_sub(self.is_quarter.into());
        let start = [x, y].map(|own| i64::try_from(own).unwrap_or(0).wrapping_mul(16));
        let mut out = [0; 2];
        let all = out.iter_mut().zip(way.first).zip(way.across).zip(way.down).zip(start);
        for (((((out, first), across), down), start), is_down) in all.zip([false, true]) {
            let mut sum = 0i64;
            for j in 0..16i64 {
                for i in 0..16i64 {
                    let own = first.wrapping_add(across.wrapping_mul(i));
                    let own = own.wrapping_add(down.wrapping_mul(j)).wrapping_shr(way.bits);
                    let still = start.wrapping_add(if is_down { j } else { i });
                    sum = sum.wrapping_add(own).wrapping_sub(still.wrapping_mul(one));
                }
            }
            // Of 256 samples, in halves or quarters.
            let own = nearest_of(sum, finer.wrapping_add(8), self.is_quarter && way.finer == 1);
            let own = own.max(self.most.wrapping_neg()).min(self.most.wrapping_sub(1));
            *out = i16::try_from(own).unwrap_or(0);
        }
        out
    }
}

/// Divided by a power of two; or, where halves are to be quarters, by half as much.
fn nearest_of(sum: i64, bits: u32, is_finer: bool) -> i64 {
    if is_finer { nearest(sum.wrapping_mul(2), 256) } else { nearest(sum, 1i64.wrapping_shl(bits)) }
}

/// Where in a plane a macroblock's samples go, and which.
#[derive(Clone, Copy, Debug)]
struct Goal {
    plane: usize,
    /// How far from the corner of the macroblock.
    x: usize,
    y: usize,
    /// How many lines, and whether they are every other one.
    lines: usize,
    by_field: bool,
}

impl Reader<'_, '_> {
    /// Makes a macroblock of other pictures. Where one is not there it stays grey.
    pub(crate) fn predict(&mut self, at: usize, moves: &Moves) {
        let mut put = if self.task.head.rounds_down { Put::Less } else { Put::Plain };
        for dir in [0, 1] {
            if moves.has.get(dir) != Some(&true) {
                continue;
            }
            let other = if dir == 0 { self.task.past } else { self.task.next };
            let Some(other) = other else {
                self.lacks = true;
                continue;
            };
            let frame = other.frame;
            let view = |plane: usize, field: Option<usize>| frame.view(plane, field);
            if moves.is_warped {
                self.warp(at, &view);
            } else {
                self.take(at, (moves, dir), &view, put);
            }
            put = Put::Mix;
        }
    }

    fn warp<'v>(&mut self, at: usize, view: &impl Fn(usize, Option<usize>) -> Option<View<'v>>) {
        let Some(shift) = self.task.shift else { return };
        let (x, y) = place_of(at, self.frame.shape.across);
        let is_less = self.task.head.rounds_down;
        for plane in 0..3 {
            let Some(from) = view(plane, None) else { return };
            let (to, step) = self.frame.at(plane, at, 0);
            if plane == 0 {
                let way = shift.light.at(x.saturating_mul(16), y.saturating_mul(16));
                warped::<16>(from, way, to, step, is_less);
            } else {
                let way = shift.colour.at(x.saturating_mul(8), y.saturating_mul(8));
                warped::<8>(from, way, to, step, is_less);
            }
        }
    }

    fn take<'v>(
        &mut self,
        at: usize,
        (moves, dir): (&Moves, usize),
        view: &impl Fn(usize, Option<usize>) -> Option<View<'v>>,
        put: Put,
    ) {
        let is_quarter = self.task.film.is_quarter;
        let vectors = moves.vectors.get(dir).copied().unwrap_or_default();
        let half = |own: i32| if is_quarter { own.wrapping_div(2) } else { own };
        match moves.what {
            What::Fields => {
                let refs = moves.refs.get(dir).copied().unwrap_or_default();
                for (([x, y], is_lower), line) in vectors.into_iter().zip(refs).zip([0, 1]) {
                    let field = Some(usize::from(is_lower));
                    let goal = Goal { plane: 0, x: 0, y: line, lines: 8, by_field: true };
                    if is_quarter {
                        for x_at in [0, 8] {
                            self.one::<8>(
                                at,
                                Goal { x: x_at, ..goal },
                                view(0, field),
                                [x, y],
                                put,
                            );
                        }
                    } else {
                        self.one::<16>(at, goal, view(0, field), [x, y], put);
                    }
                    // (Down, less than half a sample is cut off.)
                    let down = if is_quarter { y.wrapping_shr(1) } else { y };
                    let vector = [halve(half(x)), halve(down)];
                    for plane in [1, 2] {
                        let goal = Goal { plane, lines: 4, ..goal };
                        self.one::<8>(at, goal, view(plane, field), vector, put);
                    }
                }
            }
            What::Four => {
                let mut sum = [0i32; 2];
                for (vector, (x, y)) in vectors.into_iter().zip([(0, 0), (8, 0), (0, 8), (8, 8)]) {
                    let goal = Goal { plane: 0, x, y, lines: 8, by_field: false };
                    self.one::<8>(at, goal, view(0, None), vector, put);
                    for (sum, own) in sum.iter_mut().zip(vector) {
                        *sum = sum.wrapping_add(half(own));
                    }
                }
                // To halves of a sample of colour: of sixteenths 3 to 13 are a half (table 7-7).
                let vector = sum.map(|own| {
                    let part = match own & 15 {
                        0..=2 => 0,
                        3..=13 => 1,
                        _ => 2,
                    };
                    (own.wrapping_shr(4)).wrapping_mul(2).wrapping_add(part)
                });
                self.colour(at, view, vector, put);
            }
            What::Moved | What::Still | What::Intra => {
                let [vector, ..] = vectors;
                let goal = Goal { plane: 0, x: 0, y: 0, lines: 16, by_field: false };
                self.one::<16>(at, goal, view(0, None), vector, put);
                self.colour(at, view, vector.map(|own| halve(half(own))), put);
            }
        }
    }

    fn colour<'v>(
        &mut self,
        at: usize,
        view: &impl Fn(usize, Option<usize>) -> Option<View<'v>>,
        vector: [i32; 2],
        put: Put,
    ) {
        for plane in [1, 2] {
            let goal = Goal { plane, x: 0, y: 0, lines: 8, by_field: false };
            self.one::<8>(at, goal, view(plane, None), vector, put);
        }
    }

    /// One block of a plane.
    #[inline]
    fn one<const W: usize>(
        &mut self,
        at: usize,
        goal: Goal,
        from: Option<View<'_>>,
        [x, y]: [i32; 2],
        put: Put,
    ) {
        let Some(from) = from else { return };
        let (column, row) = place_of(at, self.frame.shape.across);
        let size = Shape::block(goal.plane);
        let left = column.saturating_mul(size).saturating_add(goal.x);
        let (to, step) = self.frame.at(goal.plane, at, 0);
        let start = goal.y.saturating_mul(step).saturating_add(goal.x);
        let to = to.get_mut(start..).unwrap_or_default();
        // (Among the lines of one field a macroblock begins half as far down.)
        let (top, step) = if goal.by_field {
            (row.saturating_mul(size).wrapping_div(2), step.saturating_mul(2))
        } else {
            (row.saturating_mul(size).saturating_add(goal.y), step)
        };
        let start = |own: usize, bits: u32| i32::try_from(own).unwrap_or(0).wrapping_shl(bits);
        if goal.plane == 0 && self.task.film.is_quarter {
            let x = start(left, 2).wrapping_add(x);
            let y = start(top, 2).wrapping_add(y);
            quarters::<W>(from, Place { x, y, lines: goal.lines }, to, step, put);
        } else {
            let x = start(left, 1).wrapping_add(x);
            let y = start(top, 1).wrapping_add(y);
            halves::<W>(from, Place { x, y, lines: goal.lines }, to, step, put);
        }
    }
}
