//! Macroblocks, one after the other.
#![expect(clippy::many_single_char_names, reason = "neighbours, and places")]

use super::Version;
use super::cut::{self, Cut};
use super::fine;
use super::frame::{Frame, Shape};
use super::head::{Head, three};
use super::tables as t;
use crate::bits::Bits;
use crate::motion::{Place, Put, plain};
use crate::tables::{
    Book, FIRST_ESCAPE, FIRSTS, PATTERNS_ALONE, SCAN_4X8, SCAN_8X4, SCAN_8X8, SCAN_ACROSS,
    SCAN_ALONE, SCAN_DOWN, SETS, Set, book,
};
use paranoid_dct as dct;
use std::sync::atomic::{AtomicBool, Ordering};

/// A macroblock cannot be read.
#[derive(Clone, Copy, Debug)]
pub(super) struct Broken;

/// What those beside a block that is made of nothing else need of it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Edge {
    /// Its first number, and those after it in the first row and in the first column: none of them multiplied yet.
    first: i32,
    row: [i16; 7],
    column: [i16; 7],
}

/// What is said of a macroblock.
#[derive(Clone, Copy, Debug)]
struct Said {
    is_alone: bool,
    /// Which of its blocks have numbers, the first the highest of six bits.
    pattern: u8,
    /// Their edges are told as differences to those beside them.
    has_edges: bool,
    /// Which codes they have: those of brightness in one made of nothing else, and all others.
    sets: [usize; 2],
    /// Whether first numbers are told as differences to samples above, and not on the left: of brightness, and of colour. None if they are not told so.
    by_samples: Option<[bool; 2]>,
    /// How its blocks are cut; nothing if each says it.
    cut: Option<Cut>,
}

/// How many bits zeros and numbers have that are written out.
type Lengths = (u32, u32);

/// Which of [`SETS`] is meant by a number that films have for it.
const ORDER: [usize; 3] = [0, 2, 3];

/// What a motion is that has no code.
const MOVE_ESCAPE: [i8; 2] = [-128; 2];
static MOVES: [Book<[i8; 2]>; 2] = [book(&t::MOVES_0, MOVE_ESCAPE), book(&t::MOVES_1, MOVE_ESCAPE)];
static KINDS: Book<u8> = book(&t::KINDS, 0);
/// Those of version 8.
static KINDS_EIGHT: [Book<u8>; 3] =
    [book(&t::KINDS_0, 0), book(&t::KINDS_1, 0), book(&t::KINDS_2, 0)];
/// Of the first two versions: of pictures made of others, and of those that are not.
static KINDS_FEW: [[Book<u8>; 2]; 2] = [
    [book(&t::KINDS_FIRST, 0), book(&t::COLOURS_FIRST, 0)],
    [book(&t::KINDS_SECOND, 0), book(&t::COLOURS_SECOND, 0)],
];
static MOVES_FEW: Book<i8> = book(&t::MOVES_FEW, 0);
static PATTERNS_LIGHT: Book<u8> = book(&t::PATTERNS_LIGHT, 0);
static SIZES: [Book<u8>; 2] = [book(&t::SIZES_LIGHT, 0), book(&t::SIZES_COLOUR, 0)];

/// Where the numbers of a block belong, rows for columns: as [`dct::samples`] wants them.
const fn turned(from: &[u8; 64]) -> [u8; 64] {
    let mut own = *from;
    let mut at = 0;
    #[expect(clippy::indexing_slicing, clippy::arithmetic_side_effects, reason = "when compiled")]
    while at < 64 {
        own[at] = (from[at] & 7) << 3 | from[at] >> 3;
        at += 1;
    }
    own
}

/// Where a number does not belong anywhere.
const NONE: u8 = 255;

/// The order of half a block, in which 32 numbers are all there are.
const fn short_scan(from: &[u8; 32]) -> [u8; 64] {
    let mut own = [NONE; 64];
    let mut at = 0;
    #[expect(clippy::indexing_slicing, clippy::arithmetic_side_effects, reason = "when compiled")]
    while at < 32 {
        own[at] = from[at];
        at += 1;
    }
    own
}

/// ISO/IEC 14496-2, figure 7-4, a row after the other: from corner to corner, mostly across, and mostly down.
const CORNERS: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];
/// The same figure.
const ACROSS: [u8; 64] = [
    0, 1, 2, 3, 8, 9, 16, 17, 10, 11, 4, 5, 6, 7, 15, 14, 13, 12, 19, 18, 24, 25, 32, 33, 26, 27,
    20, 21, 22, 23, 28, 29, 30, 31, 34, 35, 40, 41, 48, 49, 42, 43, 36, 37, 38, 39, 44, 45, 46, 47,
    50, 51, 56, 57, 58, 59, 52, 53, 54, 55, 60, 61, 62, 63,
];
/// The orders in which numbers come: of blocks made of others, of those made of nothing else, and of these if their edges are told as differences to
/// the block above, or to the one on the left; and of halves of blocks, 8 wide and 4 wide. First those of MS-MPEG4, and then those of Windows Media Video.
static SCANS: [[[u8; 64]; 6]; 2] = [
    // (Mostly down is mostly across with rows for columns.)
    [turned(&CORNERS), turned(&CORNERS), turned(&ACROSS), ACROSS, [NONE; 64], [NONE; 64]],
    [
        turned(&SCAN_8X8),
        turned(&SCAN_ALONE),
        turned(&SCAN_ACROSS),
        turned(&SCAN_DOWN),
        short_scan(&SCAN_8X4),
        short_scan(&SCAN_4X8),
    ],
];

/// A first number that is as if all samples were in the middle, 8 times as large as that.
const MIDDLE: i32 = 1024;

pub(super) struct Reader<'a, 'b> {
    pub(super) version: Version,
    pub(super) head: Head,
    pub(super) bits: Bits<'a>,
    pub(super) frame: &'b mut Frame,
    pub(super) past: Option<&'b Frame>,
    /// Of each macroblock what its blocks leave for others; none of those that are made of others.
    pub(super) edges: &'b mut [[Option<Edge>; 6]],
    pub(super) moves: &'b mut [[i16; 2]],
    /// Of each macroblock which of its blocks of brightness have numbers.
    pub(super) lights: &'b mut [[bool; 4]],
    /// The scale of each macroblock that is told, where edges are made smooth by it.
    pub(super) scales: &'a mut [u8],
    /// The first row of the slice.
    pub(super) top: usize,
    pub(super) lengths: Option<Lengths>,
    /// How wide and high the picture is, as it is seen.
    pub(super) size: (usize, usize),
    /// See [`super::head::Film`].
    pub(super) has_choice: bool,
    /// Macroblocks that are made of nothing else may have [`Said::by_samples`].
    pub(super) has_samples: bool,
    /// Of version 1 the last first numbers in this row, of brightness and of the two colours.
    pub(super) lasts: [Option<i32>; 3],
}

#[inline]
pub(super) fn short(own: i32) -> i16 {
    i16::try_from(own.clamp(-32768, 32767)).unwrap_or(0)
}

/// The place a macroblock's block of this size is moved from, by halves of a sample.
fn place_of((x, y): (usize, usize), size: usize, [right, down]: [i16; 2]) -> Place {
    let quarters = |own: usize, more: i16| {
        let own = i32::try_from(own.saturating_mul(size)).unwrap_or(0);
        own.wrapping_mul(4).wrapping_add(i32::from(more).wrapping_mul(2))
    };
    Place { x: quarters(x, right), y: quarters(y, down), lines: size }
}

/// Where the first sample of a macroblock's block is in its plane.
#[inline]
fn corner((x, y): (usize, usize), block: usize) -> (usize, usize) {
    if block < 4 {
        (
            x.saturating_mul(16).saturating_add((block & 1).wrapping_mul(8)),
            y.saturating_mul(16).saturating_add(block.wrapping_shr(1).wrapping_mul(8)),
        )
    } else {
        (x.saturating_mul(8), y.saturating_mul(8))
    }
}

/// How far a macroblock at `from` is moved, in parts of a sample, if it may begin no further out than `least` and `most`, and with no part of a
/// sample there.
fn kept(own: i32, parts: i32, from: i32, (least, most): (i32, i32)) -> i32 {
    let first = own.wrapping_div_euclid(parts).wrapping_add(from);
    if first < most && first > least {
        own
    } else {
        first.min(most).max(least).wrapping_sub(from).wrapping_mul(parts)
    }
}

/// The middle one of three.
#[inline]
fn middle(a: i16, b: i16, c: i16) -> i16 {
    a.min(b).max(a.max(b).min(c))
}

impl Reader<'_, '_> {
    /// Reads all macroblocks; and how many could be read.
    pub(super) fn read(&mut self, stop: &AtomicBool) -> usize {
        let Shape { across, down } = self.frame.shape;
        let mut count = 0usize;
        for y in 0..down {
            if stop.load(Ordering::Relaxed) {
                return count;
            }
            if y.checked_rem(self.head.lasting.rows).unwrap_or(0) == 0 {
                self.top = y;
            }
            self.lasts = [None; 3];
            for x in 0..across {
                #[cfg(test)]
                super::made::trace(self.bits.at());
                if self.macroblock((x, y), count).is_err() || self.bits.is_over() {
                    return count;
                }
                count = count.saturating_add(1);
            }
        }
        #[cfg(test)]
        super::made::trace(self.bits.at());
        count
    }

    fn macroblock(&mut self, place: (usize, usize), at: usize) -> Result<(), Broken> {
        let is_skipped = self.head.skips.get(at).copied().unwrap_or(false);
        if is_skipped || self.head.has_skips && self.bits.flag() {
            self.frame.copy(place, self.past.ok_or(Broken)?);
            return Ok(());
        }
        if let Some(to) = self.scales.get_mut(at) {
            *to = u8::try_from(self.head.scale).unwrap_or(0);
        }
        let mut said =
            if self.version < Version::Third { self.say_few()? } else { self.say(place, at)? };
        if !said.is_alone {
            let guess = self.guess(place, at);
            self.say_rest(&mut said);
            let vector = self.vector(guess)?;
            *self.moves.get_mut(at).ok_or(Broken)? = vector;
            if self.head.has_quarters {
                let [x, y] = vector;
                let is_more = (x | y) & 1 == 1 && self.bits.flag();
                self.predict_finely(place, vector, is_more)?;
            } else {
                self.predict(place, vector)?;
            }
        }
        for block in 0..6 {
            let has = said.pattern & 32u8.wrapping_shr(u32::try_from(block).unwrap_or(0)) > 0;
            if said.is_alone || has && said.cut == Some(Cut::Whole) {
                self.block(place, (at, block), &said, has)?;
            } else if has {
                self.halves(place, block, &said)?;
            }
        }
        Ok(())
    }

    /// What the first two versions say of a macroblock.
    fn say_few(&mut self) -> Result<Said, Broken> {
        let is_second = self.version == Version::Second;
        let kinds = KINDS_FEW.get(usize::from(is_second)).ok_or(Broken)?;
        let kind = kinds.get(usize::from(self.head.is_alone)).ok_or(Broken)?;
        let kind = kind.read(&mut self.bits).ok_or(Broken)?;
        let is_alone = self.head.is_alone || kind & 4 > 0;
        let has_edges = is_alone && is_second && self.bits.flag();
        let light = PATTERNS_LIGHT.read(&mut self.bits).ok_or(Broken)?;
        // (It says which have none, in version 1 where pictures are made of others; and in version 2 where a macroblock is, unless both blocks of
        // colour have some.)
        let is_turned = if is_second { !is_alone && kind & 3 != 3 } else { !self.head.is_alone };
        let light = if is_turned { light ^ 15 } else { light };
        let pattern = light.wrapping_shl(2) | kind & 3;
        Ok(Said {
            is_alone,
            pattern,
            has_edges,
            sets: [2, 2],
            by_samples: None,
            cut: Some(Cut::Whole),
        })
    }

    /// And the later ones.
    fn say(&mut self, place: (usize, usize), at: usize) -> Result<Said, Broken> {
        let (is_alone, pattern) = if self.head.is_alone {
            let own = PATTERNS_ALONE.read(&mut self.bits).ok_or(Broken)?;
            (true, self.pattern(place.0, at, own)?)
        } else {
            let kinds = if self.version == Version::Eight {
                KINDS_EIGHT.get(self.head.kinds).ok_or(Broken)?
            } else {
                &KINDS
            };
            let own = kinds.read(&mut self.bits).ok_or(Broken)?;
            (own & 64 == 0, own & 63)
        };
        let has_edges = is_alone && self.bits.flag();
        let by_samples = (is_alone && self.has_samples).then(|| match self.bits.ones(3) {
            0 => [false, false],
            1 => [true, false],
            2 => [false, true],
            _ => [true, true],
        });
        let mut said =
            Said { is_alone, pattern, has_edges, sets: [0, 0], by_samples, cut: Some(Cut::Whole) };
        if is_alone {
            self.say_sets(&mut said);
        }
        Ok(said)
    }

    /// Which codes the numbers of a macroblock have.
    fn say_sets(&mut self, said: &mut Said) {
        said.sets = match self.head.sets {
            Some(own) => own,
            None if said.pattern == 0 => [0, 0],
            None => [three(&mut self.bits); 2],
        };
    }

    /// What one that is moved says just before its motion.
    fn say_rest(&mut self, said: &mut Said) {
        if self.version < Version::Third {
            return;
        }
        self.say_sets(said);
        said.cut = self.head.cut;
        if said.cut.is_none() && said.pattern > 0 && !self.bits.flag() {
            said.cut = Some(Cut::of(three(&mut self.bits)));
        }
    }

    /// The macroblock above, if what it has counts: slices of Windows Media Video are apart only in their motions.
    fn above(&self, y: usize, at: usize) -> Option<usize> {
        let own = at.checked_sub(self.frame.shape.across);
        own.filter(|_| y > self.top || self.version >= Version::Seven)
    }

    /// Which blocks have numbers: of those of brightness it is told whether that is other than those beside them lead one to expect.
    fn pattern(&mut self, x: usize, at: usize, told: u8) -> Result<u8, Broken> {
        let of = |lights: &[[bool; 4]], at: Option<usize>, block: usize| {
            at.and_then(|at| lights.get(at)?.get(block).copied()).unwrap_or(false)
        };
        let left = at.checked_sub(1).filter(|_| x > 0);
        // (Also over the edge of a slice, as nothing else of version 3.)
        let above = at.checked_sub(self.frame.shape.across);
        let corner = above.and_then(|own| own.checked_sub(1)).filter(|_| x > 0);
        let mut own = [false; 4];
        for block in 0..4usize {
            let lights = &*self.lights;
            let [zero, one, two, _] = own;
            let (a, b, c) = match block {
                0 => (of(lights, corner, 3), of(lights, above, 2), of(lights, left, 1)),
                1 => (of(lights, above, 2), of(lights, above, 3), zero),
                2 => (of(lights, left, 1), zero, of(lights, left, 3)),
                _ => (zero, one, two),
            };
            let guess = if a == b { c } else { b };
            let bit = told & 32u8.wrapping_shr(u32::try_from(block).unwrap_or(0)) > 0;
            if let Some(to) = own.get_mut(block) {
                *to = bit != guess;
            }
        }
        *self.lights.get_mut(at).ok_or(Broken)? = own;
        let light = own.iter().fold(0u8, |all, own| all.wrapping_shl(1) | u8::from(*own));
        Ok(light.wrapping_shl(2) | told & 3)
    }

    /// What the motion of a macroblock is told as the difference to, in halves of a sample.
    fn guess(&mut self, (x, y): (usize, usize), at: usize) -> [i16; 2] {
        /// How far those on the left and above are apart, at least, if it is told which of them it is.
        const FAR: u16 = 8;
        let across = self.frame.shape.across;
        let of =
            |at: Option<usize>| at.and_then(|at| self.moves.get(at)).copied().unwrap_or_default();
        let left = of(at.checked_sub(1).filter(|_| x > 0));
        if y == self.top {
            return left;
        }
        let above = at.checked_sub(across);
        let beyond = above.and_then(|own| own.checked_add(1));
        let [e, f] = of(beyond.filter(|_| x.saturating_add(1) < across));
        let above = of(above);
        let ([a, b], [c, d]) = (left, above);
        if self.has_choice
            && !self.head.has_quarters
            && x > 0
            && a.abs_diff(c).max(b.abs_diff(d)) >= FAR
        {
            return if self.bits.flag() { above } else { left };
        }
        [middle(a, c, e), middle(b, d, f)]
    }

    /// The motion of a macroblock, in halves of a sample.
    fn vector(&mut self, guess: [i16; 2]) -> Result<[i16; 2], Broken> {
        let apart = if self.version < Version::Third {
            let mut one = || MOVES_FEW.read(&mut self.bits).ok_or(Broken).map(i16::from);
            [one()?, one()?]
        } else {
            let own = MOVES.get(self.head.moves).ok_or(Broken)?.read(&mut self.bits);
            match own.ok_or(Broken)? {
                MOVE_ESCAPE => [(); 2].map(|()| short(self.bits.number(6)).wrapping_sub(32)),
                own => own.map(i16::from),
            }
        };
        let [[a, b], [c, d]] = [guess, apart];
        Ok([a.wrapping_add(c), b.wrapping_add(d)].map(|own| match own {
            ..=-64 => own.wrapping_add(64),
            64.. => own.wrapping_sub(64),
            _ => own,
        }))
    }

    /// Makes a macroblock of another place of the last picture.
    fn predict(&mut self, (x, y): (usize, usize), vector: [i16; 2]) -> Result<(), Broken> {
        let past = self.past.ok_or(Broken)?;
        let put = Put { less: self.frame.is_less.into(), mix: false };
        let (to, step) = self.frame.at(0, (x.saturating_mul(16), y.saturating_mul(16)));
        plain::<16>(past.view(0), place_of((x, y), 16, vector), to, step, put);
        self.colours((x, y), vector)
    }

    /// Makes its colours of another place: half as far, and never at a place between two halves.
    fn colours(&mut self, (x, y): (usize, usize), vector: [i16; 2]) -> Result<(), Broken> {
        let past = self.past.ok_or(Broken)?;
        let put = Put { less: self.frame.is_less.into(), mix: false };
        let mut vector = vector.map(|own| own.wrapping_shr(1) | own & 1);
        if self.head.has_quarters {
            // (Their beginnings are kept near the picture too.)
            let ([right, down], (wide, high)) = (vector.map(i32::from), self.size);
            let half = |own: usize| i32::try_from(own.wrapping_shr(1)).unwrap_or(0);
            let from = |own: usize| i32::try_from(own.saturating_mul(8)).unwrap_or(0);
            vector = [
                kept(right, 2, from(x), (-8, half(wide))),
                kept(down, 2, from(y), (-8, half(high))),
            ]
            .map(short);
        }

        for plane in 1..3 {
            let (to, step) = self.frame.at(plane, (x.saturating_mul(8), y.saturating_mul(8)));
            plain::<8>(past.view(plane), place_of((x, y), 8, vector), to, step, put);
        }
        Ok(())
    }

    /// The same with quarters: `is_more` if it is one quarter further to the right than the motion says.
    fn predict_finely(
        &mut self,
        (x, y): (usize, usize),
        vector: [i16; 2],
        is_more: bool,
    ) -> Result<(), Broken> {
        let past = self.past.ok_or(Broken)?;
        let place = |own: usize, size: usize| i32::try_from(own.saturating_mul(size)).unwrap_or(0);
        let [right, down] = vector.map(i32::from);
        let right = right.wrapping_mul(2).wrapping_add(is_more.into());
        // (No further than just out of what is seen: `right` and `down` are so much less then, and have no fractions.)
        let (wide, high) = self.size;
        let right = kept(right, 4, place(x, 16), (-16, place(wide, 1)));
        let down = kept(down, 2, place(y, 16), (-16, place(high, 1)));

        for part in 0..4usize {
            let (x, y) = (
                x.saturating_mul(16).saturating_add((part & 1).wrapping_mul(8)),
                y.saturating_mul(16).saturating_add(part.wrapping_shr(1).wrapping_mul(8)),
            );
            let from = (place(x, 4).wrapping_add(right), place(y, 2).wrapping_add(down));
            let (to, step) = self.frame.at(0, (x, y));
            fine::block(past.view(0), from, to, step);
        }
        self.colours((x, y), vector)
    }

    /// The two halves of a block, each with numbers of its own or none.
    fn halves(&mut self, (x, y): (usize, usize), block: usize, said: &Said) -> Result<(), Broken> {
        let cut = said.cut.unwrap_or_else(|| Cut::of(three(&mut self.bits)));
        if cut == Cut::Whole {
            return self.block((x, y), (0, block), said, true);
        }
        // (Both, the second, or the first.)
        let has = match three(&mut self.bits) {
            0 => [false, true],
            1 => [true, true],
            _ => [true, false],
        };
        let [_, set] = said.sets;
        let (x, y) = corner((x, y), block);
        for (has, part) in has.into_iter().zip([0usize, 4]) {
            if has {
                let mut all = [0i16; 64];
                self.steps(set, false, if cut == Cut::Halves { 4 } else { 5 }, &mut all)?;
                self.multiply(&mut all, 0);
                let at = if cut == Cut::Halves {
                    (x, y.saturating_add(part))
                } else {
                    (x.saturating_add(part), y)
                };
                let (to, step) = self.frame.at(block.saturating_sub(3), at);
                cut::add(cut, &all, to, step);
            }
        }
        Ok(())
    }

    /// A block: of its numbers what they become, and that where it belongs.
    fn block(
        &mut self,
        (x, y): (usize, usize),
        (at, block): (usize, usize),
        said: &Said,
        has: bool,
    ) -> Result<(), Broken> {
        let mut all = [0i16; 64];
        if said.is_alone {
            self.alone((x, y), (at, block), said, has, &mut all)?;
        } else {
            let [_, set] = said.sets;
            self.steps(set, false, 0, &mut all)?;
            self.multiply(&mut all, 0);
        }
        let [first, rest @ ..] = &all;
        let is_flat = rest.iter().all(|own| *own == 0);
        let samples = match (self.version, is_flat) {
            (Version::Eight, true) => cut::flat(*first),
            (Version::Eight, false) => cut::samples(&all),
            (_, true) => dct::flat(*first),
            (_, false) => dct::samples(&all),
        };
        let (to, step) = self.frame.at(block.saturating_sub(3), corner((x, y), block));
        if said.is_alone {
            dct::put(&samples, to, step);
        } else {
            dct::add(&samples, to, step);
        }
        Ok(())
    }

    /// All numbers from one on, multiplied with the scale.
    fn multiply(&self, all: &mut [i16; 64], from: usize) {
        let scale = self.head.scale;
        let more = scale.wrapping_sub(1) | 1;
        for own in all.iter_mut().skip(from) {
            let level = i32::from(*own);
            let more = level.signum().wrapping_mul(more);
            *own = short(level.wrapping_mul(2).wrapping_mul(scale).wrapping_add(more));
        }
    }

    /// The numbers of a block that is made of nothing else.
    fn alone(
        &mut self,
        place: (usize, usize),
        (at, block): (usize, usize),
        said: &Said,
        has: bool,
        all: &mut [i16; 64],
    ) -> Result<(), Broken> {
        let is_light = block < 4;
        let apart = self.first(is_light)?;
        let scale = self.first_scale(is_light);
        let (guess, from_left, beside) = self.beside(place, (at, block), scale, said.by_samples);
        if has {
            let [light, colour] = said.sets;
            let order = match (said.has_edges, from_left) {
                (false, _) => 1,
                (true, false) => 2,
                (true, true) => 3,
            };
            self.steps(if is_light { light } else { colour }, is_light, order, all)?;
        }
        if said.has_edges
            && let Some(beside) = beside
        {
            let (edge, by) = if from_left { (beside.column, 1usize) } else { (beside.row, 8) };
            for (own, number) in edge.iter().zip(1..usize::MAX) {
                if let Some(to) = all.get_mut(number.wrapping_mul(by)) {
                    *to = to.saturating_add(*own);
                }
            }
        }
        let first = guess.wrapping_add(apart);
        #[cfg(test)]
        if super::made::is_wild(first.saturating_mul(scale)) {
            return Err(Broken);
        }

        let mut edge = Edge { first, ..Edge::default() };
        for ((row, column), number) in edge.row.iter_mut().zip(&mut edge.column).zip(1..usize::MAX)
        {
            *column = all.get(number).copied().unwrap_or(0);
            *row = all.get(number.wrapping_mul(8)).copied().unwrap_or(0);
        }
        if let Some(to) = self.lasts.get_mut(block.saturating_sub(3)) {
            *to = Some(first);
        }
        let all_six = self.edges.get_mut(at).ok_or(Broken)?;
        *all_six.get_mut(block).ok_or(Broken)? = Some(edge);
        self.multiply(all, 1);
        let [to, ..] = all;
        *to = short(first.saturating_mul(scale));
        Ok(())
    }

    /// How much the first number of a block is more than what is expected.
    fn first(&mut self, is_light: bool) -> Result<i32, Broken> {
        if self.version < Version::Third {
            let sizes = SIZES.get(usize::from(!is_light)).ok_or(Broken)?;
            let size = u32::from(sizes.read(&mut self.bits).ok_or(Broken)?);
            let own = self.bits.number(size);
            if size > 8 {
                // (A 1, so that not too many zeros come after each other.)
                self.bits.skip(1);
            }
            let most = 1i32.wrapping_shl(size);
            let is_less = size > 0 && own < most.wrapping_shr(1);
            return Ok(if is_less { own.wrapping_sub(most.wrapping_sub(1)) } else { own });
        }
        let books = FIRSTS.get(self.head.firsts).ok_or(Broken)?;
        let book = books.get(usize::from(!is_light)).ok_or(Broken)?;
        let own = match book.read(&mut self.bits).ok_or(Broken)? {
            FIRST_ESCAPE => self.bits.number(8),
            own => own.into(),
        };
        Ok(if own != 0 && self.bits.flag() { own.wrapping_neg() } else { own })
    }

    /// What the first number of a block is multiplied with.
    /// (Measured of all scales there are; MPEG-4 has others above 24.)
    fn first_scale(&self, is_light: bool) -> i32 {
        let scale = self.head.scale;
        match (self.version, is_light) {
            _ if self.version < Version::Third || scale < 5 => 8,
            (Version::Seven | Version::Eight, true) => scale.wrapping_shr(1).wrapping_add(6),
            (_, true) if scale < 9 => scale.wrapping_mul(2),
            (_, true) => scale.wrapping_add(8),
            (_, false) => scale.wrapping_add(13).wrapping_shr(1),
        }
    }

    /// What the first number of a block is told as the difference to, whether that is the one on its left, and the edges of that block.
    fn beside(
        &self,
        (x, y): (usize, usize),
        (at, block): (usize, usize),
        scale: i32,
        by_samples: Option<[bool; 2]>,
    ) -> (i32, bool, Option<Edge>) {
        let of = |at: Option<usize>, block: usize| *self.edges.get(at?)?.get(block)?;
        let left = at.checked_sub(1).filter(|_| x > 0);
        let above = self.above(y, at);

        let corner = above.and_then(|own| own.checked_sub(1)).filter(|_| x > 0);
        let own = Some(at);
        let grey = MIDDLE.wrapping_add(scale.wrapping_shr(1)).checked_div(scale).unwrap_or(0);
        let first = |own: Option<Edge>| own.map_or(grey, |own| own.first);
        if self.version == Version::First {
            // (The last one there was in this row, as in MPEG-1; but what lies between does not matter.)
            let last = self.lasts.get(block.saturating_sub(3)).copied().flatten();
            return (last.unwrap_or(grey), true, None);
        }
        let (a, b, c) = match block {
            0 => (of(corner, 3), of(above, 2), of(left, 1)),
            1 => (of(above, 2), of(above, 3), of(own, 0)),
            2 => (of(left, 1), of(own, 0), of(left, 3)),
            3 => (of(own, 0), of(own, 1), of(own, 2)),
            _ => (of(corner, block), of(above, block), of(left, block)),
        };
        if let Some([light, colour]) = by_samples {
            // (Within the macroblock only the last block goes by the rule of all others.)
            match block {
                1 => return (first(c), true, c),
                2 => return (first(b), false, b),
                3 => {}
                _ => {
                    let is_above = if block == 0 { light } else { colour };
                    let guess = self.mean((x, y), block, is_above, scale).unwrap_or(grey);
                    return (guess, !is_above, if is_above { b } else { c });
                }
            }
        }
        let down = first(a).abs_diff(first(c));
        let sideways = first(a).abs_diff(first(b));
        let is_above =
            if self.version >= Version::Seven { down < sideways } else { down <= sideways };
        let chosen = if is_above { b } else { c };
        (first(chosen), !is_above, chosen)
    }

    /// The mean of the 64 samples above a block or on its left, as a first number; none at the edge of the picture.
    fn mean(
        &self,
        (x, y): (usize, usize),
        block: usize,
        is_above: bool,
        scale: i32,
    ) -> Option<i32> {
        let plane = block.saturating_sub(3);
        let size = Shape::block(plane);
        let (x, y) = (x.saturating_mul(size), y.saturating_mul(size));
        let (x, y) = if is_above { (x, y.checked_sub(8)?) } else { (x.checked_sub(8)?, y) };
        let from = self.frame.view(plane);
        let lines = from.data.chunks(from.step.max(1)).skip(y).take(8);
        let sum = lines.flat_map(|own| own.iter().skip(x).take(8));
        let sum = sum.fold(0i32, |sum, own| sum.wrapping_add((*own).into()));
        let by = scale.wrapping_mul(8);
        sum.wrapping_add(by.wrapping_shr(1)).checked_div(by)
    }

    /// Reads the numbers of a block. `is_first` if they are of brightness and made of nothing else; and `order` says which of [`SCANS`] they have.
    fn steps(
        &mut self,
        set: usize,
        is_first: bool,
        order: usize,
        all: &mut [i16; 64],
    ) -> Result<(), Broken> {
        let set = ORDER.get(set).and_then(|own| SETS.get(usize::from(!is_first))?.get(*own));
        let set = set.ok_or(Broken)?;
        let scans = SCANS.get(usize::from(self.version >= Version::Seven)).ok_or(Broken)?;
        let scan = scans.get(order).ok_or(Broken)?;
        let is_made = !(1..=3).contains(&order);
        let mut at = usize::from(!is_made);
        loop {
            let own = set.steps.read(&mut self.bits).ok_or(Broken)?;
            let (run, level, is_last) = if own.level > 0 {
                let level = i16::from(own.level);
                let level = if self.bits.flag() { level.wrapping_neg() } else { level };
                (usize::from(own.run), level, own.is_last)
            } else {
                self.escape(set, is_made)?
            };
            #[cfg(test)]
            if super::made::is_far(level, self.head.scale) {
                return Err(Broken);
            }
            at = at.saturating_add(run);
            let place = *scan.get(at).ok_or(Broken)?;
            *all.get_mut(usize::from(place)).ok_or(Broken)? = level;
            at = at.saturating_add(1);
            if is_last {
                return Ok(());
            }
        }
    }

    /// Numbers that have no code of their own.
    #[cold]
    fn escape(&mut self, set: &Set, is_made: bool) -> Result<(usize, i16, bool), Broken> {
        let is_written = self.version == Version::First;
        let is_level = !is_written && self.bits.flag();
        if !is_level && (is_written || !self.bits.flag()) {
            return Ok(if self.version >= Version::Seven { self.long() } else { self.written() });
        }
        let own = set.steps.read(&mut self.bits).filter(|own| own.level > 0).ok_or(Broken)?;
        let is_less = self.bits.flag();
        let of = |all: &[[u8; 64]; 2], number: u8| {
            let own = all.get(usize::from(own.is_last))?;
            own.get(usize::from(number)).copied()
        };
        let (mut run, mut level) = (usize::from(own.run), i16::from(own.level));
        if is_level {
            level = level.saturating_add(of(&set.more.level, own.run).ok_or(Broken)?.into());
        } else {
            // (One more only from version 3 on, and in that one only where blocks are made of others.)
            let more = usize::from(of(&set.more.run, own.level).ok_or(Broken)?);
            let less = match self.version {
                Version::First | Version::Second => 1,
                Version::Third => usize::from(!is_made),
                Version::Seven | Version::Eight => 0,
            };
            run = run.saturating_add(more).saturating_sub(less);
        }
        Ok((run, if is_less { level.wrapping_neg() } else { level }, own.is_last))
    }

    /// One that is written out.
    fn written(&mut self) -> (usize, i16, bool) {
        let is_last = self.bits.flag();
        let run = usize::try_from(self.bits.read(6)).unwrap_or(0);
        let [level] = self.bits.small(8).to_ne_bytes().map(u8::cast_signed);
        (run, level.into(), is_last)
    }

    /// The same of Windows Media Video: the first one of a picture says with how many bits all are written.
    fn long(&mut self) -> (usize, i16, bool) {
        let is_last = self.bits.flag();
        let (run, level) = if let Some(own) = self.lengths {
            own
        } else {
            let level = if self.head.scale < 8 {
                match self.bits.read(3) {
                    0 => self.bits.read(1).wrapping_add(8),
                    own => own,
                }
            } else {
                self.bits.zeros(6).wrapping_add(2)
            };
            let run = self.bits.read(2).wrapping_add(3);
            self.lengths = Some((run, level));
            (run, level)
        };
        let run = usize::try_from(self.bits.read(run)).unwrap_or(0);
        let is_less = self.bits.flag();
        let level = short(self.bits.number(level));
        (run, if is_less { level.wrapping_neg() } else { level }, is_last)
    }
}
