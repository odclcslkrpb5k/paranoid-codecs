//! The macroblocks of a picture, piece by piece.
#![expect(
    clippy::many_single_char_names,
    reason = "places across and down, and parts of a macroblock"
)]

use crate::bits::Bits;
use crate::blocks::{self, Scales, add, firsts, pattern, set};
use crate::codes::{Set, Use};
use crate::frame::{Frame, Was};
use crate::guess::{Further, Has, Way, Whole, four, whole};
use crate::head::{Head, Kind, Version};
use crate::moved::{self, Weights, mix, put};
use crate::smooth::Block;
use crate::tables;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a macroblock is. The order counts where two are as common beside another.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum What {
    /// Of nothing else, each block guessed alone.
    #[default]
    Alone,
    /// The same, guessed as a whole.
    Whole,
    /// Of one place in the picture before.
    One,
    /// Of four.
    Four,
    /// Between two others: of the one before, and of the one after.
    Before,
    After,
    /// Nothing is told of it.
    Still,
    /// Between two others: of both, by the motion that the one after has there.
    Between,
    /// Of two places, for the upper half and the lower; for the left half and the right.
    Rows,
    Columns,
    /// Between two others: of both, with motions of its own.
    Both,
    /// Of one place, with its first numbers told apart.
    Mixed,
}

impl What {
    pub(crate) fn is_guessed(self) -> bool {
        matches!(self, Self::Alone | Self::Whole)
    }

    fn is_strong(self) -> bool {
        self.is_guessed() || self == Self::Mixed
    }

    /// Whether the motion counts that it has in the picture before; or, `is_after`, in the one after.
    fn has_motion(self, is_after: bool) -> bool {
        match self {
            // (The last five not between two others, but if they were it would be so.)
            Self::Before | Self::One | Self::Four | Self::Rows | Self::Columns | Self::Mixed => {
                !is_after
            }
            Self::After => is_after,
            Self::Both => true,
            Self::Alone | Self::Whole | Self::Still | Self::Between => false,
        }
    }

    /// As what it counts for those beside it.
    fn counts(self, kind: Kind) -> Self {
        match (self, kind) {
            (Self::Still, Kind::Between) => Self::Between,
            (Self::Still, _) => Self::One,
            _ => self,
        }
    }
}

/// Which macroblocks beside one are there: of the same piece.
#[expect(clippy::struct_excessive_bools, reason = "each says of one place whether it is there")]
#[derive(Clone, Copy, Debug)]
struct Around {
    left: bool,
    above: bool,
    above_left: bool,
    above_right: bool,
    /// It is in the first row of its piece, of which one has as many macroblocks as the picture is wide.
    is_first_row: bool,
}

/// What a picture is made of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Task<'a> {
    pub(crate) version: Version,
    pub(crate) kind: Kind,
    pub(crate) past: Option<&'a Frame>,
    pub(crate) next: Option<&'a Frame>,
    /// How far it is from the one before, and from the one after to it, of 16384 between both.
    pub(crate) apart: [i32; 2],
}

/// Macroblocks of a picture, and what those after them need to know of them.
#[derive(Debug)]
pub(crate) struct Reader<'a, 'b> {
    pub(crate) task: &'a Task<'a>,
    pub(crate) bits: Bits<'b>,
    pub(crate) frame: &'a mut Frame,
    pub(crate) blocks: &'a mut [Block],
    pub(crate) whats: &'a mut [Option<What>],
    /// The motions in the picture after, one for each macroblock.
    pub(crate) after: &'a mut [[i16; 2]],
    /// How the lowest blocks of the row above were guessed, and the last ones on the left: `None` beyond the piece.
    pub(crate) above: &'a mut [Option<Way>],
    pub(crate) left: [Option<Way>; 4],
    pub(crate) scale: u8,
    pub(crate) codes: u32,
    pub(crate) first: usize,
    /// How many macroblocks more nothing is told of, and the one after them.
    pub(crate) skips: usize,
    /// Something was needed of a picture that is not there.
    pub(crate) lacks: bool,
    pub(crate) stop: &'a AtomicBool,
}

/// The three median.
fn median(a: i16, b: i16, c: i16) -> i16 {
    a.max(b).min(a.min(b).max(c))
}

fn medians([a, b, c]: [[i16; 2]; 3]) -> [i16; 2] {
    let ([ax, ay], [bx, by], [cx, cy]) = (a, b, c);
    [median(ax, bx, cx), median(ay, by, cy)]
}

fn sum([a, b]: [i16; 2], [c, d]: [i16; 2]) -> [i16; 2] {
    [a.wrapping_add(c), b.wrapping_add(d)]
}

fn low(own: i32) -> i16 {
    let [a, b, ..] = own.to_le_bytes();
    i16::from_le_bytes([a, b])
}

/// Whether two motions are more than three parts of a sample apart.
fn is_far([a, b]: [i16; 2], [c, d]: [i16; 2]) -> bool {
    let far = |a: i16, b: i16| i32::from(a).wrapping_sub(b.into()).wrapping_abs() > 3;
    far(a, c) || far(b, d)
}

impl Reader<'_, '_> {
    /// Reads a piece, up to a macroblock that is not its own. Whether it ended as it should.
    pub(crate) fn piece(&mut self, head: &Head, end: usize) -> bool {
        self.scale = head.scale;
        self.codes = head.codes;
        self.first = head.first;
        self.skips = 0;
        self.above.fill(None);
        self.left = [None; 4];
        for at in head.first..end {
            if self.whats.get(at).is_none_or(Option::is_some) {
                return false;
            }
            if self.skips <= 1 && self.bits.is_end() {
                return true;
            }
            if at.checked_rem(self.frame.across) == Some(0) {
                self.left = [None; 4];
                if self.stop.load(Ordering::Relaxed) {
                    return false;
                }
            }
            if self.macroblock(at).is_none() || self.bits.is_over() {
                if let Some(own) = self.whats.get_mut(at) {
                    *own = None;
                }
                return false;
            }
        }
        true
    }

    fn around(&self, at: usize, x: usize) -> Around {
        let across = self.frame.across;
        let since = at.saturating_sub(self.first);
        Around {
            left: x > 0 && since > 0,
            above: since >= across,
            above_left: x > 0 && since > across,
            above_right: x.saturating_add(1) < across && since.saturating_add(1) >= across,
            is_first_row: since < across,
        }
    }

    fn what(&self, at: Option<usize>) -> Option<What> {
        self.whats.get(at?).copied().flatten()
    }

    /// Reads one macroblock and makes it. `None` if it cannot be.
    fn macroblock(&mut self, at: usize) -> Option<()> {
        let across = self.frame.across;
        let (x, y) = (at.checked_rem(across)?, at.checked_div(across)?);
        let around = self.around(at, x);
        let what =
            if self.task.kind == Kind::Alone { self.alone() } else { self.kind(at, around)? };
        *self.whats.get_mut(at)? = Some(what);
        if !what.is_guessed() {
            self.motions(at, (x, y), what, around)?;
        }
        let mut own = Block {
            scale: self.scale,
            is_strong: what.is_strong(),
            light: 0xFFFF,
            edges: 0xFFFF,
            colour: 0xFF,
        };
        if what == What::Still {
            self.guesses(x, [[Some(Way::Mean); 4]; 4]);
            (own.light, own.colour) = (0, 0);
        } else if what.is_guessed() {
            self.guessed(what, (x, y), around)?;
        } else {
            self.guesses(x, [[Some(Way::Mean); 4]; 4]);
            let (light, colour) = self.numbers(what, (x, y));
            if !own.is_strong {
                own.light = light;
            }
            own.colour = colour;
        }
        if self.task.kind != Kind::Alone {
            let edges = self.edges(at, (x, y), around);
            own.edges = own.light | edges;
        }
        // (Edges above and left of it may have been told of already.)
        let to = self.blocks.get_mut(at)?;
        *to = own;
        Some(())
    }

    /// Of a picture that is made of nothing else.
    fn alone(&mut self) -> What {
        if self.bits.flag() {
            return What::Whole;
        }
        if self.task.version == Version::Fourth {
            // (That its scale is another would be told here; it never is.)
            self.bits.skip(1);
        }
        What::Alone
    }

    fn kind(&mut self, at: usize, around: Around) -> Option<What> {
        let is_between = self.task.kind == Kind::Between;
        if self.task.version == Version::Third {
            let own = self.bits.woven()?;
            // (From 6 on the scale would be another; it never is.)
            let own = if own > 5 { own.wrapping_sub(6) } else { own };
            return match (own, is_between) {
                (0, _) => Some(What::Still),
                (1, false) => Some(What::One),
                (2, false) => Some(What::Four),
                (1, true) => Some(What::Between),
                (2, true) => Some(What::Before),
                (3, true) => Some(What::After),
                (4, _) => Some(What::Alone),
                (5, _) => Some(What::Whole),
                _ => None,
            };
        }
        if self.skips == 0 {
            let own = usize::try_from(self.bits.woven()?).ok()?;
            self.skips = own.wrapping_add(1);
            // (All there are, and the one after them that isn't there.)
            if own > self.whats.len() {
                return None;
            }
        }
        self.skips = self.skips.wrapping_sub(1);
        if self.skips > 0 {
            return Some(What::Still);
        }
        let across = self.frame.across;
        let of = |is: bool, before: usize| {
            let own = if is { self.what(at.checked_sub(before)) } else { None };
            own.map(|own| own.counts(self.task.kind))
        };
        let left = of(around.left, 1);
        let common = if around.above {
            let all = [
                left,
                of(true, across),
                of(around.above_right, across.wrapping_sub(1)),
                of(around.above_left, across.wrapping_add(1)),
            ];
            // The most common; and of two that are as common the first.
            let mut best = (0usize, What::Alone);
            for own in all.into_iter().flatten() {
                let many = all.iter().flatten().fold(0usize, |sum, other| {
                    if *other == own { sum.wrapping_add(1) } else { sum }
                });
                if many > best.0 || (many == best.0 && own < best.1) {
                    best = (many, own);
                }
            }
            best.1
        } else {
            left.unwrap_or(What::Alone)
        };
        tables::kind(&mut self.bits, common, is_between)
    }

    fn vector(&self, x: usize, y: usize) -> [i16; 2] {
        let wide = self.frame.across.saturating_mul(2);
        let at = y.saturating_mul(wide).saturating_add(x);
        self.frame.motions.get(at).copied().unwrap_or([0; 2])
    }

    /// Writes down a motion for so many blocks of 8 by 8 samples.
    fn keep(&mut self, (x, y): (usize, usize), (wide, high): (usize, usize), own: [i16; 2]) {
        let row = self.frame.across.saturating_mul(2);
        let at = y.saturating_mul(row).saturating_add(x);
        let rows = self.frame.motions.get_mut(at..).unwrap_or_default().chunks_mut(row.max(1));
        for to in rows.take(high).flat_map(|row| row.iter_mut().take(wide)) {
            *to = own;
        }
    }

    /// Foretells the motion of a part of a macroblock from those left of it, above, and above on the right: `number` is that of its first block, and
    /// `wide` how many it has across.
    fn foretold(
        &self,
        (x, y): (usize, usize),
        number: usize,
        wide: usize,
        has: Around,
    ) -> [i16; 2] {
        let (right, below) = (number & 1, number.wrapping_shr(1));
        let x = x.wrapping_mul(2).wrapping_add(right);
        let y = y.wrapping_mul(2).wrapping_add(below);
        let left = right > 0 || has.left;
        let above = below > 0 || has.above;
        // (Above on the right: within the macroblock only of its third block, and of its last it is that on the left.)
        let (corner, corner_x) = match (number, wide) {
            (0, 1) => (has.above, x.wrapping_add(1)),
            (0, _) => (has.above_right, x.wrapping_add(2)),
            (1, _) => (has.above_right, x.wrapping_add(1)),
            (2, 1) => (true, x.wrapping_add(1)),
            (2, _) => (false, x),
            _ => (true, x.wrapping_sub(1)),
        };
        let up = y.wrapping_sub(1);
        let a = if left { self.vector(x.wrapping_sub(1), y) } else { [0; 2] };
        let b = if above { self.vector(x, up) } else { a };
        let c = if corner {
            self.vector(corner_x, up)
        } else if above && (left || self.task.version == Version::Third) {
            x.checked_sub(1).map_or([0; 2], |x| self.vector(x, up))
        } else {
            a
        };
        medians([a, b, c])
    }

    /// The same for one between two others, in one of them: from those only that have a motion there too.
    fn foretold_between(&self, at: usize, x: usize, is_after: bool, has: Around) -> [i16; 2] {
        let across = self.frame.across;
        let of = |is: bool, before: usize| {
            let at = at.checked_sub(before).filter(|_| is)?;
            self.what(Some(at)).filter(|own| own.has_motion(is_after))?;
            Some(at)
        };
        let own = |at: usize, right: usize, below: usize| {
            if is_after {
                return self.after.get(at).copied().unwrap_or([0; 2]);
            }
            let (x, y) = (at.checked_rem(across).unwrap_or(0), at.checked_div(across).unwrap_or(0));
            self.vector(
                x.wrapping_mul(2).wrapping_add(right),
                y.wrapping_mul(2).wrapping_add(below),
            )
        };
        let a = of(has.left, 1).map(|at| own(at, 1, 0));
        let b = of(has.above, across).map(|at| own(at, 0, 1));
        let is_last = x.wrapping_add(1) == across;
        let c = if is_last {
            of(has.above_left, across.wrapping_add(1)).map(|at| own(at, 1, 1))
        } else {
            of(has.above && has.above_right, across.wrapping_sub(1)).map(|at| own(at, 0, 1))
        };
        let all = [a, b, c];
        if let [Some(a), Some(b), Some(c)] = all {
            return medians([a, b, c]);
        }
        let mut many = 0i32;
        let mut to = [0i32; 2];
        for own in all.into_iter().flatten() {
            many = many.wrapping_add(1);
            for (to, own) in to.iter_mut().zip(own) {
                *to = to.wrapping_add(own.into());
            }
        }
        to.map(|own| {
            // (Half of two, cut off towards none.)
            let own =
                if many == 2 { own.wrapping_add(i32::from(own < 0)).wrapping_shr(1) } else { own };
            low(own)
        })
    }

    /// Reads the motions of a macroblock, and makes it out of other pictures.
    fn motions(
        &mut self,
        at: usize,
        (x, y): (usize, usize),
        what: What,
        has: Around,
    ) -> Option<()> {
        let many = match what {
            What::Four => 4usize,
            What::Rows | What::Columns | What::Both => 2,
            What::One | What::Mixed | What::Before | What::After => 1,
            What::Alone | What::Whole | What::Still | What::Between => 0,
        };
        let mut told = [[0i16; 2]; 4];
        for own in told.iter_mut().take(many) {
            *own = [low(self.bits.signed()?), low(self.bits.signed()?)];
        }
        let [first, second, third, last] = told;
        let place = (x.wrapping_mul(2), y.wrapping_mul(2));
        let part =
            |right: usize, below: usize| (place.0.wrapping_add(right), place.1.wrapping_add(below));
        match what {
            What::Alone | What::Whole => {}
            What::Still if self.task.kind != Kind::Between => {
                self.one::<16>((x, y), (0, 0), [0; 2]);
            }
            What::Still | What::Between => self.between(at, (x, y)),
            What::One | What::Mixed => {
                let own = sum(self.foretold((x, y), 0, 2, has), first);
                self.keep(place, (2, 2), own);
                self.one::<16>((x, y), (0, 0), own);
            }
            What::Rows => {
                for (number, told) in [(0, first), (2, second)] {
                    let own = sum(self.foretold((x, y), number, 2, has), told);
                    let below = number.wrapping_shr(1);
                    self.keep(part(0, below), (2, 1), own);
                    self.one::<8>((x, y), (0, below), own);
                    self.one::<8>((x, y), (1, below), own);
                }
            }
            What::Columns => {
                for (number, told) in [(0, first), (1, second)] {
                    let own = sum(self.foretold((x, y), number, 1, has), told);
                    self.keep(part(number, 0), (1, 2), own);
                    self.one::<8>((x, y), (number, 0), own);
                    self.one::<8>((x, y), (number, 1), own);
                }
            }
            What::Four => {
                for (number, told) in [(0, first), (1, second), (2, third), (3, last)] {
                    let own = sum(self.foretold((x, y), number, 1, has), told);
                    let to = (number & 1, number.wrapping_shr(1));
                    self.keep(part(to.0, to.1), (1, 1), own);
                    self.one::<8>((x, y), to, own);
                }
            }
            What::Before | What::After => {
                let is_after = what == What::After;
                let own = if self.task.version == Version::Third {
                    self.foretold_third((x, y), has)
                } else {
                    self.foretold_between(at, x, is_after, has)
                };
                let own = sum(own, first);
                if !is_after || self.task.version == Version::Third {
                    self.keep(place, (2, 2), own);
                }
                if is_after {
                    *self.after.get_mut(at)? = own;
                }
                self.place::<16>((x, y), (0, 0), own, is_after);
            }
            What::Both => {
                let one = sum(self.foretold_between(at, x, false, has), first);
                let two = sum(self.foretold_between(at, x, true, has), second);
                self.keep(place, (2, 2), one);
                *self.after.get_mut(at)? = two;
                self.both::<16>((x, y), (0, 0), [one, two], None);
            }
        }
        Some(())
    }

    /// As [`Self::foretold`] for a whole macroblock, but that what is above on the left counts only if there is one on the left.
    fn foretold_third(&self, (x, y): (usize, usize), has: Around) -> [i16; 2] {
        if has.left || has.above_right || !has.above {
            return self.foretold((x, y), 0, 2, has);
        }
        let b = self.vector(x.wrapping_mul(2), y.wrapping_mul(2).wrapping_sub(1));
        medians([[0; 2], b, [0; 2]])
    }

    /// One of nothing but what the picture after has there: of its motions, each picture's part by how far it is.
    fn between(&mut self, at: usize, (x, y): (usize, usize)) {
        let [one, two] = self.task.apart;
        let next = self.task.next.and_then(|own| Some((own, own.was.get(at)?)));
        let wide = self.frame.across.saturating_mul(2);
        let part = |own: i16, by: i32| {
            low(i32::from(own).wrapping_mul(by).wrapping_add(0x2000).wrapping_shr(14))
        };
        let of = |right: usize, below: usize| {
            let Some((next, Was::One | Was::Parts)) = next else { return [[0; 2]; 2] };
            let row = y.wrapping_mul(2).wrapping_add(below).saturating_mul(wide);
            let at = row.saturating_add(x.wrapping_mul(2)).saturating_add(right);
            let own = next.motions.get(at).copied().unwrap_or([0; 2]);
            [own.map(|own| part(own, one)), own.map(|own| part(own, two.wrapping_neg()))]
        };
        let weights = (self.task.version == Version::Fourth).then(|| {
            // (What is nearer counts more.)
            [two, one].map(|own| u32::try_from(own).unwrap_or(0))
        });
        if next.is_some_and(|own| *own.1 == Was::Parts) {
            for (right, below) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let own = of(right, below);
                self.both::<8>((x, y), (right, below), own, weights);
            }
        } else {
            self.both::<16>((x, y), (0, 0), of(0, 0), weights);
        }
        // (Its motions count as none.)
    }

    /// Makes a block out of the picture before. It is the whole macroblock, or one of its four.
    fn one<const N: usize>(&mut self, at: (usize, usize), block: (usize, usize), motion: [i16; 2]) {
        self.place::<N>(at, block, motion, false);
    }

    fn place<const N: usize>(
        &mut self,
        at: (usize, usize),
        block: (usize, usize),
        motion: [i16; 2],
        is_after: bool,
    ) {
        for plane in 0..3 {
            if plane == 0 {
                self.make::<N>(plane, at, block, [Some(motion), None], is_after, None);
            } else if N == 16 {
                self.make::<8>(plane, at, block, [Some(motion), None], is_after, None);
            } else {
                self.make::<4>(plane, at, block, [Some(motion), None], is_after, None);
            }
        }
    }

    fn both<const N: usize>(
        &mut self,
        at: (usize, usize),
        block: (usize, usize),
        [one, two]: [[i16; 2]; 2],
        weights: Weights,
    ) {
        for plane in 0..3 {
            if plane == 0 {
                self.make::<N>(plane, at, block, [Some(one), Some(two)], false, weights);
            } else if N == 16 {
                self.make::<8>(plane, at, block, [Some(one), Some(two)], false, weights);
            } else {
                self.make::<4>(plane, at, block, [Some(one), Some(two)], false, weights);
            }
        }
    }

    /// Makes a block of `N` by `N` samples of a plane.
    fn make<const N: usize>(
        &mut self,
        plane: usize,
        (x, y): (usize, usize),
        (right, below): (usize, usize),
        [first, second]: [Option<[i16; 2]>; 2],
        is_after: bool,
        weights: Weights,
    ) {
        let size = if plane == 0 { 16usize } else { 8 };
        let at =
            |own: usize, more: usize| own.saturating_mul(size).saturating_add(more.wrapping_mul(N));
        let (x, y) = (at(x, right), at(y, below));
        let start = (i32::try_from(x).unwrap_or(0), i32::try_from(y).unwrap_or(0));
        let version = self.task.version;
        let get = |from: Option<&Frame>, motion: [i16; 2]| {
            let Some(view) = from.and_then(|own| own.view(plane)) else { return [[128; N]; N] };
            if plane == 0 {
                moved::light::<N>(view, version, start, motion)
            } else {
                moved::colour::<N>(view, version, start, motion)
            }
        };
        let from = if is_after { self.task.next } else { self.task.past };
        self.lacks |= from.is_none() || (second.is_some() && self.task.next.is_none());
        let mut own = get(from, first.unwrap_or([0; 2]));
        if let Some(motion) = second {
            mix(&mut own, &get(self.task.next, motion), weights);
        }
        let (to, step) = self.frame.at(plane, x, y);
        put(&own, to, step);
    }

    /// Keeps how the last blocks of a macroblock were guessed.
    fn guesses(&mut self, x: usize, own: [[Option<Way>; 4]; 4]) {
        let at = x.saturating_mul(4);
        let [.., last] = own;
        for (to, own) in self.above.iter_mut().skip(at).zip(last) {
            *to = own;
        }
        self.left = own.map(|[.., last]| last);
    }

    /// Which codes, and what a colour's numbers are multiplied by.
    fn set(&self, is_moved: bool) -> &'static Set {
        set(self.scale, self.codes, is_moved)
    }

    /// Reads how each block of a macroblock is guessed.
    fn ways(&mut self, x: usize, has: Around) -> Option<[[Option<Way>; 4]; 4]> {
        let at = x.saturating_mul(4);
        let mut row = [None; 4];
        for (to, own) in row.iter_mut().zip(self.above.iter().skip(at)) {
            *to = *own;
        }
        let mut to = [[None; 4]; 4];
        for (number, (to, left)) in (0..4usize).zip(to.iter_mut().zip(self.left)) {
            let own = match self.task.version {
                Version::Third => tables::ways_third(&mut self.bits, row, left)?,
                Version::Fourth if number == 0 && has.is_first_row => {
                    tables::ways_top(&mut self.bits)
                }
                Version::Fourth => tables::ways(&mut self.bits, row, left),
            };
            row = own.map(Some);
            *to = row;
        }
        Some(to)
    }

    /// Reads a macroblock that is guessed, and makes it.
    fn guessed(&mut self, what: What, (x, y): (usize, usize), around: Around) -> Option<()> {
        let is_whole = what == What::Whole;
        let (ways, way) = if is_whole {
            // (For those beside it, it is as if all its blocks were guessed so.)
            let (own, as_four) = match self.bits.read(2) {
                0 => (Whole::Mean, Way::Mean),
                1 => (Whole::Down, Way::Down),
                2 => (Whole::Across, Way::Across),
                _ => (Whole::Slope, Way::DownRight),
            };
            ([[Some(as_four); 4]; 4], own)
        } else {
            (self.ways(x, around)?, Whole::Mean)
        };
        self.guesses(x, ways);
        let set = self.set(false);
        let (mut light, mut colour) = pattern(&mut self.bits, set, is_whole);
        let scales = tables::scales(self.task.version, self.scale, false);
        let has = Has { above: around.above, left: around.left };
        if is_whole {
            let numbers = blocks::read(&mut self.bits, set, Use::Firsts, scales.firsts);
            let own = firsts(&numbers.0);
            let (step, _) = self.frame.plane(0);
            let to = self.frame.planes.first_mut()?;
            whole::<16>(to, step, (x.wrapping_mul(16), y.wrapping_mul(16)), way, has);
            self.parts((x, y), light, own, set);
            let way = if way == Whole::Slope { Whole::Mean } else { way };
            for plane in 1..3 {
                let (step, _) = self.frame.plane(plane);
                let to = self.frame.planes.get_mut(plane)?;
                whole::<8>(to, step, (x.wrapping_mul(8), y.wrapping_mul(8)), way, has);
            }
            self.colours((x, y), colour, set, scales.colour);
            return Some(());
        }
        for (j, row) in (0..4usize).zip(ways) {
            for (i, way) in (0..4usize).zip(row) {
                let place = (
                    x.wrapping_mul(16).wrapping_add(i.wrapping_mul(4)),
                    y.wrapping_mul(16).wrapping_add(j.wrapping_mul(4)),
                );
                let has = Has { above: j > 0 || around.above, left: i > 0 || around.left };
                let further = Further {
                    above: match (i, j) {
                        (3, 0) => around.above_right,
                        (_, 0) => around.above,
                        (3, _) => false,
                        _ => true,
                    },
                    left: i == 0 && j < 3 && around.left,
                };
                let (step, _) = self.frame.plane(0);
                let to = self.frame.planes.first_mut()?;
                four(to, step, place, way.unwrap_or_default(), (has, further));
                if light & 1 > 0 {
                    self.block(0, place, Use::Own, set, scales.own);
                }
                light = light.wrapping_shr(1);
            }
        }
        let [[a, _, b, _], _, [c, _, d, _], _] = ways;
        for plane in 1..3 {
            for (number, way) in (0..4usize).zip([a, b, c, d]) {
                let (i, j) = (number & 1, number.wrapping_shr(1));
                let place = (
                    x.wrapping_mul(8).wrapping_add(i.wrapping_mul(4)),
                    y.wrapping_mul(8).wrapping_add(j.wrapping_mul(4)),
                );
                let has = Has { above: j > 0 || around.above, left: i > 0 || around.left };
                let further = Further {
                    above: match number {
                        0 => around.above,
                        1 => around.above_right,
                        2 => true,
                        _ => false,
                    },
                    left: number == 0 && around.left,
                };
                let (step, _) = self.frame.plane(plane);
                let to = self.frame.planes.get_mut(plane)?;
                four(to, step, place, way.unwrap_or_default(), (has, further));
                if colour & 1 > 0 {
                    self.block(plane, place, Use::Colour, set, scales.colour);
                }
                colour = colour.wrapping_shr(1);
            }
        }
        Some(())
    }

    /// Reads the numbers of a block, and adds what they stand for.
    fn block(&mut self, plane: usize, (x, y): (usize, usize), of: Use, set: &Set, scales: Scales) {
        let (own, is_more) = blocks::read(&mut self.bits, set, of, scales);
        let (to, step) = self.frame.at(plane, x, y);
        add(&own, !is_more, to, step);
    }

    /// Those of brightness of a macroblock whose first numbers were told apart.
    fn parts(&mut self, (x, y): (usize, usize), mut light: u16, firsts: [i16; 16], set: &Set) {
        let scales = tables::scales(self.task.version, self.scale, false);
        for (number, first) in (0..16usize).zip(firsts) {
            let (i, j) = (number & 3, number.wrapping_shr(2));
            let (mut own, mut is_more) = ([0; 16], false);
            if light & 1 > 0 {
                (own, is_more) = blocks::read(&mut self.bits, set, Use::Part, scales.own);
            }
            light = light.wrapping_shr(1);
            let [to, ..] = &mut own;
            *to = first;
            let place = (
                x.wrapping_mul(16).wrapping_add(i.wrapping_mul(4)),
                y.wrapping_mul(16).wrapping_add(j.wrapping_mul(4)),
            );
            let (to, step) = self.frame.at(0, place.0, place.1);
            add(&own, !is_more, to, step);
        }
    }

    /// Those of both colours.
    fn colours(&mut self, (x, y): (usize, usize), mut colour: u8, set: &Set, scales: Scales) {
        for plane in 1..3 {
            for number in 0..4usize {
                let (i, j) = (number & 1, number.wrapping_shr(1));
                let place = (
                    x.wrapping_mul(8).wrapping_add(i.wrapping_mul(4)),
                    y.wrapping_mul(8).wrapping_add(j.wrapping_mul(4)),
                );
                if colour & 1 > 0 {
                    self.block(plane, place, Use::Colour, set, scales);
                }
                colour = colour.wrapping_shr(1);
            }
        }
    }

    /// Reads the numbers of a macroblock that is made of other pictures, and adds them. Which blocks have some.
    fn numbers(&mut self, what: What, (x, y): (usize, usize)) -> (u16, u8) {
        let moved = self.set(true);
        let scales = tables::scales(self.task.version, self.scale, true);
        if what == What::Mixed {
            // (Its brightness has the codes of those that are guessed.)
            let set = self.set(false);
            let (light, colour) = pattern(&mut self.bits, set, true);
            let own = blocks::read(&mut self.bits, set, Use::Firsts, scales.firsts);
            self.parts((x, y), light, firsts(&own.0), set);
            self.colours((x, y), colour, moved, scales.colour);
            return (light, colour);
        }
        let (light, colour) = pattern(&mut self.bits, moved, false);
        for number in 0..16usize {
            if light.wrapping_shr(u32::try_from(number).unwrap_or(0)) & 1 == 0 {
                continue;
            }
            let (i, j) = (number & 3, number.wrapping_shr(2));
            let place = (
                x.wrapping_mul(16).wrapping_add(i.wrapping_mul(4)),
                y.wrapping_mul(16).wrapping_add(j.wrapping_mul(4)),
            );
            self.block(0, place, Use::Own, moved, scales.own);
        }
        self.colours((x, y), colour, moved, scales.colour);
        (light, colour)
    }

    /// Which blocks of 4 by 4 samples are at an edge between motions that are not alike.
    fn edges(&mut self, at: usize, (x, y): (usize, usize), has: Around) -> u16 {
        let (mut across, mut down) = (0u16, 0u16);
        for (i, j) in [(0usize, 0usize), (1, 0), (0, 1), (1, 1)] {
            let place = (x.wrapping_mul(2).wrapping_add(i), y.wrapping_mul(2).wrapping_add(j));
            let own = self.vector(place.0, place.1);
            let bit = u32::try_from(j.wrapping_mul(8).wrapping_add(i.wrapping_mul(2))).unwrap_or(0);
            if (i > 0 || x > 0) && is_far(own, self.vector(place.0.wrapping_sub(1), place.1)) {
                down |= 0x11u16.wrapping_shl(bit);
            }
            if (j > 0 || !has.is_first_row)
                && is_far(own, self.vector(place.0, place.1.wrapping_sub(1)))
            {
                across |= 0x3u16.wrapping_shl(bit);
            }
        }
        if self.task.version == Version::Third {
            // (It has both blocks at such an edge.)
            down |= (down & 0x4444).wrapping_shr(1);
            across |= (across & 0x0F00).wrapping_shr(4);
            if x > 0
                && let Some(own) = at.checked_sub(1).and_then(|at| self.blocks.get_mut(at))
            {
                own.edges |= (down & 0x1111).wrapping_shl(3);
            }
            let above = at.checked_sub(self.frame.across).filter(|_| !has.is_first_row);
            if let Some(own) = above.and_then(|at| self.blocks.get_mut(at)) {
                own.edges |= (across & 0xF).wrapping_shl(12);
            }
        }
        across | down
    }
}

/// How many samples a picture has for [`crate::smooth::row`] to count it among the small.
pub(crate) const SMALL: u32 = 176 * 144;

/// Whether it is one of those.
pub(crate) fn is_small(size: (u32, u32)) -> bool {
    size.0.saturating_mul(size.1) <= SMALL
}
