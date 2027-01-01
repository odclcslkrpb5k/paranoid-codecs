//! Vectors that are not told, in pictures that are made of two others (§8.4.1.2).

use crate::Error;
use crate::grid::{Motion, UNUSED};
use crate::header::Lines;
use crate::slice::Setting;
use crate::split;
use crate::vectors::Around;

/// The first picture of the second list, whose vectors are taken.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Beside<'a> {
    pub(crate) motion: &'a [Motion],
    /// Its two fields are pictures of their own.
    pub(crate) is_apart: bool,
}

/// How the vector of another picture is of lines of another kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scale {
    Same,
    /// It is of a frame, and is needed for a field; or the other way round.
    ToField,
    ToFrame,
}

/// The vectors of a macroblock: of its four quarters, those that are asked for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Direct {
    refs: [[i8; 4]; 2],
    vectors: [[[i16; 2]; 16]; 2],
}

/// When a picture is shown, or the first of its two fields.
pub(crate) fn when(order: [i32; 2], lines: Lines) -> i32 {
    match lines {
        Lines::All => order[0].min(order[1]),
        Lines::Upper => order[0],
        Lines::Lower => order[1],
    }
}

/// How far apart two are, of 256 parts, in which a third is after the first: §8.4.1.2.3, `DistScaleFactor`. `None` if they are not.
pub(crate) fn share(now: i32, first: i32, second: i32) -> Option<i32> {
    let far = |to: i32, from: i32| to.wrapping_sub(from).clamp(-128, 127);
    let (part, all) = (far(now, first), far(second, first));
    let half = all.wrapping_div(2).wrapping_abs();
    let by = half.wrapping_add(16384).checked_div(all)?;
    Some(part.wrapping_mul(by).wrapping_add(32).wrapping_shr(6).clamp(-1024, 1023))
}

/// What is taken of the other picture for a square: the number of a picture there and which it is, and the vector to it.
struct Taken {
    which: i8,
    who: u32,
    vector: [i16; 2],
}

/// Where the macroblock at hand is.
#[derive(Clone, Copy)]
struct Place<'a> {
    beside: Beside<'a>,
    across: usize,
    at: usize,
    lines: Lines,
    /// Which field is taken where the other picture is of fields.
    field: usize,
}

impl Place<'_> {
    /// The square of a quarter's outer corner, or, if vectors are not coarse, each (§8.4.1.2.1).
    fn take(&self, quarter: usize, spot: usize) -> (Taken, Scale) {
        let across = self.across.max(1);
        let (_, row) = split(self.at, across);
        let upper = self.at.wrapping_sub((row & 1).wrapping_mul(across));
        // (Of two fields each block is of one: also where the second is read, and is not there yet.)
        let other =
            self.beside.is_apart || self.beside.motion.get(self.at).is_some_and(|own| own.is_field);
        let (x, y) = (spot & 3, spot.wrapping_shr(2));
        let below = quarter.wrapping_shr(1);
        let of = |lower: usize| upper.wrapping_add(lower.wrapping_mul(across));
        let (at, y, scale) = match (self.lines != Lines::All, other) {
            (false, false) => (self.at, y, Scale::Same),
            (true, true) => (of(self.field), y, Scale::Same),
            (true, false) => (of(below), y.wrapping_mul(2) & 3, Scale::ToField),
            (false, true) => {
                let y = (row & 1).wrapping_mul(2).wrapping_add(below);
                (of(self.field), y, Scale::ToFrame)
            }
        };
        let none = Taken { which: UNUSED, who: 0, vector: [0; 2] };
        let Some(own) = self.beside.motion.get(at) else { return (none, scale) };
        let quarter = (y & 2) | x.wrapping_shr(1);
        let spot = y.wrapping_mul(4).wrapping_add(x);
        for ((refs, who), vectors) in own.refs.iter().zip(&own.who).zip(&own.vectors) {
            let which = refs.get(quarter).copied().unwrap_or(UNUSED);
            if which >= 0 {
                let who = who.get(quarter).copied().unwrap_or(0);
                let vector = vectors.get(spot).copied().unwrap_or_default();
                return (Taken { which, who, vector }, scale);
            }
        }
        (none, scale)
    }
}

impl Direct {
    pub(crate) fn new(
        set: &Setting<'_>,
        around: &[Around; 2],
        at: usize,
        lines: Lines,
        is_field: bool,
    ) -> Result<Self, Error> {
        let missing = Error::Corrupt("a picture whose vectors are not there");
        let beside = set.beside.ok_or(missing)?;
        let other = set.lists[1].first().ok_or(missing)?;
        let field = match (is_field, set.slice.lines) {
            // A macroblock of a field in a frame: the same field of the other.
            (true, _) => usize::from(lines == Lines::Lower),
            // A field: the one that was chosen, if it is a picture of its own.
            (false, Lines::Upper | Lines::Lower) => {
                let own = if beside.is_apart { other.lines } else { lines };
                usize::from(own == Lines::Lower)
            }
            // A frame: the nearer one of the two.
            (false, Lines::All) => {
                let now = when(set.order, Lines::All);
                let [upper, lower] = other.order.map(|own| own.abs_diff(now));
                usize::from(upper >= lower)
            }
        };
        let place = Place { beside, across: set.layout.across, at, lines, field };
        Ok(if set.slice.is_spatial {
            Self::near(set, around, place, other.is_long)
        } else {
            Self::between(set, place)
        })
    }

    /// The squares of 4 by 4 of a quarter, each with the one it takes its vector from.
    fn spots(is_coarse: bool, quarter: usize) -> [(usize, usize); 4] {
        let first = (quarter & 1).wrapping_mul(2).wrapping_add((quarter & 2).wrapping_mul(4));
        let corner = (quarter & 1).wrapping_mul(3).wrapping_add((quarter & 2).wrapping_mul(6));
        [0, 1, 4, 5].map(|by| {
            let own = first.wrapping_add(by);
            (own, if is_coarse { corner } else { own })
        })
    }

    /// By the vectors next to the macroblock, and none where the other picture stands still (§8.4.1.2.2).
    fn near(set: &Setting<'_>, around: &[Around; 2], place: Place<'_>, is_long: bool) -> Self {
        let mut own = Self { refs: [[UNUSED; 4]; 2], vectors: [[[0; 2]; 16]; 2] };
        // (Those that are not there are below 0, and so the largest.)
        let least = around.each_ref().map(|own| {
            let refs = own.next(0, 0, 4).map(|own| own.0.cast_unsigned());
            refs[0].min(refs[1]).min(refs[2]).cast_signed().max(UNUSED)
        });
        if least == [UNUSED; 2] {
            own.refs = [[0; 4]; 2];
            return own;
        }
        own.refs = least.map(|own| [own; 4]);
        let mut guesses = [[0; 2]; 2];
        for ((guess, around), which) in guesses.iter_mut().zip(around).zip(least) {
            if which >= 0 {
                *guess = around.guess(0, 0, 4, which);
            }
        }
        for quarter in 0..4 {
            for (spot, from) in Self::spots(set.sequence.is_coarse, quarter) {
                let is_still = !is_long && least.contains(&0) && {
                    let (taken, _) = place.take(quarter, from);
                    let is_small = |own: &i16| (-1..=1).contains(own);
                    taken.which == 0 && taken.vector.iter().all(is_small)
                };
                for ((vectors, guess), which) in own.vectors.iter_mut().zip(guesses).zip(least) {
                    if let Some(to) = vectors.get_mut(spot).filter(|_| which > 0 || !is_still) {
                        *to = guess;
                    }
                }
            }
        }
        own
    }

    /// By the way from the picture that the other one is made of to that one (§8.4.1.2.3).
    fn between(set: &Setting<'_>, place: Place<'_>) -> Self {
        let mut own = Self { refs: [[0; 4]; 2], vectors: [[[0; 2]; 16]; 2] };
        let lines = place.lines;
        let now = when(set.order, lines);
        let second = set.other(1, 0, lines);
        for quarter in 0..4 {
            for (spot, from) in Self::spots(set.sequence.is_coarse, quarter) {
                let (taken, scale) = place.take(quarter, from);
                let which = if taken.which < 0 { 0 } else { first(set, &taken, lines, scale) };
                if let Some(to) = own.refs[0].get_mut(quarter) {
                    *to = which;
                }
                let [x, y] = taken.vector;
                let y = match scale {
                    Scale::Same => y,
                    Scale::ToField => y.wrapping_div(2),
                    Scale::ToFrame => y.wrapping_mul(2),
                };
                let part = set.other(0, which, lines).zip(second).and_then(|(first, second)| {
                    let when = |own: crate::slice::Other| when(own.order, own.lines);
                    share(now, when(first), when(second)).filter(|_| !first.is_long)
                });
                let [first, second] = &mut own.vectors;
                let (Some(first), Some(second)) = (first.get_mut(spot), second.get_mut(spot))
                else {
                    continue;
                };
                *first = [x, y];
                if let Some(part) = part {
                    *first = [x, y].map(|own| {
                        let own = part.wrapping_mul(own.into()).wrapping_add(128).wrapping_shr(8);
                        i16::try_from(own).unwrap_or(0)
                    });
                    *second = [first[0].wrapping_sub(x), first[1].wrapping_sub(y)];
                }
            }
        }
        own
    }

    /// Writes down the quarters whose bits are set.
    pub(crate) fn put(&self, quarters: u8, motion: &mut Motion) {
        let lists = motion.refs.iter_mut().zip(&mut motion.vectors);
        for ((refs, vectors), (own, from)) in lists.zip(self.refs.iter().zip(&self.vectors)) {
            for (((to, own), at), bit) in refs.iter_mut().zip(own).zip(0..).zip([1u8, 2, 4, 8]) {
                if quarters & bit == 0 {
                    continue;
                }
                *to = *own;
                for (spot, _) in Self::spots(false, at) {
                    if let (Some(to), Some(own)) = (vectors.get_mut(spot), from.get(spot)) {
                        *to = *own;
                    }
                }
            }
        }
    }

    /// Notes a quarter for those that come after it.
    pub(crate) fn fill(
        &self,
        list: usize,
        quarter: usize,
        (x, y): (usize, usize),
        around: &mut Around,
    ) {
        let which = self.refs.get(list).and_then(|own| own.get(quarter)).copied();
        let which = which.unwrap_or(UNUSED);
        for (spot, _) in Self::spots(false, quarter) {
            let vector = self.vectors.get(list).and_then(|own| own.get(spot)).copied();
            let place = (spot & 3, spot.wrapping_shr(2));
            debug_assert!(place.0 >= x && place.1 >= y, "it is of this quarter");
            around.fill(place, (1, 1), (which, vector.unwrap_or_default()));
        }
    }
}

/// The number that a picture has in the first list, which another one is made of (`MapColToList0`).
fn first(set: &Setting<'_>, taken: &Taken, lines: Lines, scale: Scale) -> i8 {
    let frame = usize::try_from(taken.who.wrapping_shr(2)).unwrap_or(0);
    let of = match taken.who & 3 {
        1 => Lines::Upper,
        2 => Lines::Lower,
        _ => Lines::All,
    };
    let find = |lines: Lines| {
        let mut all = set.lists[0].iter();
        let at = all.position(|own| own.frame == frame && own.lines == lines);
        at.and_then(|at| i8::try_from(at).ok()).unwrap_or(0)
    };
    if set.slice.lines != Lines::All {
        return find(if scale == Scale::Same { of } else { lines });
    }
    let own = find(Lines::All);
    if lines == Lines::All {
        return own;
    }
    let is_other = scale == Scale::Same && of != lines;
    own.wrapping_mul(2).wrapping_add(is_other.into())
}
