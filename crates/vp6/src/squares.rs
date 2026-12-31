//! What each square of a frame is made of: its kind, and how far away what it is guessed by lies (10 and 11).

use crate::bools::Bools;
use crate::header::ways;
use crate::set::{LONG_AT, SHORT_AT, SIGN_AT, SIZE_AT, Set};
use crate::{Error, at, many};

/// Across and down, in quarters of a sample.
pub(crate) type Vector = [i16; 2];

/// What a square is guessed by: nothing, the frame before, or the one that is kept.
pub(crate) const ALONE: u8 = 1;
/// See [`ALONE`].
pub(crate) const BEFORE: u8 = 2;
/// See [`ALONE`].
pub(crate) const KEPT: u8 = 3;

/// What each kind of square (table 4) is guessed by.
static FROM: [u8; 10] = [BEFORE, ALONE, BEFORE, BEFORE, BEFORE, KEPT, KEPT, BEFORE, KEPT, KEPT];

/// Some of those kinds: with no vector (which is what the one before the first counts as), with a new one, by the frame before and by the one that is kept, and with
/// one for each quarter.
const STILL: u8 = 0;
/// See [`STILL`].
const NEW: u8 = 2;
/// See [`STILL`].
const NEW_KEPT: u8 = 6;
/// See [`STILL`].
const FOUR: u8 = 7;

/// Which squares are asked for their vectors, one after the other: so many before it, and so many above.
static NEAR: [(isize, usize); 12] = [
    (0, 1),
    (-1, 0),
    (-1, 1),
    (1, 1),
    (0, 2),
    (-2, 0),
    (-2, 1),
    (-1, 2),
    (1, 2),
    (2, 1),
    (-2, 2),
    (2, 2),
];

/// What is kept of a square for those after it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Square {
    /// What it is guessed by; 0, if it was not read yet.
    from: u8,
    vector: Vector,
}

/// What is told of a square.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Told {
    pub(crate) from: u8,
    /// Of each quarter, and of both colours.
    pub(crate) vectors: [Vector; 5],
}

/// The first two vectors that squares near one have.
#[derive(Clone, Copy, Default)]
struct Two {
    own: [Vector; 2],
    count: usize,
    /// The first is of the square before or above: a new one is told by how far it is from that.
    is_beside: bool,
}

/// Those of squares that are guessed by the same.
fn near(squares: &[Square], (wide, x, y): (usize, usize, usize), from: u8) -> Two {
    let mut two = Two::default();
    for ((across, up), number) in NEAR.iter().zip(0usize..12) {
        let column = x.checked_add_signed(*across).filter(|own| *own < wide);
        let place =
            column.and_then(|own| Some(y.checked_sub(*up)?.wrapping_mul(wide).wrapping_add(own)));
        let Some(own) = place.and_then(|own| squares.get(own)) else { continue };
        if own.from != from || own.vector == [0, 0] || (two.count > 0 && own.vector == two.own[0]) {
            continue;
        }
        if two.count > 0 {
            two.own[1] = own.vector;
            two.count = 2;
            break;
        }
        two = Two { own: [own.vector, [0, 0]], count: 1, is_beside: number < 2 };
    }
    two
}

/// A new vector.
fn told(bits: &mut Bools<'_>, set: &Set, near: &Two) -> Vector {
    let mut own = if near.is_beside { near.own[0] } else { [0, 0] };
    for (own, axis) in own.iter_mut().zip(0usize..2) {
        let mut size = if bits.read(set.get(LONG_AT.wrapping_add(axis))) {
            let probs: [u8; 8] = set.some(SIZE_AT.wrapping_add(axis.wrapping_mul(8)));
            let mut all = 0i16;
            for bit in [0u32, 1, 2, 7, 6, 5, 4] {
                let prob = at(&probs, crate::size(bit));
                all |= i16::from(bits.read(prob)).wrapping_shl(bit);
            }
            // (A long one is 8 at the least.)
            if all < 16 || bits.read(probs[3]) { all | 8 } else { all }
        } else {
            let [half, low, a, b, high, c, d]: [u8; 7] =
                set.some(SHORT_AT.wrapping_add(axis.wrapping_mul(7)));
            // (Which half, which pair, and which of it.)
            let is_high = bits.read(half);
            let [pair, one, other] = if is_high { [high, c, d] } else { [low, a, b] };
            let is_upper = bits.read(pair);
            let last = bits.read(if is_upper { other } else { one });
            [is_high, is_upper, last]
                .iter()
                .fold(0i16, |own, one| own.wrapping_shl(1) | i16::from(*one))
        };
        if size != 0 && bits.read(set.get(SIGN_AT.wrapping_add(axis))) {
            size = size.wrapping_neg();
        }
        *own = own.wrapping_add(size);
    }
    own
}

/// The squares of a frame, as far as they were read.
pub(crate) struct Squares {
    all: Vec<Square>,
    wide: usize,
    /// How likely each choice is, for each way that vectors are near: two, none, or one.
    ways: [[[u8; 10]; 10]; 3],
    /// The kind of the last one.
    last: u8,
}

impl Squares {
    pub(crate) fn new(set: &Set, (wide, high): (usize, usize)) -> Result<Self, Error> {
        let all = many(wide.saturating_mul(high), Square::default())?;
        Ok(Self { all, wide, ways: [0, 1, 2].map(|way| ways(&set.kinds(way))), last: STILL })
    }

    /// Reads one that may be guessed by other frames.
    pub(crate) fn read(&mut self, bits: &mut Bools<'_>, set: &Set, (x, y): (usize, usize)) -> Told {
        let mut two = near(&self.all, (self.wide, x, y), BEFORE);
        let way = match two.count {
            0 => 1,
            1 => 2,
            _ => 0,
        };
        let kind = kind(bits, &at(&at(&self.ways, way), self.last.into()), self.last);
        self.last = kind;
        let from = at(&FROM, kind.into());
        let mut own = Told { from, vectors: [[0, 0]; 5] };
        if from == KEPT {
            two = near(&self.all, (self.wide, x, y), KEPT);
        }
        let mut one = [0, 0];
        match kind {
            FOUR => {
                let mut kinds = [0; 4];
                for own in &mut kinds {
                    *own = bits.number(2);
                }
                let mut sum = [0i16; 2];
                for (own, kind) in own.vectors.iter_mut().zip(kinds) {
                    *own = match kind {
                        0 => [0, 0],
                        1 => told(bits, set, &two),
                        2 => two.own[0],
                        _ => two.own[1],
                    };
                    sum = [sum[0].wrapping_add(own[0]), sum[1].wrapping_add(own[1])];
                    one = *own;
                }
                own.vectors[4] = sum.map(quarter);
            }
            NEW | NEW_KEPT => {
                one = told(bits, set, &two);
                own.vectors = [one; 5];
            }
            // (The nearest, the next, and the same of the frame that is kept.)
            3 | 8 => {
                one = two.own[0];
                own.vectors = [one; 5];
            }
            4 | 9 => {
                one = two.own[1];
                own.vectors = [one; 5];
            }
            _ => {}
        }
        let place = y.wrapping_mul(self.wide).wrapping_add(x);
        if let Some(to) = self.all.get_mut(place) {
            *to = Square { from, vector: one };
        }
        own
    }
}

/// A quarter of a sum of four, away from 0 where it is between two.
fn quarter(sum: i16) -> i16 {
    let size = sum.wrapping_abs().wrapping_add(2).wrapping_shr(2);
    if sum < 0 { size.wrapping_neg() } else { size }
}

/// Which kind a square is of (figure 10).
fn kind(bits: &mut Bools<'_>, probs: &[u8; 10], last: u8) -> u8 {
    let [same, root, plain, alone, still, nearest, anew, kept, kept_still, kept_nearest] = *probs;
    if bits.read(same) {
        return last;
    }
    let (prob, pair) = if bits.read(root) {
        if !bits.read(alone) {
            (anew, [ALONE, FOUR])
        } else if bits.read(kept) {
            (kept_nearest, [8, 9])
        } else {
            (kept_still, [5, NEW_KEPT])
        }
    } else if bits.read(plain) {
        (nearest, [3, 4])
    } else {
        (still, [STILL, NEW])
    };
    if bits.read(prob) { pair[1] } else { pair[0] }
}
