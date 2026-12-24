//! Whole numbers predicted from those round them, a tree saying how, and transforms to undo after (Annex H).
#![expect(clippy::many_single_char_names, reason = "places in a small square, or X, Y and B")]

use crate::bits::Bits;
use crate::entropy::{Coding, Numbers};
use crate::num::{at, long, rem, signed, size, wrapped};
use crate::{Error, Work, many, push};
use std::num::Wrapping;

/// Numbers on the way have 64 bits, and go round.
type Long = Wrapping<i64>;

/// Work for a number, with what is predicted for it; for each step in the tree; and to undo a transform of one.
const NUMBER_WORK: u64 = 30;
const STEP_WORK: u64 = 2;
const UNDO_WORK: u64 = 8;
/// Where a tree asks for one property only, its leaves are put in a table by it, from this much less than 0 to as much more.
const REACH: i32 = 1024;
/// The property that is what the two next to a number make of it with the corner between them.
const SLOPE: u16 = 9;
/// Steps that are taken before they are paid for.
const STEPS: u64 = 1 << 16;
/// The most channels there may be at a time. (Squeezes make thirty of one, and there are 67 at most.)
const CHANNELS: usize = 4096;
/// Properties there are always: which channel and group, where, and what is near. Then come four for each channel before.
const PROPERTIES: usize = 16;
/// The one that is how wrong the weighing predictor was.
const WRONG: u16 = 15;
/// That predictor.
const WEIGHED: u32 = 6;

const fn bad(what: &'static str) -> Error {
    Error::Corrupt(what)
}

fn whole(v: i32) -> Long {
    Wrapping(v.into())
}

/// The 32 bits that are kept of a number.
fn kept(v: Long) -> i32 {
    wrapped(v.0)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) w: usize,
    pub(crate) h: usize,
    /// How often it was halved across and down; none for a palette.
    pub(crate) halved: Option<(u32, u32)>,
}

impl Shape {
    pub(crate) fn count(self) -> usize {
        self.w.saturating_mul(self.h)
    }

    fn is_larger(self, side: usize) -> bool {
        self.w > side || self.h > side
    }
}

#[derive(Debug, Default)]
pub(crate) struct Channel {
    pub(crate) shape: Shape,
    /// Nothing until it is read.
    pub(crate) data: Vec<i32>,
}

impl Channel {
    pub(crate) fn new(w: usize, h: usize, halved: (u32, u32)) -> Self {
        Self { shape: Shape { w, h, halved: Some(halved) }, data: Vec::new() }
    }

    pub(crate) fn fill(&mut self) -> Result<(), Error> {
        if self.data.is_empty() {
            self.data = many(self.shape.count(), 0)?;
        }
        Ok(())
    }

    pub(crate) fn row(&self, y: usize) -> &[i32] {
        let from = self.data.get(y.saturating_mul(self.shape.w)..).unwrap_or_default();
        from.get(..self.shape.w).unwrap_or(from)
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Leaf {
    context: u32,
    predictor: u32,
    offset: i32,
    multiplier: u32,
}

#[derive(Clone, Copy, Debug)]
enum Node {
    /// A property and a number, and where to go if it is greater, and if not.
    Split(u16, i32, u32, u32),
    Leaf(Leaf),
}

/// What says how each number is predicted, and what it is written with.
#[derive(Debug)]
pub(crate) struct Tree {
    nodes: Vec<Node>,
    coding: Coding,
}

impl Tree {
    pub(crate) fn read(bits: &mut Bits<'_>, most: usize) -> Result<Self, Error> {
        let coding = Coding::read(bits, 6)?;
        let mut numbers = Numbers::new(&coding, bits, 0)?;
        let (mut nodes, mut left, mut leaves) = (Vec::new(), 1u32, 0u32);
        while left > 0 {
            if nodes.len() > most {
                return Err(bad("a tree too large"));
            }
            bits.work.spend(NUMBER_WORK)?;
            left = left.wrapping_sub(1);
            let property = numbers.next(bits, 1)?;
            if property > 256 {
                return Err(bad("a property there is none of"));
            }
            if let Some(property) = property.checked_sub(1) {
                let v = signed(numbers.next(bits, 0)?);
                let here = u32::try_from(nodes.len()).unwrap_or(u32::MAX);
                let next = here.saturating_add(left).saturating_add(1);
                let property = u16::try_from(property).unwrap_or(u16::MAX);
                push(&mut nodes, Node::Split(property, v, next, next.saturating_add(1)))?;
                left = left.saturating_add(2);
                continue;
            }
            let predictor = numbers.next(bits, 2)?;
            let offset = signed(numbers.next(bits, 3)?);
            let shift = numbers.next(bits, 4)?;
            if predictor > 13 || shift > 30 {
                return Err(bad("a leaf of the tree"));
            }
            let times = numbers.next(bits, 5)?;
            if times >= (1u32 << 31).wrapping_shr(shift).wrapping_sub(1) {
                return Err(bad("a leaf of the tree"));
            }
            let multiplier = times.wrapping_add(1).wrapping_shl(shift);
            push(&mut nodes, Node::Leaf(Leaf { context: leaves, predictor, offset, multiplier }))?;
            leaves = leaves.saturating_add(1);
        }
        numbers.end()?;
        let coding = Coding::read(bits, size(leaves))?;
        Ok(Self { nodes, coding })
    }

    /// What is left of it for one channel of one group.
    fn cut(&self, work: &mut Work, known: [i32; 2]) -> Result<Cut, Error> {
        work.spend(long(self.nodes.len()).saturating_mul(STEP_WORK))?;
        let mut cut = Cut { nodes: Vec::new(), properties: PROPERTIES, weighs: false };
        // Where in the whole tree each node comes from; those after it are put after it.
        let find = |from: u32| {
            let mut at = from;
            loop {
                match self.nodes.get(size(at)) {
                    Some(&Node::Split(property @ (0 | 1), v, more, less)) => {
                        let own = crate::num::at(&known, usize::from(property));
                        at = if own > v { more } else { less };
                    }
                    Some(&node) => return node,
                    None => return Node::Leaf(Leaf::default()),
                }
            }
        };
        push(&mut cut.nodes, find(0))?;
        let mut i = 0usize;
        while let Some(&node) = cut.nodes.get(i) {
            match node {
                Node::Split(property, v, more, less) => {
                    let next = u32::try_from(cut.nodes.len()).unwrap_or(u32::MAX);
                    push(&mut cut.nodes, find(more))?;
                    push(&mut cut.nodes, find(less))?;
                    if let Some(slot) = cut.nodes.get_mut(i) {
                        *slot = Node::Split(property, v, next, next.saturating_add(1));
                    }
                    cut.properties = cut.properties.max(usize::from(property).saturating_add(1));
                    cut.weighs |= property == WRONG;
                }
                Node::Leaf(leaf) => cut.weighs |= leaf.predictor == WEIGHED,
            }
            i = i.wrapping_add(1);
        }
        Ok(cut)
    }
}

struct Cut {
    nodes: Vec<Node>,
    properties: usize,
    weighs: bool,
}

impl Cut {
    /// Leaves by the one property they are found by, if there is one only, and it is quick to know: as the fastest encoders
    /// have it.
    fn table(&self, work: &mut Work) -> Result<Option<(u16, Vec<Leaf>)>, Error> {
        let Some(&Node::Split(only @ (SLOPE | WRONG), ..)) = self.nodes.first() else {
            return Ok(None);
        };
        // (More than the last in the table is not to differ from it, nor less than the first.)
        let fits = |node: &Node| match *node {
            Node::Split(property, v, ..) => property == only && (-REACH..REACH - 1).contains(&v),
            Node::Leaf(_) => true,
        };
        if !self.nodes.iter().all(fits) {
            return Ok(None);
        }
        let mut leaves = Vec::new();
        for v in -REACH..REACH {
            let mut properties = [0i32; PROPERTIES];
            properties.iter_mut().skip(only.into()).take(1).for_each(|slot| *slot = v);
            let (leaf, steps) = self.find(&properties);
            work.spend(steps.saturating_mul(STEP_WORK).saturating_add(STEP_WORK))?;
            push(&mut leaves, leaf)?;
        }
        Ok(Some((only, leaves)))
    }

    /// The leaf for a number, and how many steps it took.
    #[inline]
    fn find(&self, properties: &[i32]) -> (Leaf, u64) {
        let (mut here, mut steps) = (0u32, 1u64);
        loop {
            match self.nodes.get(size(here)) {
                Some(&Node::Split(property, v, more, less)) => {
                    here = if at(properties, property) > v { more } else { less };
                    steps = steps.wrapping_add(1);
                }
                Some(&Node::Leaf(leaf)) => return (leaf, steps),
                None => return (Leaf::default(), steps),
            }
        }
    }
}

/// How the predictor that weighs four others does so.
#[derive(Clone, Copy, Debug)]
struct Weights {
    p1: Long,
    p2: Long,
    p3: [Long; 5],
    each: [u32; 4],
}

impl Default for Weights {
    fn default() -> Self {
        let p3 = [7, 7, 7, 0, 0].map(whole);
        Self { p1: whole(16), p2: whole(10), p3, each: [13, 12, 12, 12] }
    }
}

impl Weights {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let mut own = Self::default();
        if !bits.flag()? {
            for p in [&mut own.p1, &mut own.p2].into_iter().chain(&mut own.p3) {
                *p = whole(bits.read(5)?.cast_signed());
            }
            for one in &mut own.each {
                *one = bits.read(4)?;
            }
        }
        Ok(own)
    }
}

/// How wrong guesses were at a place: each of the four, and what was made of them.
#[derive(Clone, Copy, Debug, Default)]
struct Wrong {
    each: [u32; 4],
    error: i32,
}

/// A predictor that weighs four others by how right they were near by.
struct Weigher {
    weights: Weights,
    guesses: [Long; 4],
    guess: Long,
    /// The row above and this one, each with one more at its end.
    above: Vec<Wrong>,
    this: Vec<Wrong>,
}

/// 2^24 divided by 1, by 2...
const PARTS: [u32; 64] = {
    let mut parts = [1u32 << 24; 64];
    let mut i = 1u32;
    let mut rest: &mut [u32] = &mut parts;
    while let Some((slot, after)) = rest.split_first_mut() {
        if let Some(v) = (1u32 << 24).checked_div(i) {
            *slot = v;
        }
        i = i.wrapping_add(1);
        rest = after;
    }
    parts
};

impl Weigher {
    fn new(weights: Weights, w: usize) -> Result<Self, Error> {
        let row = || many(w.saturating_add(1), Wrong::default());
        let guesses = [Wrapping(0); 4];
        Ok(Self { weights, guesses, guess: Wrapping(0), above: row()?, this: row()? })
    }

    fn next_row(&mut self) {
        std::mem::swap(&mut self.above, &mut self.this);
    }

    /// The guess, and the largest error near by.
    #[inline]
    fn predict(&mut self, x: usize, w: usize, near: &Near) -> (Long, i32) {
        let over = at(&self.above, x);
        let right = if x.wrapping_add(1) < w { at(&self.above, x.wrapping_add(1)) } else { over };
        let (left, before) = match x.checked_sub(1) {
            Some(x) => (at(&self.above, x), at(&self.this, x).error),
            None => (over, 0),
        };
        let mut weights = [0u32; 4];
        let sums = over.each.iter().zip(right.each).zip(left.each);
        for ((weight, own), ((a, b), c)) in weights.iter_mut().zip(self.weights.each).zip(sums) {
            let sum = u64::from(a.wrapping_add(b).wrapping_add(c));
            let shift = sum.wrapping_add(1).ilog2().saturating_sub(5);
            let part = at(&PARTS, size(crate::num::low(sum.wrapping_shr(shift))));
            *weight = own.wrapping_mul(part).wrapping_shr(shift).wrapping_add(4);
        }
        let eights = |v: Long| v << 3;
        let (top, side) = (eights(near.top), eights(near.left));
        let (corner, upper) = (eights(near.top_left), eights(near.top_top));
        let next = eights(near.top_right);
        let (n, nw, ne) = (whole(over.error), whole(left.error), whole(right.error));
        let west = whole(before);
        let mut worst = before;
        for one in [over.error, left.error, right.error] {
            if one.unsigned_abs() > worst.unsigned_abs() {
                worst = one;
            }
        }
        let p = &self.weights;
        let [a, b, c, d, e] = p.p3;
        self.guesses = [
            side + next - top,
            top - (((n + west + ne) * p.p1) >> 5),
            side - (((n + west + nw) * p.p2) >> 5),
            top - ((nw * a + n * b + ne * c + (upper - top) * d + (corner - side) * e) >> 5),
        ];
        let sum = weights.iter().fold(0u32, |sum, w| sum.wrapping_add(*w));
        let shift = sum.checked_ilog2().unwrap_or(0).saturating_sub(4);
        let weights = weights.map(|w| w.wrapping_shr(shift));
        let total = weights.iter().fold(0u32, |sum, w| sum.wrapping_add(*w));
        let mut sum = Wrapping(i64::from(total.wrapping_shr(1))) - Wrapping(1);
        for (guess, w) in self.guesses.iter().zip(weights) {
            sum += guess * Wrapping(i64::from(w));
        }
        let part = at(&PARTS, size(total.wrapping_sub(1)));
        self.guess = (sum * Wrapping(i64::from(part))) >> 24;
        if ((n ^ west) | (n ^ nw)).0 <= 0 {
            let (least, most) = (side.min(next).min(top), side.max(next).max(top));
            self.guess = self.guess.max(least).min(most);
        }
        ((self.guess + Wrapping(3)) >> 3, worst)
    }

    #[inline]
    fn learn(&mut self, v: i32, x: usize) {
        let v = whole(v) << 3;
        let mut own = Wrong { error: kept(self.guess - v), ..Wrong::default() };
        let next = self.above.get_mut(x.wrapping_add(1));
        let mut by = [0u32; 4];
        for ((slot, by), guess) in own.each.iter_mut().zip(&mut by).zip(self.guesses) {
            let off = Wrapping((guess - v).0.wrapping_abs());
            *by = kept((off + Wrapping(3)) >> 3).cast_unsigned();
            *slot = *by;
        }
        if let Some(next) = next {
            next.each.iter_mut().zip(by).for_each(|(slot, by)| *slot = slot.wrapping_add(by));
        }
        if let Some(slot) = self.this.get_mut(x) {
            *slot = own;
        }
    }
}

/// The numbers round the one to come.
#[derive(Default)]
struct Near {
    left: Long,
    top: Long,
    top_left: Long,
    top_right: Long,
    left_left: Long,
    top_top: Long,
    top_right_right: Long,
}

impl Near {
    /// Of a row what is done, the row above it, and the one above that; none where there are none.
    #[inline]
    fn at(done: &[i32], above: &[i32], higher: &[i32]) -> Self {
        let x = done.len();
        let first = above.first().copied().unwrap_or(0);
        let (left_left, left) = match *done {
            [.., a, b] => (a, b),
            [b] => (b, b),
            [] => (first, first),
        };
        let get = |row: &[i32], x: usize, or: i32| row.get(x).copied().unwrap_or(or);
        let top = get(above, x, left);
        let top_left = x.checked_sub(1).map_or(left, |x| get(above, x, left));
        let top_right = get(above, x.wrapping_add(1), top);
        let top_right_right = get(above, x.wrapping_add(2), top_right);
        Self {
            left: whole(left),
            top: whole(top),
            top_left: whole(top_left),
            top_right: whole(top_right),
            left_left: whole(left_left),
            top_top: whole(get(higher, x, top)),
            top_right_right: whole(top_right_right),
        }
    }

    #[inline]
    fn predict(&self, predictor: u32, weighed: Long) -> Long {
        let mean = |a: Long, b: Long| half(a + b);
        match predictor {
            0 => Wrapping(0),
            1 => self.left,
            2 => self.top,
            3 => mean(self.left, self.top),
            4 => {
                // (How far the sum of both without the corner is from each is how far the corner is from the other.)
                let far = |v: Long| (v - self.top_left).0.unsigned_abs();
                if far(self.top) < far(self.left) { self.left } else { self.top }
            }
            5 => gradient(self.left, self.top, self.top_left),
            WEIGHED => weighed,
            7 => self.top_right,
            8 => self.top_left,
            9 => self.left_left,
            10 => mean(self.left, self.top_left),
            11 => mean(self.top_left, self.top),
            12 => mean(self.top, self.top_right),
            _ => {
                let sum = self.top * Wrapping(6) - self.top_top * Wrapping(2)
                    + self.left * Wrapping(7)
                    + self.left_left
                    + self.top_right_right
                    + self.top_right * Wrapping(3)
                    + Wrapping(8);
                Wrapping(sum.0.checked_div(16).unwrap_or(0))
            }
        }
    }
}

/// Half of a number, towards 0.
#[inline]
fn half(v: Long) -> Long {
    Wrapping(v.0.wrapping_sub(v.0.wrapping_shr(63)).wrapping_shr(1))
}

#[inline]
fn gradient(a: Long, b: Long, corner: Long) -> Long {
    let (least, most) = (a.min(b), a.max(b));
    if corner > most {
        least
    } else if corner < least {
        most
    } else {
        a + b - corner
    }
}

/// A row of a channel, and the two above it.
fn rows(data: &mut [i32], w: usize, y: usize) -> (&mut [i32], &[i32], &[i32]) {
    let (before, rest) = data.split_at_mut_checked(y.saturating_mul(w)).unwrap_or_default();
    let own = rest.get_mut(..w).unwrap_or_default();
    let mut above = before.rchunks(w.max(1));
    (own, above.next().unwrap_or_default(), above.next().unwrap_or_default())
}

/// What a channel is read with.
struct Reader<'r, 'c> {
    numbers: Numbers<'c>,
    tree: &'r Tree,
    weights: Weights,
    group: i32,
}

impl Reader<'_, '_> {
    /// Reads channel `index`, which those before it may help to foretell.
    fn channel(
        &mut self,
        bits: &mut Bits<'_>,
        index: usize,
        channels: &mut [Channel],
    ) -> Result<(), Error> {
        let Some((before, [own, ..])) = channels.split_at_mut_checked(index) else { return Ok(()) };
        let shape = own.shape;
        bits.work.spend(long(shape.count()).saturating_mul(NUMBER_WORK))?;
        own.fill()?;
        let number = i32::try_from(index).unwrap_or(i32::MAX);
        let cut = self.tree.cut(&mut bits.work, [number, self.group])?;
        let mut weigher = Weigher::new(self.weights, if cut.weighs { shape.w } else { 0 })?;
        if let Some(&Node::Leaf(leaf)) = cut.nodes.first() {
            return self.plain(bits, leaf, &mut own.data, shape, &mut weigher);
        }
        if shape.count() > size(REACH.unsigned_abs()) {
            match cut.table(&mut bits.work)? {
                Some((WRONG, leaves)) => {
                    return self.by_one::<true>(bits, &leaves, &mut own.data, shape, &mut weigher);
                }
                Some((_, leaves)) if !cut.weighs => {
                    return self.by_one::<false>(bits, &leaves, &mut own.data, shape, &mut weigher);
                }
                _ => {}
            }
        }
        let mut p = many(cut.properties, 0i32)?;
        // Channels of the same shape, the nearest first.
        let mut earlier = Vec::new();
        let most = cut.properties.saturating_sub(PROPERTIES).div_ceil(4);
        for c in before.iter().rev().filter(|c| c.shape == shape).take(most) {
            push(&mut earlier, c)?;
        }
        let mut steps = 0u64;
        for y in 0..shape.h {
            weigher.next_row();
            let (row, above, higher) = rows(&mut own.data, shape.w, y);
            let mut before = Wrapping(0);
            for x in 0..shape.w {
                let (done, rest) = row.split_at_mut_checked(x).unwrap_or_default();
                let Some(slot) = rest.first_mut() else { break };
                let near = Near::at(done, above, higher);
                let sum = near.left + near.top - near.top_left;
                let all = [
                    Wrapping(0),
                    Wrapping(0),
                    Wrapping(i64::try_from(y).unwrap_or(0)),
                    Wrapping(i64::try_from(x).unwrap_or(0)),
                    Wrapping(near.top.0.wrapping_abs()),
                    Wrapping(near.left.0.wrapping_abs()),
                    near.top,
                    near.left,
                    near.left - before,
                    sum,
                    near.left - near.top_left,
                    near.top_left - near.top,
                    near.top - near.top_right,
                    near.top - near.top_top,
                    near.left - near.left_left,
                ];
                before = whole(kept(sum));
                p.iter_mut().zip(all).for_each(|(slot, v)| *slot = kept(v));
                let mut guess = Wrapping(0);
                if cut.weighs {
                    let (own, worst) = weigher.predict(x, shape.w, &near);
                    guess = own;
                    p.iter_mut().skip(WRONG.into()).take(1).for_each(|slot| *slot = worst);
                }
                if !earlier.is_empty() {
                    let all = p.get_mut(PROPERTIES..).unwrap_or_default().chunks_mut(4);
                    for (slots, c) in all.zip(&earlier) {
                        slots.iter_mut().zip(of_earlier(c, x, y)).for_each(|(slot, v)| *slot = v);
                    }
                }
                let (leaf, more) = cut.find(&p);
                steps = steps.wrapping_add(more);
                if steps > STEPS {
                    bits.work.spend(steps.saturating_mul(STEP_WORK))?;
                    steps = 0;
                }
                let v = self.numbers.next(bits, size(leaf.context))?;
                let v = made(leaf, v, near.predict(leaf.predictor, guess));
                *slot = v;
                if cut.weighs {
                    weigher.learn(v, x);
                }
            }
        }
        bits.work.spend(steps.saturating_mul(STEP_WORK))
    }

    /// [`Self::channel`], where one property says how a number is foretold: how wrong the weighing predictor was, or
    /// what is made of those next to it (and nothing is weighed).
    fn by_one<const WEIGHS: bool>(
        &mut self,
        bits: &mut Bits<'_>,
        leaves: &[Leaf],
        data: &mut [i32],
        shape: Shape,
        weigher: &mut Weigher,
    ) -> Result<(), Error> {
        for y in 0..shape.h {
            let (row, above, higher) = rows(data, shape.w, y);
            weigher.next_row();
            for x in 0..shape.w {
                let (done, rest) = row.split_at_mut_checked(x).unwrap_or_default();
                let Some(slot) = rest.first_mut() else { break };
                let near = Near::at(done, above, higher);
                let (guess, property) = if WEIGHS {
                    weigher.predict(x, shape.w, &near)
                } else {
                    (Wrapping(0), kept(near.left + near.top - near.top_left))
                };
                let place = property.clamp(-REACH, REACH - 1).wrapping_add(REACH);
                let leaf = at(leaves, size(place.unsigned_abs()));
                let v = self.numbers.next(bits, size(leaf.context))?;
                *slot = made(leaf, v, near.predict(leaf.predictor, guess));
                if WEIGHS {
                    weigher.learn(*slot, x);
                }
            }
        }
        Ok(())
    }

    /// [`Self::channel`], where all numbers are foretold the same way.
    fn plain(
        &mut self,
        bits: &mut Bits<'_>,
        leaf: Leaf,
        data: &mut [i32],
        shape: Shape,
        weigher: &mut Weigher,
    ) -> Result<(), Error> {
        let context = size(leaf.context);
        if leaf.predictor == 0 {
            for slot in data {
                *slot = made(leaf, self.numbers.next(bits, context)?, Wrapping(0));
            }
            return Ok(());
        }
        for y in 0..shape.h {
            let (row, above, higher) = rows(data, shape.w, y);
            weigher.next_row();
            for x in 0..shape.w {
                let (done, rest) = row.split_at_mut_checked(x).unwrap_or_default();
                let Some(slot) = rest.first_mut() else { break };
                let near = Near::at(done, above, higher);
                let mut guess = Wrapping(0);
                if leaf.predictor == WEIGHED {
                    guess = weigher.predict(x, shape.w, &near).0;
                }
                let v = self.numbers.next(bits, context)?;
                *slot = made(leaf, v, near.predict(leaf.predictor, guess));
                if leaf.predictor == WEIGHED {
                    weigher.learn(*slot, x);
                }
            }
        }
        Ok(())
    }
}

/// A number of what is stored and what was foretold.
#[inline]
fn made(leaf: Leaf, v: u32, guess: Long) -> i32 {
    let times = Wrapping(i64::from(leaf.multiplier));
    kept(whole(signed(v)) * times + whole(leaf.offset) + guess)
}

/// Four properties of the same place in a channel before.
fn of_earlier(c: &Channel, x: usize, y: usize) -> [i32; 4] {
    let row = c.row(y);
    let above = y.checked_sub(1).map(|y| c.row(y));
    let v = whole(at(row, x));
    let side = x.checked_sub(1);
    let left = side.map_or(Wrapping(0), |x| whole(at(row, x)));
    let top = above.map_or(left, |above| whole(at(above, x)));
    let corner = above.zip(side).map_or(left, |(above, x)| whole(at(above, x)));
    let off = v - gradient(left, top, corner);
    [Wrapping(v.0.wrapping_abs()), v, Wrapping(off.0.wrapping_abs()), off].map(kept)
}

/// Channels of half as many numbers, and what is needed to make them whole again.
#[derive(Clone, Copy, Debug)]
struct Squeeze {
    across: bool,
    /// What is needed comes right after them, not at the end.
    near: bool,
    begin: usize,
    count: usize,
}

#[derive(Debug)]
enum Transform {
    Colours { begin: usize, kind: u32 },
    Palette { begin: usize, count: usize, colours: usize, deltas: usize, predictor: u32 },
    Squeeze(Vec<Squeeze>),
}

impl Transform {
    fn read(bits: &mut Bits<'_>) -> Result<Self, Error> {
        let begin = |bits: &mut Bits<'_>| {
            Ok::<_, Error>(size(bits.number([(3, 0), (6, 8), (10, 72), (13, 1096)])?))
        };
        Ok(match bits.read(2)? {
            0 => {
                let begin = begin(bits)?;
                let kind = bits.number([(0, 6), (2, 0), (4, 2), (6, 10)])?;
                if kind >= 42 {
                    return Err(bad("a transform there is none of"));
                }
                Self::Colours { begin, kind }
            }
            1 => {
                let begin = begin(bits)?;
                let count = size(bits.number([(0, 1), (0, 3), (0, 4), (13, 1)])?);
                let colours = size(bits.number([(8, 0), (10, 256), (12, 1280), (16, 5376)])?);
                let deltas = size(bits.number([(0, 0), (8, 1), (10, 257), (16, 1281)])?);
                let predictor = bits.read(4)?;
                if predictor > 13 {
                    return Err(bad("a predictor there is none of"));
                }
                Self::Palette { begin, count, colours, deltas, predictor }
            }
            2 => {
                let mut steps = Vec::new();
                for _ in 0..bits.number([(0, 0), (4, 1), (6, 9), (8, 41)])? {
                    let (across, near) = (bits.flag()?, bits.flag()?);
                    let begin = begin(bits)?;
                    let count = size(bits.number([(0, 1), (0, 2), (0, 3), (4, 4)])?);
                    push(&mut steps, Squeeze { across, near, begin, count })?;
                }
                Self::Squeeze(steps)
            }
            _ => return Err(bad("a transform there is none of")),
        })
    }
}

/// Channels of whole numbers, the first `meta` of them palettes, and the transforms still to undo.
#[derive(Debug, Default)]
pub(crate) struct Image {
    pub(crate) channels: Vec<Channel>,
    pub(crate) meta: usize,
    transforms: Vec<Transform>,
    weights: Weights,
    /// Bits of a sample.
    pub(crate) depth: u32,
}

impl Image {
    pub(crate) fn new(channels: Vec<Channel>, depth: u32) -> Self {
        Self { channels, depth, ..Self::default() }
    }

    /// Channels a transform is of, which are to be all alike.
    fn alike(&self, begin: usize, count: usize) -> Result<Shape, Error> {
        /// What is said of a file where a transform is of channels that are absent, or not alike.
        const NONE: Error = bad("a transform of channels there are none of");
        let end = begin.saturating_add(count);
        let group = self.channels.get(begin..end).ok_or(NONE)?;
        let first = group.first().ok_or(NONE)?.shape;
        if begin < self.meta && end > self.meta {
            return Err(NONE);
        }
        if group.iter().any(|c| c.shape != first) {
            return Err(bad("a transform of channels unlike"));
        }
        Ok(first)
    }

    /// Makes channels what they are before a transform is undone.
    fn prepare(&mut self, transform: &mut Transform) -> Result<(), Error> {
        match transform {
            Transform::Colours { begin, .. } => self.alike(*begin, 3).map(|_| ()),
            &mut Transform::Palette { begin, count, colours, deltas, .. } => {
                self.alike(begin, count)?;
                self.meta = if begin >= self.meta {
                    self.meta.saturating_add(1)
                } else {
                    self.meta.saturating_add(2).saturating_sub(count)
                };
                // (The first of them stays, for what is made of all.)
                let gone = begin.saturating_add(1)..begin.saturating_add(count);
                let mut place = 0usize;
                self.channels.retain(|_| {
                    let stays = !gone.contains(&place);
                    place = place.wrapping_add(1);
                    stays
                });
                let shape = Shape { w: colours.saturating_add(deltas), h: count, halved: None };
                insert(&mut self.channels, 0, Channel { shape, data: Vec::new() })
            }
            Transform::Squeeze(steps) => {
                if steps.is_empty() {
                    *steps = self.usual_squeezes()?;
                }
                for &step in &*steps {
                    self.squeeze(step)?;
                }
                Ok(())
            }
        }
    }

    fn squeeze(&mut self, s: Squeeze) -> Result<(), Error> {
        let end = s.begin.saturating_add(s.count);
        if end > self.channels.len() {
            return Err(bad("a transform of channels there are none of"));
        }
        if s.begin < self.meta {
            if end > self.meta || !s.near {
                return Err(bad("a palette squeezed with others"));
            }
            self.meta = self.meta.saturating_add(s.count);
        }
        let to = if s.near { end } else { self.channels.len() };
        for i in 0..s.count {
            let Some(c) = self.channels.get_mut(s.begin.saturating_add(i)) else { break };
            let mut own = c.shape;
            if own.count() == 0 || own.halved.is_some_and(|(x, y)| x.max(y) > 30) {
                return Err(bad("a squeeze too many"));
            }
            let mut rest = own;
            let once = |v: usize| (v.div_ceil(2), v / 2);
            if s.across {
                (own.w, rest.w) = once(own.w);
                own.halved = own.halved.map(|(x, y)| (x.wrapping_add(1), y));
            } else {
                (own.h, rest.h) = once(own.h);
                own.halved = own.halved.map(|(x, y)| (x, y.wrapping_add(1)));
            }
            rest.halved = own.halved;
            c.shape = own;
            let rest = Channel { shape: rest, data: Vec::new() };
            insert(&mut self.channels, to.saturating_add(i), rest)?;
        }
        Ok(())
    }

    /// Squeezes where none are named: until all fits in eight by eight.
    fn usual_squeezes(&self) -> Result<Vec<Squeeze>, Error> {
        let begin = self.meta;
        let group = self.channels.get(begin..).unwrap_or_default();
        let count = group.len();
        let Shape { mut w, mut h, .. } = group.first().ok_or(bad("a squeeze of nothing"))?.shape;
        let mut steps = Vec::new();
        if count > 2 && group.get(1).is_some_and(|c| (c.shape.w, c.shape.h) == (w, h)) {
            for across in [true, false] {
                let begin = begin.saturating_add(1);
                push(&mut steps, Squeeze { across, near: false, begin, count: 2 })?;
            }
        }
        let step = |across| Squeeze { across, near: true, begin, count };
        if w <= h && h > 8 {
            push(&mut steps, step(false))?;
            h = h.div_ceil(2);
        }
        while w > 8 || h > 8 {
            if w > 8 {
                push(&mut steps, step(true))?;
                w = w.div_ceil(2);
            }
            if h > 8 {
                push(&mut steps, step(false))?;
                h = h.div_ceil(2);
            }
        }
        Ok(steps)
    }

    /// Reads the channels, up to the first (after the palettes) that is larger than `largest` either way. What was read
    /// is there also if it is not all.
    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        global: Option<&Tree>,
        group: usize,
        largest: usize,
    ) -> Result<(), Error> {
        if self.channels.is_empty() {
            return Ok(());
        }
        let shared = bits.flag()?;
        self.weights = Weights::read(bits)?;
        let mut transforms = Vec::new();
        for _ in 0..bits.number([(0, 0), (0, 1), (4, 2), (8, 18)])? {
            push(&mut transforms, Transform::read(bits)?)?;
        }
        for t in transforms {
            let mut t = t;
            self.prepare(&mut t)?;
            push(&mut self.transforms, t)?;
        }
        let meta = self.meta;
        let too_large = (0usize..usize::MAX)
            .zip(&self.channels)
            .find(|(i, c)| *i >= meta && c.shape.is_larger(largest));
        let end = too_large.map_or(self.channels.len(), |(i, _)| i);
        let own = || self.channels.iter().take(end).map(|c| c.shape).filter(|s| s.count() > 0);
        let Some(row) = own().map(|s| s.w).max() else { return Ok(()) };
        let local;
        let tree = if shared {
            global.ok_or(bad("a tree that is not there"))?
        } else {
            let count = own().fold(0usize, |sum, s| sum.saturating_add(s.count()));
            local = Tree::read(bits, count.saturating_add(1024).min(1 << 20))?;
            &local
        };
        let numbers = Numbers::new(&tree.coding, bits, u32::try_from(row).unwrap_or(0))?;
        let group = i32::try_from(group).unwrap_or(i32::MAX);
        let mut reader = Reader { numbers, tree, weights: self.weights, group };
        for i in 0..end {
            if self.channels.get(i).is_some_and(|c| c.shape.count() > 0) {
                reader.channel(bits, i, &mut self.channels)?;
            }
        }
        reader.numbers.end()
    }

    /// Makes of the channels what they were before all transforms. Those that were not read are nothing.
    pub(crate) fn undo(&mut self, work: &mut Work) -> Result<(), Error> {
        for c in &mut self.channels {
            c.fill()?;
        }
        while let Some(t) = self.transforms.pop() {
            match t {
                Transform::Colours { begin, kind } => self.colours(work, begin, kind)?,
                Transform::Palette { begin, count, deltas, predictor, .. } => {
                    self.palette(work, (begin, count), deltas, predictor)?;
                }
                Transform::Squeeze(steps) => {
                    for s in steps.iter().rev() {
                        self.unsqueeze(work, *s)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn colours(&mut self, work: &mut Work, begin: usize, kind: u32) -> Result<(), Error> {
        let count = self.alike(begin, 3)?.count();
        work.spend(long(count).saturating_mul(UNDO_WORK))?;
        let own = self.channels.get_mut(begin..).unwrap_or_default();
        let [a, b, c, ..] = own else { return Ok(()) };
        let (order, kind) = (kind / 7, kind % 7);
        let half = |v: i32| v.wrapping_shr(1);
        for ((a, b), c) in a.data.iter_mut().zip(&mut b.data).zip(&mut c.data) {
            let (first, second, third) = (*a, *b, *c);
            (*a, *b, *c) = if kind == 6 {
                let light = first.wrapping_sub(half(third));
                let green = third.wrapping_add(light);
                let blue = light.wrapping_sub(half(second));
                (blue.wrapping_add(second), green, blue)
            } else {
                let third = if kind & 1 == 1 { third.wrapping_add(first) } else { third };
                let second = second.wrapping_add(match kind / 2 {
                    1 => first,
                    2 => half(first.wrapping_add(third)),
                    _ => 0,
                });
                (first, second, third)
            };
        }
        // Where each of the three goes.
        match order {
            1 => own.get_mut(..3).unwrap_or_default().rotate_right(1),
            2 => own.get_mut(..3).unwrap_or_default().rotate_left(1),
            3 => own.swap(1, 2),
            4 => own.swap(0, 1),
            5 => own.swap(0, 2),
            _ => {}
        }
        Ok(())
    }

    fn palette(
        &mut self,
        work: &mut Work,
        (begin, count): (usize, usize),
        deltas: usize,
        predictor: u32,
    ) -> Result<(), Error> {
        let Some(palette) = take(&mut self.channels, 0) else { return Ok(()) };
        self.meta = if begin.saturating_add(1) >= self.meta {
            self.meta.saturating_sub(1)
        } else {
            self.meta.saturating_add(count).saturating_sub(2)
        };
        // (Where it was before the palette was put first is where it is again.)
        let slot = self.channels.get_mut(begin).ok_or(bad("a palette of nothing"))?;
        let index = std::mem::take(slot);
        let shape = index.shape;
        let all = long(shape.count()).saturating_mul(long(count));
        work.spend(all.saturating_mul(UNDO_WORK))?;
        let foretold = deltas > 0 || predictor > 0;
        if foretold {
            work.spend(all.saturating_mul(NUMBER_WORK))?;
        }
        let depth = self.depth.min(24);
        let last = i32::try_from(palette.shape.w).unwrap_or(i32::MAX).saturating_sub(1).max(0);
        let deltas = i32::try_from(deltas).unwrap_or(i32::MAX);
        for c in 0..count {
            let own = palette.row(c);
            let mut out = Channel { shape, data: many(shape.count(), 0)? };
            if foretold {
                let weighs = predictor == WEIGHED;
                let mut weigher = Weigher::new(self.weights, if weighs { shape.w } else { 0 })?;
                for y in 0..shape.h {
                    weigher.next_row();
                    let (row, above, higher) = rows(&mut out.data, shape.w, y);
                    for (x, &which) in (0..shape.w).zip(index.row(y)) {
                        let (done, rest) = row.split_at_mut_checked(x).unwrap_or_default();
                        let near = Near::at(done, above, higher);
                        let mut guess = Wrapping(0);
                        if weighs {
                            guess = weigher.predict(x, shape.w, &near).0;
                        }
                        let mut v = whole(colour(own, which, c, depth));
                        if which < deltas {
                            v += near.predict(predictor, guess);
                        }
                        rest.iter_mut().take(1).for_each(|slot| *slot = kept(v));
                        if weighs {
                            weigher.learn(kept(v), x);
                        }
                    }
                }
            } else {
                for (slot, &which) in out.data.iter_mut().zip(&index.data) {
                    let which = if count == 1 { which.clamp(0, last) } else { which };
                    *slot = colour(own, which, c, depth);
                }
            }
            if c == 0 {
                self.channels
                    .iter_mut()
                    .skip(begin)
                    .take(1)
                    .for_each(|slot| std::mem::swap(slot, &mut out));
            } else {
                insert(&mut self.channels, begin.saturating_add(c), out)?;
            }
        }
        Ok(())
    }

    fn unsqueeze(&mut self, work: &mut Work, s: Squeeze) -> Result<(), Error> {
        let end = s.begin.saturating_add(s.count);
        let from = if s.near { end } else { self.channels.len().saturating_sub(s.count) };
        if s.begin < self.meta {
            self.meta = self.meta.saturating_sub(s.count);
        }
        for i in 0..s.count {
            // (Each that is taken brings the next to its place.)
            let Some(rest) = take(&mut self.channels, from) else { break };
            let Some(c) = self.channels.get_mut(s.begin.saturating_add(i)) else { break };
            let mut shape = c.shape;
            if s.across {
                shape.w = shape.w.saturating_add(rest.shape.w);
                shape.halved = shape.halved.map(|(x, y)| (x.saturating_sub(1), y));
            } else {
                shape.h = shape.h.saturating_add(rest.shape.h);
                shape.halved = shape.halved.map(|(x, y)| (x, y.saturating_sub(1)));
            }
            work.spend(long(shape.count()).saturating_mul(UNDO_WORK))?;
            let mut data = many(shape.count(), 0)?;
            for y in 0..rest.shape.h.max(if s.across { shape.h } else { 0 }) {
                if s.across {
                    let start = y.saturating_mul(shape.w);
                    let out = data.get_mut(start..).unwrap_or_default();
                    widen(c.row(y), rest.row(y), out.get_mut(..shape.w).unwrap_or_default());
                } else {
                    let start = y.saturating_mul(shape.w).saturating_mul(2);
                    let (before, out) = data.split_at_mut_checked(start).unwrap_or_default();
                    let next = y.saturating_add(1);
                    let below = c.row(if next < c.shape.h { next } else { y });
                    let above = if y == 0 {
                        c.row(0)
                    } else {
                        before.get(before.len().saturating_sub(shape.w)..).unwrap_or_default()
                    };
                    heighten((c.row(y), rest.row(y)), above, below, out);
                }
            }
            if !s.across && shape.h % 2 == 1 {
                let start = data.len().saturating_sub(shape.w);
                let last = data.get_mut(start..).unwrap_or_default();
                let row = c.row(c.shape.h.saturating_sub(1));
                last.iter_mut().zip(row).for_each(|(slot, v)| *slot = *v);
            }
            *c = Channel { shape, data };
        }
        Ok(())
    }
}

fn insert(channels: &mut Vec<Channel>, place: usize, one: Channel) -> Result<(), Error> {
    if channels.len() >= CHANNELS || place > channels.len() {
        return Err(Error::Unsupported("so many channels"));
    }
    channels.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
    channels.insert(place, one);
    Ok(())
}

/// Takes one out: those after it come one nearer.
fn take(channels: &mut Vec<Channel>, place: usize) -> Option<Channel> {
    if place >= channels.len() {
        return None;
    }
    let mut one = Channel::default();
    for slot in channels.get_mut(place..)?.iter_mut().rev() {
        std::mem::swap(slot, &mut one);
    }
    channels.pop().map(|_| one)
}

/// A row of twice as many numbers.
fn widen(means: &[i32], rest: &[i32], out: &mut [i32]) {
    let mut before = means.first().copied().unwrap_or(0);
    let mut nexts = means.iter().skip(1);
    let (pairs, left) = out.as_chunks_mut::<2>();
    for ((pair, &mean), &rest) in pairs.iter_mut().zip(means).zip(rest) {
        let next = nexts.next().copied().unwrap_or(mean);
        let (a, b) = parted(mean, rest, before, next);
        *pair = [a, b];
        before = b;
    }
    if let ([slot], Some(&last)) = (left, means.last()) {
        *slot = last;
    }
}

/// Two rows of one.
fn heighten((means, rest): (&[i32], &[i32]), above: &[i32], below: &[i32], out: &mut [i32]) {
    let (first, second) = out.split_at_mut_checked(means.len()).unwrap_or_default();
    let near = above.iter().zip(below);
    let own = means.iter().zip(rest);
    for ((a, b), ((&mean, &rest), (&above, &below))) in
        first.iter_mut().zip(second).zip(own.zip(near))
    {
        (*a, *b) = parted(mean, rest, above, below);
    }
}

/// Two numbers of their mean and what is left of how they differ, and of those before and after.
#[inline]
fn parted(mean: i32, rest: i32, before: i32, next: i32) -> (i32, i32) {
    let [mean, rest, before, next] = [mean, rest, before, next].map(whole);
    let (two, three, four, six) = (Wrapping(2), Wrapping(3), Wrapping(4), Wrapping(6));
    let odd = |v: Long| v & Wrapping(1);
    let twelfth = |v: Long| Wrapping(v.0.checked_div(12).unwrap_or(0));
    let slope = before * four - next * three - mean;
    let (first, last) = ((before - mean) * two, (mean - next) * two);
    let mut by = Wrapping(0);
    if before >= mean && mean >= next {
        by = twelfth(slope + six);
        if by - odd(by) > first {
            by = first + Wrapping(1);
        }
        if by + odd(by) > last {
            by = last;
        }
    } else if before <= mean && mean <= next {
        by = twelfth(slope - six);
        if by + odd(by) < first {
            by = first - Wrapping(1);
        }
        if by - odd(by) < last {
            by = last;
        }
    }
    let by = rest + by;
    let a = mean + half(by);
    (kept(a), kept(a - by))
}

#[rustfmt::skip]
/// Steps between colours that a palette need not name.
const DELTAS: [[i16; 3]; 72] = [
    [0,0,0],[4,4,4],[11,0,0],[0,0,-13],[0,-12,0],[-10,-10,-10],[-18,-18,-18],[-27,-27,-27],[-18,-18,0],[0,0,-32],[-32,0,0],
    [-37,-37,-37],[0,-32,-32],[24,24,45],[50,50,50],[-45,-24,-24],[-24,-45,-45],[0,-24,-24],[-34,-34,0],[-24,0,-24],
    [-45,-45,-24],[64,64,64],[-32,0,-32],[0,-32,0],[-32,0,32],[-24,-45,-24],[45,24,45],[24,-24,-45],[-45,-24,24],[80,80,80],
    [64,0,0],[0,0,-64],[0,-64,-64],[-24,-24,45],[96,96,96],[64,64,0],[45,-24,-24],[34,-34,0],[112,112,112],[24,-45,-45],
    [45,45,-24],[0,-32,32],[24,-24,45],[0,96,96],[45,-24,24],[24,-45,-24],[-24,-45,24],[0,-64,0],[96,0,0],[128,128,128],
    [64,0,64],[144,144,144],[96,96,0],[-36,-36,36],[45,-24,-45],[45,-45,-24],[0,0,-96],[0,128,128],[0,96,0],[45,24,-45],
    [-128,0,0],[24,-45,24],[-45,24,-45],[64,0,-64],[64,-64,-64],[96,0,96],[45,-45,24],[24,45,-45],[64,64,-64],[128,128,0],
    [0,0,-128],[-24,45,-45],
];

/// One of the three (or more) numbers of a palette's colour. There are colours before the first and after the last too,
/// the same in all palettes.
#[inline]
fn colour(palette: &[i32], which: i32, c: usize, depth: u32) -> i32 {
    if let Ok(which) = usize::try_from(which) {
        let own = palette.get(which).copied();
        return own.unwrap_or_else(|| beyond(which.saturating_sub(palette.len()), c, depth));
    }
    let i = rem(size(which.unsigned_abs()).wrapping_sub(1), 143);
    let v = i32::from(at(&at(&DELTAS, i.div_ceil(2)), c));
    let v = if i % 2 == 1 { v } else { v.wrapping_neg() };
    v.wrapping_shl(depth.saturating_sub(8))
}

/// Colours after the last: a cube of four steps each way, then others of five.
fn beyond(over: usize, c: usize, depth: u32) -> i32 {
    let most = 1i64.wrapping_shl(depth).wrapping_sub(1);
    let part = |v: usize| {
        let v = i64::try_from(v).unwrap_or(0).wrapping_mul(most).wrapping_shr(2);
        wrapped(v)
    };
    match (over.checked_sub(64), c) {
        (_, 3..) => 0,
        (None, _) => {
            let step = over.wrapping_shr(u32::try_from(c).unwrap_or(0).wrapping_mul(2)) & 3;
            part(step).wrapping_add(1i32.wrapping_shl(depth.saturating_sub(3)))
        }
        (Some(over), 0) => part(over % 5),
        (Some(over), 1) => part(over / 5 % 5),
        (Some(over), _) => part(over / 25 % 5),
    }
}
