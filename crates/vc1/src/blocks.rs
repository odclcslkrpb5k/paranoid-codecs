//! Macroblocks out of the data of a picture, or of a slice of one (§8.1 to §8.5).

use crate::bits::Bits;
use crate::fields::pick;
use crate::frame::{Frame, Shape};
use crate::header::{Change, Head, Kind, Lines, Profile, Scale, Sequence, Smooth, Told};
use crate::lines::{SCAN_4X4_LINES, SCAN_4X8_LINES, SCAN_8X4_LINES, SCAN_8X8_LINES};
use crate::mixed::{Form, edges};
use crate::motion::{Light, Place, Put, View, fine, low, plain, within};
use crate::tables::{
    CUTS, CUTS_ONE, FIRST_ESCAPE, FIRSTS, MOTIONS, PATTERNS, PATTERNS_ALONE, QUARTERS, SCAN_4X4,
    SCAN_4X8, SCAN_4X8_ADVANCED, SCAN_8X4, SCAN_8X4_ADVANCED, SCAN_8X8, SCAN_ACROSS, SCAN_ALONE,
    SCAN_DOWN, SETS, Set, Step,
};
use crate::turn::{Block, Cut, filter, flat, smooth, worth};
use crate::{Error, many};
use std::sync::atomic::{AtomicBool, Ordering};

/// How the other picture is seen: its brightness and its colours.
pub(crate) type Lights = [Light; 2];

/// Another picture, or one field of it, and how its even lines are seen and its odd ones.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Sight<'a> {
    pub(crate) frame: &'a Frame,
    pub(crate) field: Option<bool>,
    pub(crate) lights: [Option<&'a Lights>; 2],
}

/// Which picture something is made of: the one after, or the one before; the field of it with the other lines; and whether it is the
/// mean of that and of what is there.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Source {
    pub(crate) is_next: bool,
    pub(crate) is_other: bool,
    pub(crate) mix: bool,
}

/// What is the same for all of a picture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Task<'a> {
    pub(crate) film: &'a Sequence,
    pub(crate) told: &'a Told,
    pub(crate) head: &'a Head,
    /// The one after it, for the motions that it has.
    pub(crate) next: Option<&'a Frame>,
    /// What it is made of: of the picture before and of the one after, all; or, for one that is a field, the field that has the same
    /// lines, and the one that has the others.
    pub(crate) sees: [[Option<Sight<'a>>; 2]; 2],
    /// It is a field: the one with the lower lines, and the second of its frame.
    pub(crate) is_bottom: bool,
    pub(crate) is_later: bool,
    /// How many frames lie between it and each of the two others.
    pub(crate) distances: [u8; 2],
    pub(crate) stop: &'a AtomicBool,
}

/// What others need to know of a macroblock.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Own {
    /// Those of its four blocks; or in a picture between two others that to the one before, and that to the one after: in one of two
    /// fields two of each.
    pub(crate) motions: [[i16; 2]; 4],
    /// Those to the one after, of a field between two others, and which of each are to the field with the other lines: the first the
    /// lowest bit, and the fifth and the sixth those of colours.
    pub(crate) seconds: [[i16; 2]; 4],
    pub(crate) others: [u8; 2],
    pub(crate) form: Form,
    /// The lines of its first field are in its first two blocks, those of the second in the next.
    pub(crate) by_lines: bool,
    pub(crate) colour: [i16; 2],
    pub(crate) has_four: bool,
    /// Which of its six blocks are made of nothing else, the first the lowest bit; and which had numbers.
    pub(crate) alone: u8,
    pub(crate) coded: u8,
    pub(crate) is_smooth: bool,
    pub(crate) scale: Factor,
    pub(crate) cuts: [Cut; 6],
    /// Which quarters of each block have numbers: the first the highest of 4 bits.
    pub(crate) quarters: [u8; 6],
}

pub(crate) fn bit(block: usize) -> u8 {
    1u8.wrapping_shl(u32::try_from(block).unwrap_or(0))
}

/// What is needed of a block that is made of nothing else for those after it: its numbers before they are multiplied.
#[derive(Clone, Copy, Debug, Default)]
struct Side {
    row: [i16; 8],
    column: [i16; 8],
}

/// What becomes of the macroblocks of a picture, whichever slice they are in.
#[derive(Debug)]
pub(crate) struct State {
    pub(crate) shape: Shape,
    owns: Vec<Own>,
    pub(crate) done: Vec<bool>,
    /// Rows that slices begin with.
    starts: Vec<bool>,
    /// Those of the last row and of the one before.
    sides: [Vec<[Side; 6]>; 2],
    /// Blocks that are still to be made smooth, of the same rows: if there are any at all.
    kept: [Vec<[Block; 6]>; 2],
    /// Something is made of a picture that is not there.
    pub(crate) lacks: bool,
    /// The last row whose blocks are not in the picture yet.
    waits: Option<usize>,
}

/// Which block is above each, at its left, and between the two: whether it is of the macroblock at the left, and of the one above.
const ABOVE: [(bool, bool, usize); 6] = [
    (false, true, 2),
    (false, true, 3),
    (false, false, 0),
    (false, false, 1),
    (false, true, 4),
    (false, true, 5),
];
const LEFT: [(bool, bool, usize); 6] = [
    (true, false, 1),
    (false, false, 0),
    (true, false, 3),
    (false, false, 2),
    (true, false, 4),
    (true, false, 5),
];
const CORNER: [(bool, bool, usize); 6] = [
    (true, true, 3),
    (false, true, 2),
    (true, false, 1),
    (false, false, 0),
    (true, true, 4),
    (true, true, 5),
];

pub(crate) type At = (usize, usize);

impl State {
    pub(crate) fn new(task: &Task<'_>, shape: Shape) -> Result<Self, Error> {
        let all = shape.across.saturating_mul(shape.down);
        let is_smooth = task.head.smooth != Smooth::None;
        let kept = || many(if is_smooth { shape.across } else { 0 }, [[[0; 8]; 8]; 6]);
        let sides = || many(shape.across, [Side::default(); 6]);
        Ok(Self {
            shape,
            owns: many(all, Own::default())?,
            done: many(all, false)?,
            starts: many(shape.down, false)?,
            sides: [sides()?, sides()?],
            kept: [kept()?, kept()?],
            waits: None,
            lacks: false,
        })
    }

    fn index(&self, (x, y): At) -> usize {
        y.saturating_mul(self.shape.across).saturating_add(x)
    }

    /// Whether a slice begins with a row.
    pub(crate) fn is_start(&self, y: usize) -> bool {
        self.starts.get(y) == Some(&true)
    }
    /// The motion of each macroblock of a field, and whether it is to the field with the other lines.
    pub(crate) fn fields(&self) -> Result<Vec<([i16; 2], bool)>, Error> {
        let mut all = many(self.owns.len(), ([0i16; 2], false))?;
        for (to, own) in all.iter_mut().zip(&self.owns) {
            if own.alone == 0 {
                *to = pick(&own.motions, own.others[0]);
            }
        }
        Ok(all)
    }

    /// The motions of each macroblock that count for its upper half and its lower, or for its fields (figure 149).
    pub(crate) fn pairs(&self) -> Result<Vec<[[i16; 2]; 2]>, Error> {
        let mut all = many(self.owns.len(), [[0i16; 2]; 2])?;
        for (to, own) in all.iter_mut().zip(&self.owns) {
            let [first, _, second, _] = own.motions;
            if own.alone == 0 {
                *to = [first, second];
            }
        }
        Ok(all)
    }
    #[inline]
    pub(crate) fn own(&self, at: At) -> Own {
        self.owns.get(self.index(at)).copied().unwrap_or_default()
    }

    /// Makes the blocks of a row smooth where they meet each other, and those of the row above it if that is of the same slice; which
    /// is then done.
    fn smooth(&mut self, y: usize, some: bool, frame: &mut Frame) {
        let is_mixed = frame.by_lines;
        let is_even = y & 1 == 0;
        let above_at = y.checked_sub(1).filter(|_| self.starts.get(y) == Some(&false));
        let above_at = above_at.filter(|own| self.waits == Some(*own));
        if above_at.is_none() {
            self.give(frame);
        }
        let row = y.saturating_mul(self.shape.across);
        let owns = self.owns.get(row..).unwrap_or_default();
        let [even, odd] = &mut self.kept;
        let (kept, above) = if is_even { (even, odd) } else { (odd, even) };
        // Columns first.
        let mut last: Option<(&mut [Block; 6], Own)> = None;
        for (blocks, own) in kept.iter_mut().zip(owns) {
            let has = |own: &Own, block: usize| own.alone & bit(block) != 0;
            if let Some((left, before)) = &mut last
                && (!some || (before.is_smooth && own.is_smooth))
            {
                let is_apart = before.by_lines != own.by_lines;
                if is_apart && has(before, 1) && has(own, 0) {
                    crossed(left, blocks, before.by_lines);
                }
                for (to, from) in [(0usize, 1usize), (2, 3), (4, 4), (5, 5)] {
                    if has(before, from)
                        && has(own, to)
                        && !(is_apart && to < 4)
                        && let (Some(a), Some(b)) = (left.get_mut(from), blocks.get_mut(to))
                    {
                        columns(a, b, own.turn(to));
                    }
                }
            }
            if !some || own.is_smooth {
                let [first, second, third, fourth, ..] = blocks;
                for (left, right, at) in [(first, second, 0), (third, fourth, 2)] {
                    if has(own, at) && has(own, at.wrapping_add(1)) {
                        columns(left, right, own.turn(at));
                    }
                }
            }
            last = Some((blocks, *own));
        }
        if is_mixed {
            self.give(frame);
            self.waits = Some(y);
            return;
        }
        let before = above_at.map(|y| y.saturating_mul(self.shape.across));
        let befores = before.and_then(|own| self.owns.get(own..)).unwrap_or_default();
        let mut above = above.iter_mut().zip(befores);
        for (blocks, own) in kept.iter_mut().zip(owns) {
            let has = |own: &Own, block: usize| own.alone & bit(block) != 0;
            if let Some((above, before)) = above.next()
                && (!some || (before.is_smooth && own.is_smooth))
            {
                for (to, from) in [(0usize, 2usize), (1, 3), (4, 4), (5, 5)] {
                    if has(before, from)
                        && has(own, to)
                        && let (Some(a), Some(b)) = (above.get_mut(from), blocks.get_mut(to))
                    {
                        rows(a, b);
                    }
                }
            }
            if !some || own.is_smooth {
                let [first, second, third, fourth, ..] = blocks;
                for (upper, lower, at) in [(first, third, 0), (second, fourth, 1)] {
                    if has(own, at) && has(own, at.wrapping_add(2)) {
                        rows(upper, lower);
                    }
                }
            }
        }
        self.give(frame);
        self.waits = Some(y);
    }

    /// Puts the blocks into the picture that waited to be made smooth.
    fn give(&mut self, frame: &mut Frame) {
        let Some(y) = self.waits.take() else { return };
        let [even, odd] = &self.kept;
        let kept = if y & 1 == 0 { even } else { odd };
        let row = y.saturating_mul(self.shape.across);
        let owns = self.owns.get(row..).unwrap_or_default();
        for ((blocks, own), x) in kept.iter().zip(owns).zip(0..usize::MAX) {
            for (block, i) in blocks.iter().zip(0..usize::MAX) {
                if own.alone & bit(i) != 0 {
                    put(block, 128, frame.block_by(i, (x, y), own.by_lines));
                }
            }
        }
    }

    /// Puts what is left into the picture, and makes the steps smaller between blocks if the film has it so.
    pub(crate) fn finish(&mut self, task: &Task<'_>, frame: &mut Frame) {
        self.give(frame);
        if !task.film.has_filter {
            return;
        }
        let scale = i32::from(task.told.scale.own);
        if task.told.lines == Lines::Mixed {
            edges(self, frame, scale);
            return;
        }
        let is_main = task.film.profile == Profile::Main && crate::is_strict();
        let by_block = task.told.kind == Kind::Past;
        let has_inside =
            by_block || (task.told.kind == Kind::Both && task.told.lines == Lines::Fields);
        let edges = Edges { state: self, by_block, has_inside, is_main };
        for plane in 0..3 {
            let (step, _) = self.shape.plane(plane);
            let Some(data) = frame.planes.get_mut(plane) else { return };
            edges.plane(plane, (data, step), scale);
        }
    }

    /// The motion of each macroblock, for a picture that is between this one and the one before (§8.4.5.4).
    pub(crate) fn motions(&self, profile: Profile, shape: Shape) -> Result<Vec<[i16; 2]>, Error> {
        let mut all = many(self.owns.len(), [0i16; 2])?;
        let rows = all.chunks_mut(shape.across.max(1)).zip(0..i32::MAX);
        let mut owns = self.owns.iter();
        for (row, y) in rows {
            for ((to, own), x) in row.iter_mut().zip(owns.by_ref()).zip(0..i32::MAX) {
                let Some(motion) = middle(&own.motions, own.alone) else { continue };
                *to = motion;
                if profile == Profile::Advanced || !crate::is_strict() {
                    continue;
                }
                let most = [shape.across, shape.down];
                for ((to, at), most) in to.iter_mut().zip([x, y]).zip(most) {
                    let most = i32::try_from(most).unwrap_or(0).wrapping_mul(8);
                    let own = i32::from(*to);
                    let place = at.wrapping_mul(8).wrapping_add(own.wrapping_shr(2));
                    let over = place.wrapping_sub(place.clamp(-8, most.max(-8)));
                    *to = low(own.wrapping_sub(over.wrapping_mul(4)));
                }
            }
        }
        Ok(all)
    }
}

/// Makes two blocks smooth that are beside each other. All their lines may be even ones of the picture, or odd ones.
fn columns(left: &mut Block, right: &mut Block, is_odd: Option<bool>) {
    for ((left, right), y) in left.iter_mut().zip(right).zip(0..usize::MAX) {
        let ([.., a, b], [c, d, ..]) = (left, right);
        [*a, *b, *c, *d] = smooth([*a, *b, *c, *d], is_odd.unwrap_or(y & 1 == 1));
    }
}

/// And two of which one is above the other.
fn rows(above: &mut Block, below: &mut Block) {
    let ([.., a, b], [c, d, ..]) = (above, below);
    for ((((a, b), c), d), x) in a.iter_mut().zip(b).zip(c).zip(d).zip(0..usize::MAX) {
        [*a, *b, *c, *d] = smooth([*a, *b, *c, *d], x & 1 == 1);
    }
}

fn put(block: &Block, more: i32, (to, step): (&mut [u8], usize)) {
    for (to, own) in to.chunks_mut(step.max(1)).zip(block) {
        for (to, own) in to.iter_mut().zip(own) {
            *to = within(i32::from(*own).wrapping_add(more));
        }
    }
}

#[inline]
fn add(block: &Block, (to, step): (&mut [u8], usize)) {
    for (to, own) in to.chunks_mut(step.max(1)).zip(block) {
        if let Some(to) = to.first_chunk_mut::<8>() {
            for (to, own) in to.iter_mut().zip(own) {
                *to = within(i32::from(*to).wrapping_add((*own).into()));
            }
        }
    }
}

/// Between which blocks steps are made smaller (§8.6).
struct Edges<'a> {
    state: &'a State,
    /// Only where blocks have numbers, or other motions than those beside them.
    by_block: bool,
    /// Also in the middle of those that are cut there.
    has_inside: bool,
    is_main: bool,
}

/// Where something lies on both sides of an edge, for each half of it: the quarters of the one before it, and those of the one after.
type Halves = [(u8, u8); 2];
/// Between two blocks beside each other: the right quarters of one and the left of the other, the upper half first. (A bit for each quarter, the highest for the first.)
const ACROSS: Halves = [(0b0010, 0b1000), (0b0001, 0b0100)];
/// And between two of which one is above the other, the left half first.
const DOWN: Halves = [(0b0100, 0b1000), (0b0001, 0b0010)];

impl Edges<'_> {
    /// A block of a plane: of which macroblock it is, and which of its six.
    fn block(&self, plane: usize, (x, y): At) -> (Own, usize) {
        if plane > 0 {
            return (self.state.own((x, y)), plane.saturating_add(3));
        }
        let block = (y & 1).wrapping_mul(2).wrapping_add(x & 1);
        (self.state.own((x.wrapping_shr(1), y.wrapping_shr(1))), block)
    }

    /// Whether the two halves of an edge between two blocks are.
    fn between(&self, plane: usize, before: At, after: At, halves: Halves) -> [bool; 2] {
        if !self.by_block {
            return [true; 2];
        }
        let ((a, i), (b, j)) = (self.block(plane, before), self.block(plane, after));
        if a.alone & bit(i) != 0 || b.alone & bit(j) != 0 {
            return [true; 2];
        }
        let motion = |own: &Own, at: usize| {
            let motion = if plane > 0 { Some(own.colour) } else { own.motions.get(at).copied() };
            (motion, own.others[0] & bit(at) != 0)
        };
        if motion(&a, i) != motion(&b, j) {
            return [true; 2];
        }
        let quarters = |own: &Own, at: usize| own.quarters.get(at).copied().unwrap_or(0);
        // (What the first decoders did, and films were made for: the three exceptions of §8.6.4.1.)
        let mut i = i;
        if self.is_main {
            // At the left of the last block the numbers of the one above it are asked for.
            if plane == 0 && (i, j) == (2, 3) {
                i = 1;
            }
            let is_cut = |own: &Own, at: usize| own.cuts.get(at) == Some(&Cut::Quarters);
            let is_first_alone = self.state.own((0, 0)).alone & 1 != 0;
            if (is_first_alone && !b.has_four) || is_cut(&a, i) || is_cut(&b, j) {
                return [true; 2];
            }
            if a.alone & bit(i) != 0 {
                return [a.coded & bit(i) != 0 || quarters(&b, j) != 0; 2];
            }
        }
        let (a, b) = (quarters(&a, i), quarters(&b, j));
        halves.map(|(first, second)| a & first != 0 || b & second != 0)
    }

    /// The same for an edge in the middle of a block: if it is cut there.
    fn inside(&self, plane: usize, at: At, cut: Cut, halves: Halves) -> [bool; 2] {
        let (own, block) = self.block(plane, at);
        let is_cut = own.cuts.get(block).is_some_and(|own| *own == cut || *own == Cut::Quarters);
        let quarters = own.quarters.get(block).copied().unwrap_or(0);
        halves.map(|(first, second)| is_cut && quarters & (first | second) != 0)
    }

    fn plane(&self, plane: usize, (data, step): (&mut [u8], usize), scale: i32) {
        let twice = if plane == 0 { 2 } else { 1 };
        let across = self.state.shape.across.saturating_mul(twice);
        let down = self.state.shape.down.saturating_mul(twice);
        let start = |x: usize, y: usize| {
            y.saturating_mul(8).saturating_mul(step).saturating_add(x.saturating_mul(8))
        };
        for y in 0..=down {
            // The edges between two rows of blocks: and then all others of the row above, which nothing changes any more.
            let slice = y.checked_div(twice).filter(|_| y.is_multiple_of(twice));
            let starts = slice.and_then(|own| self.state.starts.get(own)).copied();
            if let Some(above) = y.checked_sub(1).filter(|_| y < down && starts != Some(true)) {
                for x in 0..across {
                    let own = self.between(plane, (x, above), (x, y), ACROSS);
                    edge(data, start(x, y), (1, step), own, scale);
                }
            }
            let Some(y) = y.checked_sub(1) else { continue };
            if self.has_inside {
                for x in 0..across {
                    let own = self.inside(plane, (x, y), Cut::Halves, ACROSS);
                    let first = start(x, y).saturating_add(step.saturating_mul(4));
                    edge(data, first, (1, step), own, scale);
                }
            }
            for x in 1..across {
                let own = self.between(plane, (x.wrapping_sub(1), y), (x, y), DOWN);
                edge(data, start(x, y), (step, 1), own, scale);
            }
            if self.has_inside {
                for x in 0..across {
                    let own = self.inside(plane, (x, y), Cut::Columns, DOWN);
                    edge(data, start(x, y).saturating_add(4), (step, 1), own, scale);
                }
            }
        }
    }
}

/// Those halves of an edge that are said.
#[inline]
fn edge(data: &mut [u8], first: usize, steps: (usize, usize), halves: [bool; 2], scale: i32) {
    for (is_one, half) in halves.into_iter().zip([0usize, 4]) {
        if is_one {
            filter(data, first.saturating_add(half.saturating_mul(steps.0)), steps, scale);
        }
    }
}

/// The one in the middle of three.
fn middle3(a: i16, b: i16, c: i16) -> i16 {
    a.max(b).min(a.min(b).max(c))
}

/// The motion in the middle of three: across, and down.
pub(crate) fn middle_of(one: [i16; 2], two: [i16; 2], three: [i16; 2]) -> [i16; 2] {
    [middle3(one[0], two[0], three[0]), middle3(one[1], two[1], three[1])]
}

/// How far one motion is from another: across and down together.
pub(crate) fn steps([a, b]: [i32; 2], [c, d]: [i32; 2]) -> u32 {
    a.abs_diff(c).saturating_add(b.abs_diff(d))
}

/// One motion for all of a macroblock: of four that in the middle, but for those of some blocks; none if these are most.
pub(crate) fn middle(motions: &[[i16; 2]; 4], left_out: u8) -> Option<[i16; 2]> {
    let mut there = motions.iter().zip(0..usize::MAX).filter(|has| left_out & bit(has.1) == 0);
    let mut next = || there.next().map(|own| *own.0);
    let (first, second) = (next()?, next()?);
    let (third, fourth) = (next(), next());
    let mut all = [0; 2];
    let parts = |at: usize| {
        let own = |own: [i16; 2]| own.get(at).copied().unwrap_or(0);
        (own(first), own(second), third.map(own), fourth.map(own))
    };
    for (to, at) in all.iter_mut().zip(0..usize::MAX) {
        *to = match parts(at) {
            (a, b, Some(c), Some(d)) => {
                let (most, least) = (a.max(b).max(c).max(d), a.min(b).min(c).min(d));
                let sum =
                    [a, b, c, d].into_iter().fold(0i32, |sum, own| sum.wrapping_add(own.into()));
                let sum = sum.wrapping_sub(most.into()).wrapping_sub(least.into());
                low(sum.checked_div(2).unwrap_or(0))
            }
            (a, b, Some(c), None) | (a, b, None, Some(c)) => middle3(a, b, c),
            (a, b, None, None) => {
                low(i32::from(a).wrapping_add(b.into()).checked_div(2).unwrap_or(0))
            }
        };
    }
    Some(all)
}

/// The motion of colours, of which there are half as many samples (§8.3.5.4.3).
pub(crate) fn halved(own: [i16; 2]) -> [i16; 2] {
    own.map(|own| own.wrapping_add(i16::from(own & 3 == 3)).wrapping_shr(1))
}

/// The same without quarters of samples.
fn coarse(own: [i16; 2]) -> [i16; 2] {
    own.map(|own| own.wrapping_sub((own & 1).wrapping_mul(own.signum())))
}

/// How far a motion is from what is expected: and whether it is none after all, and whether numbers follow.
#[derive(Clone, Copy)]
struct Apart {
    by: [i32; 2],
    is_alone: bool,
    more: bool,
}

/// Which way numbers are expected from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum From {
    Above,
    Left,
}

/// What cannot be read of a macroblock: from there on the slice is as in the picture before.
pub(crate) const DAMAGED: Error = Error::Corrupt("a macroblock");

/// What the numbers of a macroblock are multiplied with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Factor {
    own: u8,
    /// It is not that of the picture, though it may be as large: a half that is added to that is not added to it (§8.1.3.8).
    is_other: bool,
}

/// How a block is multiplied: what a number is multiplied with, and what is added to its size.
#[derive(Clone, Copy)]
struct Times {
    by: i32,
    more: i32,
}

/// Reads one slice.
pub(crate) struct Reader<'a, 'b> {
    pub(crate) task: &'b Task<'a>,
    pub(crate) bits: Bits<'b>,
    pub(crate) frame: &'b mut Frame,
    pub(crate) state: &'b mut State,
    /// The first row of the slice.
    pub(crate) first: usize,
    /// How many bits numbers have, and how many zeros before them, that are written out.
    written: Option<(u32, u32)>,
}

impl<'a, 'b> Reader<'a, 'b> {
    pub(crate) fn new(
        task: &'b Task<'a>,
        bits: Bits<'b>,
        frame: &'b mut Frame,
        state: &'b mut State,
    ) -> Self {
        Self { task, bits, frame, state, first: 0, written: None }
    }

    /// Reads all rows from one on up to another: whether all could be read.
    pub(crate) fn rows(mut self, first: usize, end: usize) -> bool {
        #[cfg(test)]
        crate::made::trace(self.bits.at(), true, false);
        self.first = first;
        let Shape { across, down, .. } = self.state.shape;
        let end = end.min(down);
        let is_smooth = self.task.head.smooth != Smooth::None;
        let some = matches!(self.task.head.smooth, Smooth::Some(_));
        if let Some(own) = self.state.starts.get_mut(first) {
            *own = true;
        }
        let has_markers =
            self.task.film.has_markers && matches!(self.task.told.kind, Kind::Intra | Kind::Past);
        for y in first..end {
            if self.task.stop.load(Ordering::Relaxed) {
                return false;
            }
            let mut read = Ok(());
            for x in 0..across {
                #[cfg(test)]
                crate::made::trace(self.bits.at(), false, false);
                read = self.macroblock((x, y));
                if self.bits.is_over() {
                    read = Err(Error::Truncated);
                }
                if read.is_err() {
                    #[cfg(test)]
                    crate::made::trace(0, false, true);
                    break;
                }
                let at = self.state.index((x, y));
                if let Some(own) = self.state.done.get_mut(at) {
                    *own = true;
                }
            }
            if is_smooth {
                self.state.smooth(y, some, self.frame);
            }
            if read.is_err() {
                return false;
            }
            if has_markers && y.saturating_add(1) < down && !self.bits.flag() {
                // (Something for a decoder that has lost its way: 5 bytes, or 11.)
                self.bits.align();
                match self.bits.read(24) {
                    0xAA => self.bits.skip(5 * 8),
                    0xAB => self.bits.skip(11 * 8),
                    _ => {
                        #[cfg(test)]
                        crate::made::trace(0, false, true);
                        return false;
                    }
                }
            }
        }
        #[cfg(test)]
        crate::made::trace(self.bits.at(), false, false);
        true
    }

    fn macroblock(&mut self, at: At) -> Result<(), Error> {
        let index = self.state.index(at);
        let mut own = Own {
            scale: Factor { own: self.task.told.scale.own, is_other: false },
            ..Own::default()
        };
        let is_mixed = self.task.told.lines == Lines::Mixed;
        match self.task.told.kind {
            Kind::Intra | Kind::Alone => self.alone(at, index, &mut own),
            Kind::Past | Kind::Both if is_mixed => self.mixed(at, index, &mut own),
            Kind::Past | Kind::Both if self.task.told.lines == Lines::Fields => {
                self.field(at, index, &mut own)
            }
            Kind::Past => self.moved(at, index, &mut own),
            Kind::Both => self.between(at, index, &mut own),
            Kind::Same => Ok(()),
        }?;
        self.keep(index, own);
        Ok(())
    }

    /// Others after it can see it.
    fn keep(&mut self, index: usize, own: Own) {
        if let Some(to) = self.state.owns.get_mut(index) {
            *to = own;
        }
    }

    /// One of a picture that is made of nothing else (§8.1.2).
    fn alone(&mut self, at: At, index: usize, own: &mut Own) -> Result<(), Error> {
        let head = self.task.head;
        own.by_lines = head.lines.of(index, &mut self.bits);
        let pattern = PATTERNS_ALONE.read(&mut self.bits).ok_or(DAMAGED)?;
        own.alone = 0b11_1111;
        for block in 0..4 {
            let was_there = |reader: &Self, now: &Own, table: &[(bool, bool, usize); 6]| {
                reader.near(at, block, table, now).is_some_and(|own| own.0.coded & bit(own.1) != 0)
            };
            let above = was_there(self, own, &ABOVE);
            let guess = if was_there(self, own, &CORNER) == above {
                was_there(self, own, &LEFT)
            } else {
                above
            };
            if guess != (pattern & 0b10_0000u8.wrapping_shr(u32::from(low_u8(block))) != 0) {
                own.coded |= bit(block);
            }
        }
        own.coded |= (pattern & 1).wrapping_shl(5) | (pattern & 2).wrapping_shl(3);
        let is_expected = head.expected.of(index, &mut self.bits);
        if let Smooth::Some(plane) = &head.smooth {
            own.is_smooth = plane.of(index, &mut self.bits);
        }
        own.scale = self.scale(at)?;
        for block in 0..6 {
            self.alone_block(at, block, own, is_expected)?;
        }
        Ok(())
    }

    /// The macroblock that a block beside another is of, and which of its blocks it is: if there is one, and it is of this slice.
    fn near(
        &self,
        (x, y): At,
        block: usize,
        table: &[(bool, bool, usize); 6],
        now: &Own,
    ) -> Option<(Own, usize, At)> {
        let (left, up, other) = *table.get(block)?;
        if !left && !up {
            return Some((*now, other, (x, y)));
        }
        let x = x.checked_sub(left.into())?;
        let y = y.checked_sub(up.into()).filter(|y| *y >= self.first)?;
        Some((self.state.own((x, y)), other, (x, y)))
    }

    /// What numbers are multiplied with in a macroblock that has any (§7.1.3.4).
    pub(crate) fn scale(&mut self, (x, y): At) -> Result<Factor, Error> {
        let own = self.task.told.scale.own;
        let Shape { across, down, .. } = self.state.shape;
        let (scale, is_other) = match self.task.head.change {
            Change::None => (own, false),
            Change::Edges([left, top, right, bottom], other) => {
                let is_edge = (left && x == 0)
                    || (top && y == 0)
                    || (right && x.saturating_add(1) == across)
                    || (bottom && y.saturating_add(1) == down);
                if is_edge { (other, true) } else { (own, false) }
            }
            Change::Either(other) => {
                if self.bits.flag() {
                    (other, true)
                } else {
                    (own, false)
                }
            }
            Change::Any => match self.bits.small(3) {
                7 => (self.bits.small(5), true),
                more => (own.saturating_add(more), true),
            },
        };
        if (1..=31).contains(&scale) { Ok(Factor { own: scale, is_other }) } else { Err(DAMAGED) }
    }

    fn times(&self, Factor { own: scale, is_other }: Factor) -> Times {
        let Scale { has_half, is_even, .. } = self.task.told.scale;
        let half = i32::from(has_half && !is_other);
        let by = i32::from(scale).wrapping_mul(2).wrapping_add(half);
        Times { by, more: if is_even { 0 } else { scale.into() } }
    }

    /// The numbers of a block or of a part of it, `wide` of which are a row, from its `first` on. Without `times` as they are written.
    #[inline]
    fn numbers(
        &mut self,
        set: &Set,
        to: &mut Block,
        (scan, wide, start): (&[u8], usize, At),
        first: usize,
        times: Option<Times>,
    ) -> Result<(), Error> {
        let mut at = first;
        loop {
            let (is_last, run, level) = self.step(set)?;
            at = at.saturating_add(run);
            let place = usize::from(*scan.get(at).ok_or(DAMAGED)?);
            at = at.saturating_add(1);
            let own = times.map_or(level, |Times { by, more }| {
                level.wrapping_mul(by).wrapping_add(level.signum().wrapping_mul(more))
            });
            let (x, y) = if wide == 8 {
                (place & 7, place.wrapping_shr(3))
            } else {
                (place & 3, place.wrapping_shr(2))
            };
            let column = to.get_mut(x.wrapping_add(start.0));
            if let Some(to) = column.and_then(|own| own.get_mut(y.wrapping_add(start.1))) {
                *to = low(own);
            }
            if is_last {
                return Ok(());
            }
        }
    }

    /// The next number of a block, how many zeros are before it, and whether it is the last (§8.1.3.4).
    #[inline]
    fn step(&mut self, set: &Set) -> Result<(bool, usize, i32), Error> {
        let step = set.steps.read(&mut self.bits).ok_or(DAMAGED)?;
        let Step { is_last, run, level } = step;
        let (run, level) = if level > 0 {
            (usize::from(run), i32::from(level))
        } else {
            match self.bits.zeros(2) {
                2 => {
                    let own = self.written();
                    if own.2 == 0 && !crate::is_strict() {
                        return Err(DAMAGED);
                    }
                    return Ok(own);
                }
                kind => {
                    let Step { is_last, run, level } = set
                        .steps
                        .read(&mut self.bits)
                        .filter(|own| own.level > 0)
                        .ok_or(DAMAGED)?;
                    let table = if kind == 0 { &set.more.level } else { &set.more.run };
                    let [first, last] = table;
                    let table = if is_last { last } else { first };
                    let more = |at: u8| table.get(usize::from(at)).copied().unwrap_or(0);
                    let (mut zeros, mut own) = (usize::from(run), i32::from(level));
                    if kind == 0 {
                        own = own.wrapping_add(more(run).into());
                    } else {
                        zeros = zeros.wrapping_add(more(level).into());
                    }
                    let own = if self.bits.flag() { own.wrapping_neg() } else { own };
                    return Ok((is_last, zeros, own));
                }
            }
        };
        Ok((is_last, run, if self.bits.flag() { level.wrapping_neg() } else { level }))
    }

    /// One that is written out.
    #[cold]
    fn written(&mut self) -> (bool, usize, i32) {
        let is_last = self.bits.flag();
        let (long, zeros) = if let Some(own) = self.written {
            own
        } else {
            let is_small = self.task.told.scale.own < 8 || self.task.head.change != Change::None;
            let long = if is_small {
                match self.bits.read(3) {
                    0 => self.bits.read(2).saturating_add(8),
                    own => own,
                }
            } else {
                self.bits.zeros(6).saturating_add(2)
            };
            (long, self.bits.read(2).saturating_add(3))
        };
        self.written = Some((long, zeros));
        let run = usize::try_from(self.bits.read(zeros)).unwrap_or(0);
        let is_less = self.bits.flag();
        let level = self.bits.number(long);
        (is_last, run, if is_less { level.wrapping_neg() } else { level })
    }

    /// The first number of a block, less what is expected (§8.1.3.1).
    fn first(&mut self, block: usize, scale: u8) -> Result<i32, Error> {
        let [light, colour] = FIRSTS.get(self.task.head.firsts).ok_or(DAMAGED)?;
        let book = if block < 4 { light } else { colour };
        let own = book.read(&mut self.bits).ok_or(DAMAGED)?;
        if own == 0 {
            return Ok(0);
        }
        let more = match scale {
            1 => 2,
            2 => 1,
            _ => 0u32,
        };
        let size = if own == FIRST_ESCAPE {
            self.bits.number(more.saturating_add(8))
        } else {
            let times = 1i32.wrapping_shl(more);
            let low = self.bits.number(more);
            let own = i32::from(own).wrapping_mul(times).wrapping_add(low);
            own.wrapping_sub(times).wrapping_add(1)
        };
        Ok(if self.bits.flag() { size.wrapping_neg() } else { size })
    }

    /// What a block beside another had: if that is one that is made of nothing else.
    fn side(
        &self,
        at: At,
        block: usize,
        table: &[(bool, bool, usize); 6],
        now: &Own,
    ) -> Option<(Side, Factor)> {
        let (own, other, (x, y)) = self.near(at, block, table, now)?;
        if own.alone & bit(other) == 0 {
            return None;
        }
        let [even, odd] = &self.state.sides;
        let row = if y & 1 == 0 { even } else { odd };
        Some((*row.get(x)?.get(other)?, own.scale))
    }

    /// Which way the numbers of a block are expected from, if from anywhere, the first of them, and all that are there (§8.1.3.2).
    fn expected(&self, at: At, block: usize, own: &Own) -> (From, i32, Option<(Side, Factor)>) {
        let is_old = self.task.told.kind.is_apart() && self.task.film.profile != Profile::Advanced;
        let step = first_step(own.scale.own);
        let first = |side: &Option<(Side, Factor)>| {
            side.as_ref().map(|(side, scale)| {
                let [own_first, ..] = side.row;
                let own_first = i32::from(own_first);
                if scale.own == own.scale.own {
                    own_first
                } else {
                    scaled(own_first.wrapping_mul(first_step(scale.own)), step)
                }
            })
        };
        let above = self.side(at, block, &ABOVE, own);
        let left = self.side(at, block, &LEFT, own);
        let corner = first(&self.side(at, block, &CORNER, own));
        let default = if is_old && self.task.head.smooth == Smooth::None {
            1024i32.wrapping_add(step.wrapping_shr(1)).checked_div(step).unwrap_or(0)
        } else {
            0
        };
        let (a, c) = (first(&above), first(&left));
        let is_left = match (a, c) {
            (Some(_), None) if !is_old => false,
            (None, _) if !is_old => true,
            (a, c) => {
                let corner = corner.unwrap_or(default);
                let far = |own: Option<i32>| corner.abs_diff(own.unwrap_or(default));
                far(a) <= far(c)
            }
        };
        if is_left {
            (From::Left, c.unwrap_or(default), left)
        } else {
            (From::Above, a.unwrap_or(default), above)
        }
    }

    /// A block that is made of nothing else (§8.1.3, §8.3.6.1).
    fn alone_block(
        &mut self,
        at: At,
        block: usize,
        own: &Own,
        is_expected: bool,
    ) -> Result<(), Error> {
        let head = self.task.head;
        let is_apart = self.task.told.kind.is_apart();
        let first = self.first(block, own.scale.own)?;
        let (from, expected, side) = self.expected(at, block, own);
        let first = low(first.wrapping_add(expected));
        let mut numbers = [[0i16; 8]; 8];
        let is_coded = own.coded & bit(block) != 0;
        if is_coded {
            let lines = self.task.told.lines;
            let is_mixed = lines == Lines::Mixed;
            let scan = match from {
                _ if !is_apart && lines == Lines::Fields => &SCAN_8X8_LINES,
                _ if is_mixed && !(is_expected && side.is_some()) => &SCAN_8X8_LINES,
                _ if !is_apart && !is_mixed => &SCAN_8X8,
                _ if !is_expected => &SCAN_ALONE,
                From::Above => &SCAN_ACROSS,
                From::Left => &SCAN_DOWN,
            };
            let [light, colour] = &SETS;
            let [light_set, colour_set] = head.sets;
            let set = if block < 4 { light.get(light_set) } else { colour.get(colour_set) };
            let set = set.ok_or(DAMAGED)?;
            self.numbers(set, &mut numbers, (scan, 8, (0, 0)), 1, None)?;
        }
        let times = self.times(own.scale);
        let side = side.filter(|_| is_expected);
        if let Some((side, scale)) = side {
            let of = self.times(scale).by.wrapping_sub(1);
            let more = |own_number: i16| {
                if scale == own.scale {
                    own_number
                } else {
                    let own_number = i32::from(own_number).wrapping_mul(of);
                    low(scaled(own_number, times.by.wrapping_sub(1)))
                }
            };
            if from == From::Above {
                for (to, own) in numbers.iter_mut().zip(side.row).skip(1) {
                    let [to, ..] = to;
                    *to = to.wrapping_add(more(own));
                }
            } else {
                let [to, ..] = &mut numbers;
                for (to, own) in to.iter_mut().zip(side.column).skip(1) {
                    *to = to.wrapping_add(more(own));
                }
            }
        }
        let [corner, ..] = &mut numbers;
        let [corner, ..] = corner;
        *corner = first;
        self.keep_side(at, block, &numbers);
        let real = low(i32::from(first).wrapping_mul(first_step(own.scale.own)));
        let samples = if is_coded || side.is_some() {
            for to in numbers.iter_mut().flatten() {
                let v = i32::from(*to);
                let more = v.signum().wrapping_mul(times.more);
                *to = low(v.wrapping_mul(times.by).wrapping_add(more));
            }
            let [corner, ..] = &mut numbers;
            let [corner, ..] = corner;
            *corner = real;
            worth(&numbers, Cut::Whole)
        } else {
            flat(real)
        };
        if head.smooth != Smooth::None {
            let [even, odd] = &mut self.state.kept;
            let kept = if at.1 & 1 == 0 { even } else { odd };
            if let Some(to) = kept.get_mut(at.0).and_then(|own| own.get_mut(block)) {
                *to = samples;
            }
            return Ok(());
        }
        let is_whole = is_apart && self.task.film.profile != Profile::Advanced;
        put(&samples, if is_whole { 0 } else { 128 }, self.frame.block_by(block, at, own.by_lines));
        Ok(())
    }
    fn keep_side(&mut self, (x, y): At, block: usize, numbers: &Block) {
        let mut side = Side::default();
        for (to, [own, ..]) in side.row.iter_mut().zip(numbers) {
            *to = *own;
        }
        [side.column, ..] = *numbers;
        let [even, odd] = &mut self.state.sides;
        let row = if y & 1 == 0 { even } else { odd };
        if let Some(to) = row.get_mut(x).and_then(|own| own.get_mut(block)) {
            *to = side;
        }
    }

    /// Figure 50.
    fn apart(&mut self) -> Result<Apart, Error> {
        /// How many bits follow, and what the least size is.
        const SIZES: [(u32, i32); 6] = [(0, 0), (2, 1), (3, 3), (4, 7), (5, 15), (8, 31)];
        let book = MOTIONS.get(self.task.head.motions).ok_or(DAMAGED)?;
        let own = book.read(&mut self.bits).ok_or(DAMAGED)?.saturating_add(1);
        let more = own >= 37;
        let own = if more { own.saturating_sub(37) } else { own };
        let is_half = self.task.told.mode.is_half;
        let mut all = Apart { by: [0; 2], is_alone: own == 36, more };
        match own {
            0 | 36 => return Ok(all),
            35 => {
                for (to, bits) in all.by.iter_mut().zip(self.task.told.reach.bits) {
                    *to = self.bits.number(bits.wrapping_sub(is_half.into()));
                }
            }
            _ => {
                for (to, kind) in all.by.iter_mut().zip([own % 6, own / 6]) {
                    let (bits, least) = *SIZES.get(usize::from(kind)).ok_or(DAMAGED)?;
                    let bits = bits.wrapping_sub((is_half && kind == 5).into());
                    let own = self.bits.number(bits);
                    let size = own.wrapping_shr(1).wrapping_add(least);
                    *to = if own & 1 == 1 { size.wrapping_neg() } else { size };
                }
            }
        }
        if is_half {
            all.by = all.by.map(|own| own.wrapping_mul(2));
        }
        Ok(all)
    }

    /// The motion that is expected of those around a macroblock, or a block of it (§8.3.5.3): of the one above, the one beside that and the
    /// one at the left. `least` is as far as it can be outside at the left and at the top.
    fn likely(
        &mut self,
        [above, beside, left]: [Option<[i16; 2]>; 3],
        (place, least): ([i32; 2], i32),
        is_mixed: bool,
    ) -> [i32; 2] {
        let zero = [0; 2];
        let mut own = match (above, left) {
            // (Of a picture that is one macroblock wide. Its blocks have others beside them all the same: a sentence of §8.3.5.3.2 says otherwise, figure 54 does not, and nor does `FFmpeg`.)
            (Some(above), None) if beside.is_none() => above,
            (Some(above), left) => middle_of(above, beside.unwrap_or(zero), left.unwrap_or(zero)),
            (None, left) => left.unwrap_or(zero),
        }
        .map(i32::from);
        let Shape { across, down, .. } = self.state.shape;
        // (In pictures between two others of films of the main profile all is half as large.)
        let size = if least == -28 && !is_mixed { 32 } else { 64i32 };
        for ((own, place), most) in own.iter_mut().zip(place).zip([across, down]) {
            let most = i32::try_from(most).unwrap_or(0).wrapping_mul(size).wrapping_sub(4);
            *own = own.wrapping_add(place).max(least).min(most).wrapping_sub(place);
        }
        let (true, Some(above), Some(left)) = (is_mixed, above, left) else { return own };
        let far = |other: [i16; 2]| steps(own, other.map(i32::from)) > 32;
        if far(above) || far(left) {
            own = (if self.bits.flag() { above } else { left }).map(i32::from);
        }
        own
    }

    /// The sum of what is expected and how far it is from that (§8.3.5.4.1).
    pub(crate) fn sum(&self, expected: [i32; 2], by: [i32; 2]) -> [i16; 2] {
        let mut own = [0; 2];
        let all = own.iter_mut().zip(expected).zip(by).zip(self.task.told.reach.range);
        for (((to, a), b), range) in all {
            let mask = range.wrapping_mul(2).wrapping_sub(1);
            let sum = a.wrapping_add(b).wrapping_add(range) & mask;
            *to = low(sum.wrapping_sub(range));
        }
        own
    }

    /// Of a whole macroblock: the motions of those above, beside that and at the left, each of some block of them.
    fn around(
        &self,
        (x, y): At,
        [above, right, corner, left]: [usize; 4],
    ) -> [Option<[i16; 2]>; 3] {
        let get = |at: At, block: usize| self.state.own(at).motions.get(block).copied();
        let up = y.checked_sub(1).filter(|own| *own >= self.first);
        let beside = up.and_then(|up| {
            if x.saturating_add(1) < self.state.shape.across {
                get((x.saturating_add(1), up), right)
            } else {
                get((x.checked_sub(1)?, up), corner)
            }
        });
        [
            up.and_then(|up| get((x, up), above)),
            beside,
            x.checked_sub(1).and_then(|own| get((own, y), left)),
        ]
    }

    /// The motion of a macroblock of a picture that is made of the one before.
    fn motion(&mut self, (x, y): At, by: [i32; 2]) -> [i16; 2] {
        let all = self.around((x, y), [2, 2, 3, 1]);
        let own = self.likely(all, (place(x, y, 64), -60), true);
        self.sum(own, by)
    }

    /// The motion of one of its blocks (§8.3.5.3.2).
    fn motion_of(&mut self, (x, y): At, block: usize, now: &Own, by: [i32; 2]) -> [i16; 2] {
        let get = |table: &[(bool, bool, usize); 6]| {
            let (own, other, _) = self.near((x, y), block, table, now)?;
            own.motions.get(other).copied()
        };
        let (above, left) = (get(&ABOVE), get(&LEFT));
        let up = y.checked_sub(1).filter(|own| *own >= self.first);
        let is_last = x.saturating_add(1) >= self.state.shape.across;
        let other = |x: usize, block: usize| self.state.own((x, up?)).motions.get(block).copied();
        let beside = match block {
            // (Films from before the standard take what lies before it in memory: the end of the row of blocks above that.)
            0 if x == 0 && self.task.film.is_old => {
                other(self.state.shape.across.saturating_sub(1), 1)
            }
            0 if x == 0 => other(x, 3),
            1 if is_last => other(x, 2),
            1 => other(x.saturating_add(1), 2),
            2 => now.motions.get(1).copied(),
            _ => get(&CORNER),
        };
        let [px, py] = place(x, y, 64);
        let (right, below) = (block & 1 == 1, block > 1);
        let at = [
            px.wrapping_add(if right { 32 } else { 0 }),
            py.wrapping_add(if below { 32 } else { 0 }),
        ];
        let own = self.likely([above, beside, left], (at, -28), true);
        self.sum(own, by)
    }

    /// One of a picture that is made of the one before (§8.3.5).
    fn moved(&mut self, at: At, index: usize, own: &mut Own) -> Result<(), Error> {
        let head = self.task.head;
        let has_four = head.four.of(index, &mut self.bits);
        let is_skipped = head.skipped.of(index, &mut self.bits);
        if has_four {
            return self.moved_by_four(at, own, is_skipped);
        }
        if is_skipped {
            own.motions = [self.motion(at, [0; 2]); 4];
            self.make(at, own);
            return Ok(());
        }
        let apart = self.apart()?;
        if apart.is_alone {
            own.alone = 0b11_1111;
            let is_expected = self.rest(at, own, apart.more)?;
            return self.all(at, own, is_expected, None);
        }
        own.motions = [self.motion(at, apart.by); 4];
        self.make(at, own);
        if apart.more {
            own.coded = self.pattern()?;
            own.scale = self.scale(at)?;
            let cut = self.cut()?;
            self.all(at, own, false, cut)?;
        }
        Ok(())
    }

    /// What is said of a macroblock that is made of nothing else in a picture where others are not.
    fn rest(&mut self, at: At, own: &mut Own, more: bool) -> Result<bool, Error> {
        if more {
            let is_expected = self.bits.flag();
            own.coded = self.pattern()?;
            own.scale = self.scale(at)?;
            return Ok(is_expected);
        }
        own.scale = self.scale(at)?;
        Ok(self.bits.flag())
    }

    /// Which blocks have numbers: the first the lowest bit.
    fn pattern(&mut self) -> Result<u8, Error> {
        let book = PATTERNS.get(self.task.head.patterns).ok_or(DAMAGED)?;
        let own = book.read(&mut self.bits).ok_or(DAMAGED)?;
        Ok(own.reverse_bits().wrapping_shr(2))
    }

    /// How a macroblock is cut, if the picture does not say it of all.
    pub(crate) fn cut(&mut self) -> Result<Option<u8>, Error> {
        if self.task.head.cut.is_some() {
            return Ok(None);
        }
        let book = CUTS.get(self.task.told.scale.third()).ok_or(DAMAGED)?;
        book.read(&mut self.bits).map(Some).ok_or(DAMAGED)
    }

    /// One whose blocks have motions of their own, or none.
    fn moved_by_four(&mut self, at: At, own: &mut Own, is_skipped: bool) -> Result<(), Error> {
        own.has_four = true;
        let pattern = if is_skipped { 0 } else { self.pattern()? };
        own.coded = pattern & 0b11_0000;
        for block in 0..4 {
            let mut apart = Apart { by: [0; 2], is_alone: false, more: false };
            if pattern & bit(block) != 0 {
                apart = self.apart()?;
            }
            if apart.more {
                own.coded |= bit(block);
            }
            if apart.is_alone {
                own.alone |= bit(block);
                continue;
            }
            let motion = self.motion_of(at, block, own, apart.by);
            if let Some(to) = own.motions.get_mut(block) {
                *to = motion;
            }
        }
        if own.alone.count_ones() > 2 {
            own.alone |= 0b11_0000;
        }
        self.make(at, own);
        if own.alone | own.coded == 0 {
            return Ok(());
        }
        own.scale = self.scale(at)?;
        let mut has_side = false;
        for block in (0..6).filter(|own_block| own.alone & bit(*own_block) != 0) {
            let there = |table| {
                let near = self.near(at, block, table, own);
                near.is_some_and(|own| own.0.alone & bit(own.1) != 0)
            };
            has_side |= there(&ABOVE) || there(&LEFT);
        }
        let is_expected = has_side && self.bits.flag();
        let cut = if own.coded & !own.alone == 0 { None } else { self.cut()? };
        self.all(at, own, is_expected, cut)
    }

    /// Which of the two it is made of (table 57): the one that is nearer has the shorter code.
    pub(crate) fn uses(&mut self) -> [bool; 2] {
        match self.bits.ones(2) {
            own if own < 2 => {
                let is_past = (own == 0) == (self.task.told.way < 128);
                [is_past, !is_past]
            }
            _ => [true; 2],
        }
    }

    /// One of a picture between two others (§8.4.5).
    fn between(&mut self, at: At, index: usize, own: &mut Own) -> Result<(), Error> {
        let head = self.task.head;
        let is_direct = head.direct.of(index, &mut self.bits);
        let is_skipped = head.skipped.of(index, &mut self.bits);
        let mut first = Apart { by: [0; 2], is_alone: false, more: !is_skipped };
        let direct = self.direct(at, index);
        own.motions = [direct[0], direct[1], [0; 2], [0; 2]];
        let mut uses = [true; 2];
        if !is_direct {
            if !is_skipped {
                first = self.apart()?;
            }
            if first.is_alone {
                own.motions = [[0; 2]; 4];
                own.alone = 0b11_1111;
                let is_expected = self.rest(at, own, first.more)?;
                return self.all(at, own, is_expected, None);
            }

            uses = self.uses();
            let [past, next] = uses;
            // (Of both that of the one after comes first.)
            let mut by = if next { [[0; 2], first.by] } else { [first.by, [0; 2]] };
            if past && next && first.more {
                let second = self.apart()?;
                if second.is_alone {
                    return Err(DAMAGED);
                }
                by = [second.by, first.by];
                first.more = second.more;
            }
            for ((list, by), is_used) in (0usize..2).zip(by).zip(uses) {
                if is_used {
                    let motion = self.motion_to(at, list, by);
                    if let Some(to) = own.motions.get_mut(list) {
                        *to = motion;
                    }
                }
            }
        }
        self.both(at, own, uses);
        if !first.more || is_skipped {
            return Ok(());
        }
        own.coded = self.pattern()?;
        own.scale = self.scale(at)?;
        let cut = self.cut()?;
        self.all(at, own, false, cut)
    }

    /// The motion to one of the two others.
    fn motion_to(&mut self, (x, y): At, list: usize, by: [i32; 2]) -> [i16; 2] {
        let all = self.around((x, y), [list; 4]);
        let at = if self.task.film.profile == Profile::Advanced {
            (place(x, y, 64), -60)
        } else {
            (place(x, y, 32), -28)
        };
        let own = self.likely(all, at, false);
        self.sum(own, by)
    }

    /// The motions to both others that the one after leads to expect (§8.4.5.4).
    fn direct(&self, (x, y): At, index: usize) -> [[i16; 2]; 2] {
        let next = self.task.next.and_then(|own| own.motions.get(index));
        let motion = next.copied().unwrap_or_default().map(i32::from);
        let way = self.task.told.way;
        let is_half = self.task.told.mode.is_half;
        let Shape { across, down, .. } = self.state.shape;
        let mut all = [[0; 2]; 2];
        for (to, way) in all.iter_mut().zip([way, way.wrapping_sub(256)]) {
            let own = motion.map(|own| {
                let own = own.wrapping_mul(way);
                if is_half {
                    own.wrapping_add(255).wrapping_shr(9).wrapping_mul(2)
                } else {
                    own.wrapping_add(128).wrapping_shr(8)
                }
            });
            let places = place(x, y, 64).into_iter().zip([across, down]);
            for ((to, own), (place, most)) in to.iter_mut().zip(own).zip(places) {
                let most = i32::try_from(most).unwrap_or(0).wrapping_mul(64).wrapping_sub(4);
                *to = low(own.wrapping_add(place).max(-60).min(most).wrapping_sub(place));
            }
        }
        all
    }

    /// The blocks of a macroblock that have numbers, or are made of nothing else.
    pub(crate) fn all(
        &mut self,
        at: At,
        own: &mut Own,
        is_expected: bool,
        cut: Option<u8>,
    ) -> Result<(), Error> {
        let mut cut = Cutting { of: cut, is_first: true };
        for block in 0..6 {
            if own.alone & bit(block) != 0 {
                self.alone_block(at, block, own, is_expected)?;
            } else if own.coded & bit(block) != 0 {
                self.block(at, block, own, &mut cut)?;
            }
        }
        Ok(())
    }

    /// The numbers of a block that is made of others (§8.3.6.2).
    fn block(
        &mut self,
        at: At,
        block: usize,
        own: &mut Own,
        cutting: &mut Cutting,
    ) -> Result<(), Error> {
        let third = self.task.told.scale.third();
        let is_first = std::mem::take(&mut cutting.is_first);
        // How it is cut, and which halves have numbers if that is said with it.
        let own_cut = match (self.task.head.cut, cutting.of) {
            (Some(own), _) => own & 3,
            (None, Some(own)) if is_first => own,
            (None, Some(own)) if own & 16 != 0 => own & 3,
            _ => {
                let book = CUTS_ONE.get(third).ok_or(DAMAGED)?;
                book.read(&mut self.bits).ok_or(DAMAGED)?
            }
        };
        let cut = Cut::of(own_cut);
        let halves = own_cut.wrapping_shr(2) & 3;
        // (Films from before the standard say of each block but the first which halves have numbers, also where how it is cut says it.)
        let halves = if self.task.film.is_old && !is_first { 0 } else { halves };
        let mut half = || match halves {
            0 if !self.bits.flag() => 3u8,
            0 => self.bits.small(1).wrapping_add(1),
            own => own,
        };
        let quarters = match cut {
            Cut::Whole => 0b1111,
            Cut::Halves => {
                let own = half();
                (own & 2).wrapping_mul(0b110) | (own & 1).wrapping_mul(0b11)
            }
            Cut::Columns => {
                let own = half();
                (own & 2).wrapping_mul(0b101) | (own & 1).wrapping_mul(0b101)
            }
            Cut::Quarters => {
                let book = QUARTERS.get(third).ok_or(DAMAGED)?;
                book.read(&mut self.bits).ok_or(DAMAGED)?
            }
        };
        let is_new = self.task.film.profile == Profile::Advanced;
        let is_mixed = self.task.told.lines != Lines::Whole;
        let scan: &[u8] = match cut {
            Cut::Whole if is_mixed => &SCAN_8X8_LINES,
            Cut::Halves if is_mixed => &SCAN_8X4_LINES,
            Cut::Columns if is_mixed => &SCAN_4X8_LINES,
            Cut::Quarters if is_mixed => &SCAN_4X4_LINES,
            Cut::Whole => &SCAN_8X8,
            Cut::Halves if is_new => &SCAN_8X4_ADVANCED,
            Cut::Halves => &SCAN_8X4,
            Cut::Columns if is_new => &SCAN_4X8_ADVANCED,
            Cut::Columns => &SCAN_4X8,
            Cut::Quarters => &SCAN_4X4,
        };
        let [_, sets] = &SETS;
        let [set, _] = self.task.head.sets;
        let set = sets.get(set).ok_or(DAMAGED)?;
        let times = self.times(own.scale);
        let (wide, _) = cut.size();
        let mut numbers = [[0; 8]; 8];
        for (is_there, start) in [(8u8, (0usize, 0usize)), (4, (4, 0)), (2, (0, 4)), (1, (4, 4))] {
            // (Of a part that is more than a quarter, once.)
            let is_part = match cut {
                Cut::Whole => is_there == 8,
                Cut::Halves => start.0 == 0,
                Cut::Columns => start.1 == 0,
                Cut::Quarters => true,
            };
            if is_part && quarters & is_there != 0 {
                self.numbers(set, &mut numbers, (scan, wide, start), 0, Some(times))?;
            }
        }
        if let (Some(to), Some(cuts)) = (own.quarters.get_mut(block), own.cuts.get_mut(block)) {
            (*to, *cuts) = (quarters, cut);
        }
        add(&worth(&numbers, cut), self.frame.block_by(block, at, own.by_lines));
        Ok(())
    }

    /// Makes the blocks of a macroblock that are made of the picture before (§8.3.6.5).
    fn make(&mut self, at: At, own: &mut Own) {
        let source = Source { is_next: false, is_other: false, mix: false };
        let [first, ..] = own.motions;
        if own.has_four {
            for block in (0..4usize).filter(|block| own.alone & bit(*block) == 0) {
                let motion = own.motions.get(block).copied().unwrap_or_default();
                self.predict(at, Which::Block(block), motion, source);
            }
        } else {
            self.predict(at, Which::All, first, source);
        }
        if own.alone & 0b11_0000 == 0
            && let Some(motion) = middle(&own.motions, own.alone)
        {
            own.colour = halved(motion);
            let motion = self.rounded(own.colour, false, 0);
            for block in 4..6 {
                self.predict(at, Which::Block(block), motion, source);
            }
        }
    }

    /// The same for one that can be made of the picture after it, or of both.
    fn both(&mut self, at: At, own: &Own, uses: [bool; 2]) {
        let [past, next, ..] = own.motions;
        let mut mix = false;
        for ((motion, is_used), is_next) in [past, next].into_iter().zip(uses).zip([false, true]) {
            if !is_used {
                continue;
            }
            let source = Source { is_next, is_other: false, mix };
            self.predict(at, Which::All, motion, source);
            let own = halved(motion);
            let motion = self.rounded(own, mix, 0);
            for block in 4..6 {
                self.predict(at, Which::Block(block), motion, source);
            }
            mix = true;
        }
    }

    /// A plane of the picture that something is made of.
    pub(crate) fn sight(&mut self, source: Source, plane: usize) -> Option<View<'a>> {
        let [past, next] = &self.task.sees;
        let [same, other] = if source.is_next { next } else { past };
        let own = if source.is_other { other } else { same };
        let Some(own) = own else {
            self.state.lacks = true;
            return None;
        };
        let lights = own
            .lights
            .map(|own| own.map(|[light, colour]| if plane == 0 { light } else { colour }));
        let mut view = own.frame.view(plane, lights)?;
        if let Some(is_second) = own.field
            && !crate::is_strict()
            && !view.by_lines
        {
            // (`FFmpeg` sees the first line of a picture as one of the other field where it stands for lines above that.)
            let [upper, lower] = lights;
            view.light = [if is_second { lower } else { upper }; 2];
        }
        Some(view.of(own.field))
    }

    pub(crate) fn predict(&mut self, (x, y): At, which: Which, motion: [i16; 2], source: Source) {
        let (block, size) = match which {
            Which::All => (0, 16),
            Which::Block(block) => (block, 8usize),
        };
        let plane = block.saturating_sub(3);
        let Some(view) = self.sight(source, plane) else { return };
        let [across_by, down_by] = motion.map(i32::from);
        let down_by = down_by.wrapping_add(match (source.is_other, self.task.is_bottom) {
            (false, _) => 0,
            // (Figure 112: the lines of the other field lie between those of this one.)
            (true, true) => 2,
            (true, false) => -2,
        });
        let whole = i32::try_from(Shape::block(plane)).unwrap_or(0);
        let down_by = if !crate::is_strict()
            && view.by_lines
            && self.task.told.lines == Lines::Whole
        {
            // (`FFmpeg` has lines far beyond the picture be nearer, so that some are of the other field: in whole pictures.)
            let top =
                coordinate(y, whole).wrapping_add(if plane == 0 && block & 2 == 2 { 8 } else { 0 });
            let most = i32::try_from(view.height).unwrap_or(0);
            let (least, most) = if plane == 0 { (-18, most.wrapping_add(1)) } else { (-8, most) };
            let at = top.wrapping_add(down_by.wrapping_shr(2)).max(least).min(most);
            at.wrapping_sub(top).wrapping_mul(4).wrapping_add(down_by & 3)
        } else {
            down_by
        };
        let more = |is_one: bool| if is_one { 8 } else { 0 };
        let places = [
            coordinate(x, whole).wrapping_add(more(plane == 0 && block & 1 == 1)),
            coordinate(y, whole).wrapping_add(more(plane == 0 && block & 2 == 2)),
        ];
        let Shape { across, down, .. } = self.state.shape;
        let is_new = self.task.film.profile == Profile::Advanced;
        let mut to = [0; 2];
        for (((to, at), by), most) in
            to.iter_mut().zip(places).zip([across_by, down_by]).zip([across, down])
        {
            let mut at = at.wrapping_add(by.wrapping_shr(2));
            if !is_new {
                // (Beyond that all would be the same, if there were not some samples more to make one of.)
                at = at.max(whole.wrapping_neg()).min(coordinate(most, whole));
            }
            *to = at.wrapping_mul(4).wrapping_add(by & 3);
        }
        let seen = Place { x: to[0], y: to[1], lines: size };
        let put = Put { less: self.task.told.rounds.into(), mix: source.mix };
        let (samples, step) = self.frame.block(block, (x, y));
        match (which, plane == 0 && !self.task.told.mode.is_plain) {
            (Which::All, true) => fine::<16, 19>(view, seen, samples, step, put),
            (Which::All, false) => plain::<16>(view, seen, samples, step, put),
            (Which::Block(_), true) => fine::<8, 11>(view, seen, samples, step, put),
            (Which::Block(_), false) => plain::<8>(view, seen, samples, step, put),
        }
    }
}

/// How the blocks of a macroblock are cut, as it says it itself: of those after the first each may say its own.
struct Cutting {
    of: Option<u8>,
    is_first: bool,
}

/// All of the brightness of a macroblock, or one of its blocks.
#[derive(Clone, Copy)]
pub(crate) enum Which {
    All,
    Block(usize),
}

fn coordinate(own: usize, by: i32) -> i32 {
    i32::try_from(own).unwrap_or(0).wrapping_mul(by)
}

fn place(x: usize, y: usize, by: i32) -> [i32; 2] {
    [coordinate(x, by), coordinate(y, by)]
}

fn low_u8(own: usize) -> u8 {
    u8::try_from(own).unwrap_or(0)
}

/// What the first number of a block is multiplied with (§8.1.3.3).
fn first_step(scale: u8) -> i32 {
    match scale {
        0..=2 => i32::from(scale).wrapping_mul(2),
        3 | 4 => 8,
        _ => i32::from(scale).wrapping_shr(1).wrapping_add(6),
    }
}

/// A number that was multiplied with one step, as it is with another (§8.1.3.9). The standard's table 74 is 2^18 divided by each step.
fn scaled(own: i32, step: i32) -> i32 {
    let step = step.max(1);
    let part = (1i32 << 18).wrapping_add(step.wrapping_shr(1)).checked_div(step).unwrap_or(0);
    let own = i64::from(own).wrapping_mul(part.into()).wrapping_add(1 << 17);
    i32::try_from(own.wrapping_shr(18)).unwrap_or(0)
}

/// Makes two macroblocks smooth where they meet of which one has the lines of each field in blocks of their own, and the other has not:
/// lines meet that are beside each other in the picture. (§10.9.2 doesn't say so, and §10.5 can be read otherwise; `FFmpeg` has it so.)
fn crossed(left: &mut [Block; 6], right: &mut [Block; 6], is_left: bool) {
    let place = |y: usize, by_lines: bool| {
        if by_lines { (y & 1 == 1, y.wrapping_shr(1)) } else { (y > 7, y & 7) }
    };
    for y in 0..16usize {
        let (is_low, own) = place(y, is_left);
        let from = left.get_mut(if is_low { 3 } else { 1 }).and_then(|block| block.get_mut(own));
        let (is_low, own) = place(y, !is_left);
        let to = right.get_mut(if is_low { 2 } else { 0 }).and_then(|block| block.get_mut(own));
        if let (Some([.., a, b]), Some([c, d, ..])) = (from, to) {
            [*a, *b, *c, *d] = smooth([*a, *b, *c, *d], y & 1 == 1);
        }
    }
}

impl Own {
    /// Whether all lines of a block are odd ones of the picture, or all even ones: if it has one field only.
    fn turn(&self, block: usize) -> Option<bool> {
        (self.by_lines && block < 4).then_some(block > 1)
    }
}

impl Reader<'_, '_> {
    /// The motion of colours, without quarters of a sample if the film has it so. (`FFmpeg` rounds the second of two motions away from
    /// zero, and the one motion of a macroblock to the other field after it is shifted by half a line; not so that of four motions.)
    pub(crate) fn rounded(&self, own: [i16; 2], mix: bool, shift: i16) -> [i16; 2] {
        if !self.task.film.is_coarse {
            own
        } else if crate::is_strict() {
            coarse(own)
        } else {
            let [x, y] = own;
            let own = [x, y.wrapping_add(shift)];
            let more = own.map(|own| own.wrapping_add((own & 1).wrapping_mul(own.signum())));
            let [x, y] = if mix { more } else { coarse(own) };
            [x, y.wrapping_sub(shift)]
        }
    }
}
