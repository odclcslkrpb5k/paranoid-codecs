//! Where blocks are that others are made of (§8.5.3.2).

use crate::cabac::{self, Cabac};
use crate::frame::Olds;
use crate::grid::{Kind, Map};
use crate::run::Other;
use crate::slice::{Between, MOST};
use crate::{at, size};

/// How far a block is from where it is taken from, in quarters of a sample.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Vector {
    pub(crate) x: i16,
    pub(crate) y: i16,
}

/// What a block is made of: for each list how far away, and which of its pictures; of a list that is not used nothing, and no distance.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Motion {
    pub(crate) vectors: [Vector; 2],
    pub(crate) which: [Option<u8>; 2],
}

/// A vector that pictures to come may use: with how much later its own picture was than the one it leads to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Old {
    pub(crate) by: Vector,
    pub(crate) later: i32,
    pub(crate) is_long: bool,
}

/// What a slice is made of.
pub(crate) struct Made<'a> {
    pub(crate) own: &'a Between,
    pub(crate) lists: [[Other; MOST]; 2],
    /// What is known of the picture that vectors are taken from, if there is one.
    pub(crate) old: Option<&'a Olds>,
    /// When its picture is shown.
    pub(crate) order: i32,
    pub(crate) size: (u32, u32),
}

impl Made<'_> {
    pub(crate) fn other(&self, list: usize, which: u8) -> Other {
        self.lists.get(list).map_or(Other::default(), |own| at(own, which.into()))
    }

    /// None of its pictures is shown after its own (`NoBackwardPredFlag`).
    fn is_forward(&self) -> bool {
        let lists = self.lists.iter().zip(self.own.counts).take(self.own.lists);
        lists.flat_map(|(own, count)| own.iter().take(count)).all(|own| own.order <= self.order)
    }
}

/// How blocks are parted (`PartMode`, Table 7-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Parts {
    One,
    /// One above the other: the first has so many quarters.
    Rows(u8),
    /// Side by side.
    Columns(u8),
    Four,
}

/// A place, and how wide and high what is there is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Area {
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) wide: u32,
    pub(crate) high: u32,
}

impl Parts {
    /// The part of a square that has this number.
    pub(crate) fn area(self, (x, y): (u32, u32), side: u32, number: usize) -> Option<Area> {
        let first = |quarters: u8| (side / 4).wrapping_mul(quarters.into());
        let whole = Area { x, y, wide: side, high: side };
        match (self, number) {
            (Self::One, 0) => Some(whole),
            (Self::Rows(own), 0) => Some(Area { high: first(own), ..whole }),
            (Self::Columns(own), 0) => Some(Area { wide: first(own), ..whole }),
            (Self::Rows(own), 1) => {
                let above = first(own);
                Some(Area { y: y.wrapping_add(above), high: side.wrapping_sub(above), ..whole })
            }
            (Self::Columns(own), 1) => {
                let left = first(own);
                Some(Area { x: x.wrapping_add(left), wide: side.wrapping_sub(left), ..whole })
            }
            (Self::Four, 0..4) => {
                let half = side / 2;
                let more = |yes: bool| if yes { half } else { 0 };
                let (x, y) =
                    (x.wrapping_add(more(number & 1 == 1)), y.wrapping_add(more(number & 2 == 2)));
                Some(Area { x, y, wide: half, high: half })
            }
            _ => None,
        }
    }
}

/// A part of a block, and what is round it.
#[derive(Clone, Copy)]
pub(crate) struct Around<'a> {
    pub(crate) map: &'a Map,
    pub(crate) made: &'a Made<'a>,
    /// The block's first sample, and its side.
    pub(crate) block: (u32, u32, u32),
    pub(crate) parts: Parts,
    pub(crate) number: usize,
    pub(crate) area: Area,
}

/// Which two of the vectors found are put together, in this order (Table 8-7).
const PAIRS: [(usize, usize); 12] = [
    (0, 1),
    (1, 0),
    (0, 2),
    (2, 0),
    (1, 2),
    (2, 1),
    (0, 3),
    (3, 0),
    (1, 3),
    (3, 1),
    (2, 3),
    (3, 2),
];

/// Two places at the left of a part, and three above it.
type Places = ([(u32, u32); 2], [(u32, u32); 3]);

/// The most vectors a block may choose from.
const MOST_CHOICES: usize = 5;

impl Around<'_> {
    /// The motion of what is at a place, if it is there and made of other pictures (§6.4.2).
    fn near(&self, (x, y): (u32, u32)) -> Option<Motion> {
        let (left, above, side) = self.block;
        let inside = x.wrapping_sub(left) < side && y.wrapping_sub(above) < side;
        let is_there = if inside {
            // (Of four parts the third is not there for the second.)
            !(self.parts == Parts::Four
                && self.number == 1
                && y >= self.area.y.wrapping_add(self.area.high)
                && x < self.area.x)
        } else {
            self.map.is_there((self.area.x, self.area.y), (x, y))
        };
        (is_there && self.map.cell(x, y).kind != Kind::Own).then(|| self.map.motion(x, y))
    }

    /// The five places round it: at the left below it and at its end, then above it past its end, at its end, and before it.
    fn places(&self) -> Places {
        let Area { x, y, wide, high } = self.area;
        let (left, above) = (x.wrapping_sub(1), y.wrapping_sub(1));
        let (right, below) = (x.wrapping_add(wide), y.wrapping_add(high));
        (
            [(left, below), (left, below.wrapping_sub(1))],
            [(right, above), (right.wrapping_sub(1), above), (left, above)],
        )
    }

    /// Those round it that it may be like (§8.5.3.2.3), in the order in which they are listed.
    fn round(&self) -> ([Motion; MOST_CHOICES], usize) {
        let apart = self.made.own.apart;
        let ([a0, a1], [b0, b1, b2]) = self.places();
        let square = |(x, y): (u32, u32)| (x.wrapping_shr(apart), y.wrapping_shr(apart));
        let own = square((self.area.x, self.area.y));
        let near = |place| if square(place) == own { None } else { self.near(place) };
        let second = self.number == 1;
        // (The second of two would be as the first is: then they would not be two.)
        let left = if second && matches!(self.parts, Parts::Columns(_)) { None } else { near(a1) };
        let above = if second && matches!(self.parts, Parts::Rows(_)) { None } else { near(b1) };
        let unlike = |own: Option<Motion>, other: Option<Motion>| own.filter(|_| own != other);
        let first = [left, unlike(above, left), unlike(near(b0), above), unlike(near(a0), left)];
        let mut all = [Motion::default(); MOST_CHOICES];
        let mut count = 0usize;
        let mut push = |own: Option<Motion>| {
            if let Some((own, slot)) = own.zip(all.get_mut(count)) {
                *slot = own;
                count = count.wrapping_add(1);
            }
        };
        first.into_iter().for_each(&mut push);
        if first.iter().any(Option::is_none) {
            push(unlike(unlike(near(b2), left), above));
        }
        (all, count)
    }

    /// What it is made of if it is like another: `which` of the list of these (§8.5.3.2.2).
    pub(crate) fn merged(self, which: usize) -> Motion {
        let wanted = (self.area.wide, self.area.high);
        let mut own = self;
        if self.made.own.apart > 2 && self.block.2 == 8 {
            // (All parts of so small a block have the same list.)
            let (x, y, side) = self.block;
            own.area = Area { x, y, wide: side, high: side };
            (own.parts, own.number) = (Parts::One, 0);
        }
        let mut motion = own.listed(which);
        if wanted.0.wrapping_add(wanted.1) == 12 && motion.which[0].is_some() {
            // (The smallest parts are made of one picture only.)
            (motion.vectors[1], motion.which[1]) = (Vector::default(), None);
        }
        motion
    }

    fn listed(&self, which: usize) -> Motion {
        let made = self.made;
        let most = size(made.own.choices);
        let two = made.own.lists == 2;
        let (mut all, mut count) = self.round();
        if which < count {
            return at(&all, which);
        }
        if count < most {
            let mut own = Motion::default();
            for list in 0..made.own.lists {
                if let Some(by) = self.old(list, 0)
                    && let (Some(slot), Some(which)) =
                        (own.vectors.get_mut(list), own.which.get_mut(list))
                {
                    (*slot, *which) = (by, Some(0));
                }
            }
            if own.which != [None; 2]
                && let Some(slot) = all.get_mut(count)
            {
                *slot = own;
                count = count.wrapping_add(1);
            }
        }
        // Of two that are there, the first list's of one and the second's of the other (§8.5.3.2.4).
        let there = count;
        let pairs = if two && there > 1 { there.wrapping_mul(there.wrapping_sub(1)) } else { 0 };
        for &(first, second) in PAIRS.iter().take(pairs) {
            if which < count || count >= most {
                break;
            }
            let (first, second) = (at(&all, first), at(&all, second));
            let (Some(a), Some(b)) = (first.which[0], second.which[1]) else { continue };
            let is_same = made.other(0, a).order == made.other(1, b).order
                && first.vectors[0] == second.vectors[1];
            if let Some(slot) = all.get_mut(count).filter(|_| !is_same) {
                *slot = Motion {
                    vectors: [first.vectors[0], second.vectors[1]],
                    which: [Some(a), Some(b)],
                };
                count = count.wrapping_add(1);
            }
        }
        if which < count {
            return at(&all, which);
        }
        // From the same place, of one picture after the other (§8.5.3.2.5).
        let own = u8::try_from(which.wrapping_sub(count)).unwrap_or(0);
        let counts = made.own.counts;
        let pictures = if two { counts[0].min(counts[1]) } else { counts[0] };
        let own = if usize::from(own) < pictures { own } else { 0 };
        Motion { vectors: [Vector::default(); 2], which: [Some(own), two.then_some(own)] }
    }

    /// The vector of another picture at this place (§8.5.3.2.8).
    fn old(&self, list: usize, which: u8) -> Option<Vector> {
        let frame = self.made.old?;
        let Area { x, y, wide, high } = self.area;
        let (right, below) = (x.wrapping_add(wide), y.wrapping_add(high));
        let side = self.map.grid.side;
        let is_in = y.wrapping_shr(side) == below.wrapping_shr(side)
            && right < self.made.size.0
            && below < self.made.size.1;
        let first = if is_in { self.old_at(frame, (right, below), (list, which)) } else { None };
        first.or_else(|| {
            let middle = (x.wrapping_add(wide / 2), y.wrapping_add(high / 2));
            self.old_at(frame, middle, (list, which))
        })
    }

    /// §8.5.3.2.9.
    fn old_at(
        &self,
        frame: &Olds,
        place: (u32, u32),
        (list, which): (usize, u8),
    ) -> Option<Vector> {
        let own = match frame.of(place) {
            [None, None] => return None,
            [Some(own), None] | [None, Some(own)] => own,
            both => {
                let from = self.made.own.old.map_or(0, |own| own.0);
                // (The list is that which the picture is not in: `collocated_from_l0_flag` is 1 for the first.)
                let list = if self.made.is_forward() { list } else { usize::from(from == 0) };
                at(&both, list)?
            }
        };
        let other = self.made.other(list, which);
        if other.is_long != own.is_long {
            return None;
        }
        let later = self.made.order.wrapping_sub(other.order);
        Some(if other.is_long || own.later == later {
            own.by
        } else {
            own.by.scaled(own.later, later)
        })
    }

    /// The vector that one is told as a difference from (§8.5.3.2.6): the first or the second of two.
    fn guess(&self, (list, which): (usize, u8), second: bool) -> Vector {
        let (left, above) = self.places();
        let left = left.map(|own| self.near(own));
        let above = above.map(|own| self.near(own));
        let target = self.made.other(list, which);
        // Of the pictures of one block the one that is wanted; or else another, whose vector is made as much longer.
        let lists = [list, list ^ 1];
        let same = |own: &Motion| {
            lists.into_iter().find_map(|list| {
                let other = self.made.other(list, at(&own.which, list)?);
                (other.order == target.order).then(|| at(&own.vectors, list))
            })
        };
        let scaled = |own: &Motion| {
            lists.into_iter().find_map(|list| {
                let other = self.made.other(list, at(&own.which, list)?);
                if other.is_long != target.is_long {
                    return None;
                }
                let by = at(&own.vectors, list);
                if other.is_long || other.order == target.order {
                    return Some(by);
                }
                let from = self.made.order.wrapping_sub(other.order);
                Some(by.scaled(from, self.made.order.wrapping_sub(target.order)))
            })
        };
        let some_left = left.iter().any(Option::is_some);
        let mut a = left.iter().flatten().find_map(same);
        a = a.or_else(|| left.iter().flatten().find_map(scaled));
        let mut b = above.iter().flatten().find_map(same);
        if !some_left {
            a = b;
            b = above.iter().flatten().find_map(scaled);
        }
        let b = b.filter(|_| a != b);
        let mut all = a.into_iter().chain(b);
        let (first, next) = (all.next(), all.next());
        let own = match (first, next, second) {
            (Some(own), _, false) | (_, Some(own), true) => Some(own),
            (None, _, false) | (Some(_), None, true) => self.old(list, which),
            // (The second is nothing: there is only the one of the other picture.)
            (None, None, true) => None,
        };
        own.unwrap_or_default()
    }

    /// Reads what a part is made of that is like no other (§7.3.8.6); `depth`: how often the square was split that it is in.
    pub(crate) fn read(self, cabac: &mut Cabac<'_>, depth: u8) -> Option<Motion> {
        let own = self.made.own;
        let mut lists = [true, false];
        if own.lists == 2 {
            let small = self.area.wide.wrapping_add(self.area.high) == 12;
            lists = if !small && cabac.yes(cabac::LISTS.wrapping_add(usize::from(depth.min(3)))) {
                [true; 2]
            } else if cabac.yes(cabac::LISTS.wrapping_add(4)) {
                [false, true]
            } else {
                lists
            };
        }
        let mut motion = Motion::default();
        for list in (0..2usize).filter(|list| at(&lists, *list)) {
            let which = picture(cabac, at(&own.counts, list));
            let is_told = !(list == 1 && own.no_second && lists[0]);
            let by = if is_told { difference(cabac)? } else { Vector::default() };
            let second = cabac.yes(cabac::SECOND_GUESS);
            let from = self.guess((list, which), second);
            let by = Vector { x: from.x.wrapping_add(by.x), y: from.y.wrapping_add(by.y) };
            if let (Some(slot), Some(own)) =
                (motion.vectors.get_mut(list), motion.which.get_mut(list))
            {
                (*slot, *own) = (by, Some(which));
            }
        }
        Some(motion)
    }
}

/// Which of so many others a part is like (`merge_idx`).
pub(crate) fn choice(cabac: &mut Cabac<'_>, choices: u32) -> usize {
    let most = size(choices).saturating_sub(1);
    if most == 0 || !cabac.yes(cabac::MERGED_WHICH) {
        return 0;
    }
    let mut which = 1usize;
    while which < most && cabac.bit() {
        which = which.wrapping_add(1);
    }
    which
}

/// Which of so many pictures.
fn picture(cabac: &mut Cabac<'_>, count: usize) -> u8 {
    let mut which = 0usize;
    while which.wrapping_add(1) < count
        && if which < 2 { cabac.yes(cabac::WHICH.wrapping_add(which)) } else { cabac.bit() }
    {
        which = which.wrapping_add(1);
    }
    u8::try_from(which).unwrap_or(0)
}

/// How a vector differs from what it was likely to be (§7.3.8.9); or nothing, if it is so far that no stream has it.
fn difference(cabac: &mut Cabac<'_>) -> Option<Vector> {
    let some = [cabac.yes(cabac::FAR), cabac.yes(cabac::FAR)];
    let mut one = |some: bool| some && cabac.yes(cabac::FAR.wrapping_add(1));
    let more = [one(some[0]), one(some[1])];
    let mut own = [0i16; 2];
    for (slot, (some, more)) in own.iter_mut().zip(some.into_iter().zip(more)) {
        if !some {
            continue;
        }
        let mut much = 1u32;
        if more {
            // (§9.3.3.3, from one bit on: as many as there are ones.)
            let mut bits = 1u32;
            much = 2;
            while cabac.bit() {
                much = much.wrapping_add(1u32.wrapping_shl(bits));
                bits = bits.wrapping_add(1);
                if bits > 16 {
                    return None;
                }
            }
            much = much.wrapping_add(cabac.bits(bits));
        }
        let much = much.cast_signed();
        let much = if cabac.bit() { much.wrapping_neg() } else { much };
        *slot = i16::try_from(much).ok()?;
    }
    Some(Vector { x: own[0], y: own[1] })
}

impl Vector {
    /// As it would be to a picture so much earlier, being to one so much earlier (8-179 to 8-183).
    fn scaled(self, from: i32, to: i32) -> Self {
        let near = |own: i32| own.clamp(-128, 127);
        let (from, to) = (near(from), near(to));
        let half = 16_384i32.wrapping_add(from.wrapping_abs().wrapping_shr(1));
        let Some(part) = half.checked_div(from) else { return self };
        let by = to.wrapping_mul(part).wrapping_add(32).wrapping_shr(6).clamp(-4096, 4095);
        let one = |own: i16| {
            let own = by.wrapping_mul(own.into());
            let much = own.wrapping_abs().wrapping_add(127).wrapping_shr(8);
            let own = if own < 0 { much.wrapping_neg() } else { much };
            i16::try_from(own.clamp(-32_768, 32_767)).unwrap_or(0)
        };
        Self { x: one(self.x), y: one(self.y) }
    }
}

/// How strong an edge is between two blocks made of others (§8.7.2.4): whether they are of other pictures, or from a whole sample apart. The
/// pictures of each are said by when they are shown.
pub(crate) fn is_edge((a, a_of): (Motion, [i32; 2]), (b, b_of): (Motion, [i32; 2])) -> bool {
    let far = |a: Vector, b: Vector| a.x.abs_diff(b.x) >= 4 || a.y.abs_diff(b.y) >= 4;
    match (a.which, b.which) {
        ([Some(_), Some(_)], [Some(_), Some(_)]) => {
            let ([a0, a1], [b0, b1]) = (a.vectors, b.vectors);
            let straight = far(a0, b0) || far(a1, b1);
            let crossed = far(a0, b1) || far(a1, b0);
            let same = a_of == b_of;
            let turned = a_of == [b_of[1], b_of[0]];
            match (same, turned) {
                (true, true) => straight && crossed,
                (true, false) => straight,
                (false, true) => crossed,
                (false, false) => true,
            }
        }
        ([Some(_), Some(_)], _) | (_, [Some(_), Some(_)]) => true,
        _ => {
            let one = |own: Motion, of: [i32; 2]| {
                let list = usize::from(own.which[0].is_none());
                (at(&own.vectors, list), at(&of, list))
            };
            let ((a, a_of), (b, b_of)) = (one(a, a_of), one(b, b_of));
            a_of != b_of || far(a, b)
        }
    }
}
