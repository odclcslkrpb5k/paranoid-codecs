//! How each square of a frame is made: guessed from those around it, or taken from another frame (11, 16, 17).

use crate::bools::Bools;
use crate::header::{Header, Set};
use crate::tables::{GUESSES, LATER_GUESSES, PART_SOURCES, PARTS, SOURCES, SPLITS, VECTOR};
use crate::{Error, at, many};

/// How far a block lies from where it is taken from, in eighths of a sample of light: always an even number.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Vector {
    pub(crate) x: i16,
    pub(crate) y: i16,
}

impl Vector {
    const NONE: Self = Self { x: 0, y: 0 };

    fn plus(self, other: Self) -> Self {
        Self { x: self.x.wrapping_add(other.x), y: self.y.wrapping_add(other.y) }
    }
}

/// How a square is made. The filter of edges goes by it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum How {
    /// Guessed as one.
    #[default]
    Whole,
    /// Each block of 4 by 4 guessed by itself.
    Small,
    /// As it was in the other frame.
    Still,
    /// With one vector.
    Moved,
    /// With several.
    Split,
}

/// How samples are guessed from those above and to the left.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Guess {
    #[default]
    Mean,
    /// The one above and the one to the left, less the one in the corner.
    Slope,
    Above,
    Left,
}

/// The numbers that guesses of small blocks have here, of which the first four are a square's too.
pub(crate) const SMALL_MEAN: u8 = 0;
pub(crate) const SMALL_SLOPE: u8 = 1;
pub(crate) const SMALL_ABOVE: u8 = 2;
pub(crate) const SMALL_LEFT: u8 = 3;
pub(crate) const DOWN_LEFT: u8 = 4;
pub(crate) const DOWN_RIGHT: u8 = 5;
pub(crate) const RIGHT_DOWN: u8 = 6;
pub(crate) const LEFT_DOWN: u8 = 7;
pub(crate) const DOWN_EAST: u8 = 8;

/// A square of 16 by 16 samples.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Square {
    /// Which of the frame's four parts it is of.
    pub(crate) part: u8,
    /// Nothing is left after the guess.
    pub(crate) is_empty: bool,
    pub(crate) how: How,
    /// Which frame it is made of, of the three from 1 on; 0 if of none.
    pub(crate) which: u8,
    pub(crate) light: Guess,
    pub(crate) colour: Guess,
    /// How each of its small blocks is guessed; if all are at once, what that would be of each.
    pub(crate) small: [u8; 16],
    /// Each one's vector.
    pub(crate) vectors: [Vector; 16],
}

/// What is beyond the edges.
static OUTSIDE: Square = Square {
    part: 0,
    is_empty: false,
    how: How::Whole,
    which: 0,
    light: Guess::Mean,
    colour: Guess::Mean,
    small: [SMALL_MEAN; 16],
    vectors: [Vector::NONE; 16],
};

impl Square {
    /// The vector that others go by: its last block's.
    fn vector(&self) -> Vector {
        self.vectors[15]
    }

    fn is_split(&self) -> bool {
        self.how == How::Split
    }
}

/// All squares of a frame.
pub(crate) struct Squares {
    pub(crate) all: Vec<Square>,
    /// None was missing.
    pub(crate) is_whole: bool,
}

/// How far a square's vector may lead out of the frame: a square and no more on each side.
#[derive(Clone, Copy)]
struct Bounds {
    left: i32,
    right: i32,
    up: i32,
    down: i32,
}

impl Bounds {
    fn hold(&self, own: Vector) -> Vector {
        let one = |own: i16, least: i32, most: i32| {
            i16::try_from(i32::from(own).max(least).min(most)).unwrap_or(own)
        };
        Vector { x: one(own.x, self.left, self.right), y: one(own.y, self.up, self.down) }
    }
}

/// Reads all squares of a frame. `parts` is which part each is of, where that is as in a frame before: none, if all are of the first.
pub(crate) fn read(
    head: &Header,
    set: &Set,
    mut bits: Bools<'_>,
    parts: Option<&[u8]>,
) -> Result<Squares, Error> {
    let (wide, high) = head.squares();
    let mut all = Vec::<Square>::new();
    all.try_reserve_exact(wide.saturating_mul(high)).map_err(|_e| Error::OutOfMemory)?;
    let mut is_whole = true;
    let told = head.segments.and_then(|own| own.told);
    for (y, x) in (0..high).flat_map(|y| (0..wide).map(move |x| (y, x))) {
        let here = y.wrapping_mul(wide).wrapping_add(x);
        let mut own = Square::default();
        if told.is_none() {
            own.part = parts.and_then(|parts| parts.get(here)).copied().unwrap_or(0);
        }
        if is_whole {
            let above = here.checked_sub(wide);
            let corner = if x > 0 { above.and_then(|own| own.checked_sub(1)) } else { None };
            let left = if x > 0 { here.checked_sub(1) } else { None };
            let [above, left, corner] = [above, left, corner]
                .map(|own| own.and_then(|own| all.get(own)).unwrap_or(&OUTSIDE));
            if let Some([a, b, c]) = told {
                own.part =
                    if bits.read(a) { 2 | u8::from(bits.read(c)) } else { bits.read(b).into() };
            }
            own.is_empty = head.filled.is_some_and(|chance| bits.read(chance));
            if head.key {
                key(&mut bits, &mut own, above, left);
            } else if bits.read(head.other) {
                let far = |own: usize, before: usize| {
                    let own = i32::try_from(own)
                        .unwrap_or(0)
                        .wrapping_sub_unsigned(u32::try_from(before).unwrap_or(0));
                    own.wrapping_mul(128)
                };
                let bounds = Bounds {
                    left: far(0, x).wrapping_sub(128),
                    right: far(wide, x),
                    up: far(0, y).wrapping_sub(128),
                    down: far(high, y),
                };
                moved(&mut bits, &mut own, (head, set), [above, left, corner], &bounds);
            } else {
                guessed(&mut bits, &mut own, set);
            }
            if bits.is_over() {
                // (What was read last was made of nothing.)
                is_whole = false;
                own = Square { part: own.part, ..Square::default() };
            }
        }
        if !is_whole {
            // It is as it was in the last frame, if there is one.
            own.is_empty = true;
            if !head.key {
                (own.how, own.which) = (How::Still, 1);
            }
        }
        all.push(own);
    }
    Ok(Squares { all, is_whole })
}

/// Which part each square is of.
pub(crate) fn parts(own: &Squares) -> Result<Vec<u8>, Error> {
    let mut all = many(own.all.len(), 0)?;
    for (to, own) in all.iter_mut().zip(&own.all) {
        *to = own.part;
    }
    Ok(all)
}

/// (11.5)
fn small(bits: &mut Bools<'_>, chances: &[u8; 9]) -> u8 {
    if !bits.read(chances[0]) {
        SMALL_MEAN
    } else if !bits.read(chances[1]) {
        SMALL_SLOPE
    } else if !bits.read(chances[2]) {
        SMALL_ABOVE
    } else if !bits.read(chances[3]) {
        if !bits.read(chances[4]) {
            SMALL_LEFT
        } else if !bits.read(chances[5]) {
            DOWN_RIGHT
        } else {
            RIGHT_DOWN
        }
    } else if !bits.read(chances[6]) {
        DOWN_LEFT
    } else if !bits.read(chances[7]) {
        LEFT_DOWN
    } else {
        DOWN_EAST.wrapping_add(u8::from(bits.read(chances[8])))
    }
}

/// (11.4)
fn colour(bits: &mut Bools<'_>, chances: [u8; 3]) -> Guess {
    if !bits.read(chances[0]) {
        Guess::Mean
    } else if !bits.read(chances[1]) {
        Guess::Above
    } else if bits.read(chances[2]) {
        Guess::Slope
    } else {
        Guess::Left
    }
}

/// A square of a frame that is made of no others (11.2, 11.3).
fn key(bits: &mut Bools<'_>, own: &mut Square, above: &Square, left: &Square) {
    if bits.read(145) {
        let (guess, number) = if bits.read(156) {
            if bits.read(128) { (Guess::Slope, SMALL_SLOPE) } else { (Guess::Left, SMALL_LEFT) }
        } else if bits.read(163) {
            (Guess::Above, SMALL_ABOVE)
        } else {
            (Guess::Mean, SMALL_MEAN)
        };
        (own.light, own.small) = (guess, [number; 16]);
    } else {
        own.how = How::Small;
        for i in 0..16usize {
            let (up, before) = around(i, &own.small, &above.small, &left.small);
            let chances = GUESSES.get(usize::from(up)).and_then(|all| all.get(usize::from(before)));
            let one = small(bits, chances.unwrap_or(&LATER_GUESSES));
            if let Some(slot) = own.small.get_mut(i) {
                *slot = one;
            }
        }
    }
    own.colour = colour(bits, [142, 114, 183]);
}

/// What is said of the small blocks above one and to the left of it, in its own square or in those beside it.
fn around<T: Copy + Default>(i: usize, own: &[T; 16], above: &[T; 16], left: &[T; 16]) -> (T, T) {
    let up = if i < 4 { at(above, i.wrapping_add(12)) } else { at(own, i.wrapping_sub(4)) };
    let before =
        if i.is_multiple_of(4) { at(left, i.wrapping_add(3)) } else { at(own, i.wrapping_sub(1)) };
    (up, before)
}

/// One that is guessed, in a frame that is made of others (16.1).
fn guessed(bits: &mut Bools<'_>, own: &mut Square, set: &Set) {
    let chances = set.light;
    if !bits.read(chances[0]) {
        own.light = Guess::Mean;
    } else if !bits.read(chances[1]) {
        own.light = if bits.read(chances[2]) { Guess::Left } else { Guess::Above };
    } else if !bits.read(chances[3]) {
        own.light = Guess::Slope;
    } else {
        own.how = How::Small;
        own.small = own.small.map(|_| small(bits, &LATER_GUESSES));
    }
    own.colour = colour(bits, set.colour);
}

/// One side of a vector (17.1).
fn side(bits: &mut Bools<'_>, chances: &[u8; VECTOR]) -> i16 {
    let mut read = |which: usize| i16::from(bits.read(at(chances, which)));
    let own = if read(0) == 0 {
        // Up to 7, as three decisions.
        let (first, from) = if read(2) == 0 { (0, 3) } else { (4, 6) };
        let second = read(from);
        let next = from.wrapping_add(1).wrapping_add(usize::from(second != 0));
        second.wrapping_mul(2).wrapping_add(first).wrapping_add(read(next))
    } else {
        let mut own = 0i16;
        // (The fourth bit is the last, as it has to be set if no higher one is.)
        for bit in [0u32, 1, 2, 9, 8, 7, 6, 5, 4] {
            own |= read(crate::size(bit).wrapping_add(9)).wrapping_shl(bit);
        }
        if own < 16 || read(12) == 1 { own.wrapping_add(8) } else { own }
    };
    let own = if own != 0 && read(1) == 1 { own.wrapping_neg() } else { own };
    own.wrapping_mul(2)
}

fn vector(bits: &mut Bools<'_>, set: &Set) -> Vector {
    let y = side(bits, &set.vectors[0]);
    Vector { x: side(bits, &set.vectors[1]), y }
}

/// The vectors of the squares above, to the left and between: the two that are most of them, the one that is best, and how much each has for
/// it (16.3).
fn near(around: [&Square; 3], later: [bool; 3], which: u8) -> ([Vector; 3], [usize; 4]) {
    let is_later =
        |which: u8| usize::from(which).checked_sub(1).is_some_and(|which| at(&later, which));
    let mut found = [Vector::NONE; 4];
    let mut counts = [0usize; 4];
    let mut last = 0usize;
    for (own, by) in around.into_iter().zip([2usize, 2, 1]) {
        if own.which == 0 {
            continue;
        }
        let mut vector = own.vector();
        let mut slot = 0;
        if vector != Vector::NONE {
            if is_later(own.which) != is_later(which) {
                vector = Vector { x: vector.x.wrapping_neg(), y: vector.y.wrapping_neg() };
            }
            // (The first there is a new one in any case, as it is not none.)
            if last == 0 || at(&found, last) != vector {
                last = last.wrapping_add(1);
                if let Some(to) = found.get_mut(last) {
                    *to = vector;
                }
            }
            slot = last;
        }
        if let Some(count) = counts.get_mut(slot) {
            *count = count.wrapping_add(by);
        }
    }
    // All three are there and the last is as the first.
    if counts[3] > 0 && found[3] == found[1] {
        counts[1] = counts[1].wrapping_add(1);
    }
    counts[3] = around
        .into_iter()
        .zip([2usize, 2, 1])
        .fold(0, |sum, (own, by)| if own.is_split() { sum.wrapping_add(by) } else { sum });
    if counts[2] > counts[1] {
        (counts[1], counts[2]) = (counts[2], counts[1]);
        (found[1], found[2]) = (found[2], found[1]);
    }
    let best = if counts[1] >= counts[0] { found[1] } else { Vector::NONE };
    ([found[1], found[2], best], counts)
}

/// One that is made of another frame (16.3).
fn moved(
    bits: &mut Bools<'_>,
    own: &mut Square,
    (head, set): (&Header, &Set),
    around: [&Square; 3],
    bounds: &Bounds,
) {
    own.which = if bits.read(head.which[0]) { 2 | u8::from(bits.read(head.which[1])) } else { 1 };
    let ([nearest, next, best], counts) = near(around, head.later, own.which);
    let mut read = |which: usize| {
        let count = at(&counts, which);
        bits.read(at(&SOURCES, count.min(5)).get(which).copied().unwrap_or(0))
    };
    own.how = How::Moved;
    let vector = if !read(0) {
        own.how = How::Still;
        Vector::NONE
    } else if !read(1) {
        bounds.hold(nearest)
    } else if !read(2) {
        bounds.hold(next)
    } else {
        let is_split = read(3);
        let best = bounds.hold(best);
        if is_split {
            own.how = How::Split;
            split(bits, own, set, [around[0], around[1]], best);
            return;
        }
        vector(bits, set).plus(best)
    };
    own.vectors = [vector; 16];
}

/// One in parts, each with a vector (16.4).
fn split(
    bits: &mut Bools<'_>,
    own: &mut Square,
    set: &Set,
    [above, left]: [&Square; 2],
    best: Vector,
) {
    let kind = if !bits.read(SPLITS[0]) {
        3
    } else if !bits.read(SPLITS[1]) {
        2
    } else {
        usize::from(bits.read(SPLITS[2]))
    };
    let parts = at(&PARTS, kind);
    let mut next = 0u8;
    for i in 0..16usize {
        // (Parts are numbered in the order of their first blocks.)
        if at(&parts, i) != next {
            continue;
        }
        let (up, before) = around(i, &own.vectors, &above.vectors, &left.vectors);
        let case = if up == before {
            if up == Vector::NONE { 4 } else { 3 }
        } else if up == Vector::NONE {
            2
        } else {
            usize::from(before == Vector::NONE)
        };
        let chances = at(&PART_SOURCES, case);
        let one = if !bits.read(chances[0]) {
            before
        } else if !bits.read(chances[1]) {
            up
        } else if !bits.read(chances[2]) {
            Vector::NONE
        } else {
            vector(bits, set).plus(best)
        };
        for (slot, part) in own.vectors.iter_mut().zip(parts) {
            if part == next {
                *slot = one;
            }
        }
        next = next.wrapping_add(1);
    }
}
