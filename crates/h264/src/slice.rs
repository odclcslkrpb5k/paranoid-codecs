//! Reads the macroblocks of a slice (§7.3.4, §7.3.5): what each is made of, and its coefficients.

use crate::Error;
use crate::codes::{Codes, Patterns, Square, Which};
use crate::direct::{Beside, Direct};
use crate::grid::{Block, Layout, Made, Motion, NOBODY, NONE, Near, Steps, UNUSED, who};
use crate::header::{Kind, Lines, Slice};
use crate::sets::{Parameters, Sequence};
use crate::split;
use crate::tables::{LARGE, SMALL};
use crate::vectors::Around;

/// The most numbers a macroblock has: 3 times 256 samples, and the slowest waves of all of them apart.
const MOST: usize = 3 * 256;
/// The slowest waves of a colour that has 2 by 2 squares of 4 by 4, or 2 by 4: where each is, a row being 2 (§8.5.11.1).
const SQUARE: [u8; 4] = [0, 1, 2, 3];
const TALL: [u8; 8] = [0, 2, 1, 4, 6, 3, 5, 7];
/// The squares of 4 by 4 of a macroblock in the order in which they are stored: where each is, a row being 4 (Figure 6-10).
pub(crate) const ORDER: [usize; 16] = [0, 1, 4, 5, 2, 3, 6, 7, 8, 9, 12, 13, 10, 11, 14, 15];
/// Of [`Block::direct`]: it is so of the macroblock as a whole, and not of its four quarters each.
const ALL_DIRECT: u8 = 16;
/// The mode that a square is made by which has none, or whose is not known: the mean of what is next to it.
const MEAN: u8 = 2;

/// Of the four parts of a square of 8 by 8 that are stored apart, one coefficient each by turns, where these are (§7.3.5.3.1).
static BY_TURNS: [[[u8; 16]; 4]; 2] = [by_turns(&LARGE[0]), by_turns(&LARGE[1])];

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "when compiling only, where a mistake is a build error"
)]
const fn by_turns(all: &[u8; 64]) -> [[u8; 16]; 4] {
    let mut own = [[0; 16]; 4];
    let mut at = 0;
    while at < 64 {
        own[at % 4][at / 4] = all[at];
        at += 1;
    }
    own
}

/// A picture that a slice chooses, and when its two fields are shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Other {
    pub(crate) frame: usize,
    pub(crate) lines: Lines,
    pub(crate) is_long: bool,
    pub(crate) order: [i32; 2],
    /// Which it is of those that the frame is made of.
    pub(crate) place: u8,
}

/// Of an [`Other`]: the frame itself, whose first field its second may be made of.
pub(crate) const ITSELF: u8 = u8::MAX;

/// What a slice says, with all that it goes by.
#[derive(Debug)]
pub(crate) struct Setting<'a> {
    pub(crate) sequence: &'a Sequence,
    pub(crate) parameters: &'a Parameters,
    pub(crate) slice: &'a Slice,
    pub(crate) layout: Layout,
    /// Its number in the frame.
    pub(crate) number: u32,
    /// Those it chooses from.
    pub(crate) lists: [&'a [Other]; 2],
    /// When the fields of the picture itself are shown.
    pub(crate) order: [i32; 2],
    pub(crate) beside: Option<Beside<'a>>,
    /// How many macroblocks before the slice are left out of what is read, and of how all are counted; and where it has to end.
    pub(crate) left: usize,
    pub(crate) end: usize,
}

impl Setting<'_> {
    /// The picture that has this number in a list, for a macroblock of these lines.
    pub(crate) fn other(&self, list: usize, which: i8, lines: Lines) -> Option<Other> {
        let which = usize::try_from(which).ok()?;
        let list = self.lists.get(list)?;
        if self.slice.lines != Lines::All || lines == Lines::All {
            return list.get(which).copied();
        }
        let own = list.get(which.wrapping_shr(1)).copied()?;
        Some(Other { lines: if which & 1 == 0 { lines } else { lines.other() }, ..own })
    }
}

/// What was read of a frame.
#[derive(Clone, Debug, Default)]
pub(crate) struct Read {
    pub(crate) blocks: Vec<Block>,
    pub(crate) motion: Vec<Motion>,
    pub(crate) steps: Vec<Steps>,
    pub(crate) coefficients: Vec<i32>,
}

impl Read {
    /// Nothing is read yet, of so many macroblocks.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`].
    pub(crate) fn renew(&mut self, blocks: usize) -> Result<(), Error> {
        renew(&mut self.blocks, blocks, Block::EMPTY)?;
        renew(&mut self.motion, blocks, Motion::NONE)?;
        renew(&mut self.steps, blocks, [[[0; 2]; 16]; 2])?;
        self.coefficients.clear();
        Ok(())
    }
}

/// So many of one value, in memory that may have been used before: to have new memory for each frame takes as long as a good part of
/// the decoding.
fn renew<T: Clone>(own: &mut Vec<T>, count: usize, one: T) -> Result<(), Error> {
    own.clear();
    own.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    own.resize(count, one);
    Ok(())
}

/// Which groups of slices the macroblocks of a picture are in, if there are several.
pub(crate) type Map<'a> = Option<&'a [u8]>;

/// What each quarter of a macroblock is made of: bit 0 for the first list and bit 1 for the second, and its parts across and down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Quarter {
    lists: u8,
    /// In squares of 4.
    wide: usize,
    high: usize,
    is_direct: bool,
}

/// Goes from macroblock to macroblock.
struct Reader<'a, 'b, C> {
    codes: C,
    set: &'a Setting<'b>,
    read: &'a mut Read,
    quantizer: i32,
    /// Whether the macroblock before changed it.
    has_changed: bool,
    /// The macroblock at hand: where it is, whether it is of a field in a frame, and what is next to it.
    at: usize,
    is_field: bool,
    near: Near,
}

/// How far a slice is read: which macroblock comes next, and what is taken over from the one before.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    number: usize,
    quantizer: i32,
    has_changed: bool,
}

impl Place {
    /// Where one begins.
    pub(crate) fn first(set: &Setting<'_>) -> Self {
        let number = usize::try_from(set.slice.first).unwrap_or(usize::MAX);
        let by = if set.layout.is_mixed { 2 } else { 1 };
        let quantizer = set.slice.quantizer.into();
        let number = number.saturating_mul(by).saturating_sub(set.left);
        Self { number, quantizer, has_changed: false }
    }
}

/// Reads so many macroblocks of a slice, or pairs of them: if there is more, gives back what it is read by, to go on with. All that is read
/// before something that is wrong stands. `watch` is called before each macroblock, or pair of them, with its number; after the last of the
/// picture; and at the end, with no number: the tests make films by it.
pub(crate) fn read<C: Codes>(
    codes: C,
    (set, map): (&Setting<'_>, Map<'_>),
    place: &mut Place,
    most: usize,
    read: &mut Read,
    watch: &mut impl FnMut(&C, &Read, usize),
) -> Result<Option<C>, Error> {
    let mut own = Reader {
        codes,
        set,
        read,
        quantizer: place.quantizer,
        has_changed: place.has_changed,
        at: 0,
        is_field: false,
        near: Near::default(),
    };
    let mut number = place.number;
    let count = set.end;
    for _ in 0..most {
        watch(&own.codes, own.read, number);
        if number >= count {
            return Err(Error::Corrupt("more macroblocks than there is room for"));
        }
        let place = set.layout.place(number);
        if own.read.blocks.get(place).is_none_or(|own| own.slice != NONE) {
            return Err(Error::Corrupt("a macroblock that is there twice"));
        }
        let is_end = if set.layout.is_mixed {
            own.pair(place)?
        } else {
            own.go_to(place, false);
            own.one()?;
            own.codes.ends()
        };
        if own.codes.is_over() {
            return Err(Error::Corrupt("a slice that is cut off"));
        }
        if is_end {
            watch(&own.codes, own.read, usize::MAX);
            return Ok(None);
        }
        number = next(number, map, set.layout.is_mixed);
    }
    *place = Place { number, quantizer: own.quantizer, has_changed: own.has_changed };
    Ok(Some(own.codes))
}

/// The next macroblock of the same group, or pair of them (§8.2.2).
fn next(number: usize, map: Map<'_>, is_mixed: bool) -> usize {
    let by = if is_mixed { 2 } else { 1 };
    let Some(map) = map else { return number.saturating_add(by) };
    let own = split(number, by).1;
    let group = map.get(own);
    let rest = map.get(own.saturating_add(1)..).unwrap_or_default();
    let more = rest.iter().position(|own| Some(own) == group);
    more.map_or(usize::MAX, |more| own.saturating_add(more).saturating_add(1).saturating_mul(by))
}

impl<C: Codes> Reader<'_, '_, C> {
    fn go_to(&mut self, at: usize, is_field: bool) {
        self.at = at;
        self.is_field = is_field;
        self.near = self.set.layout.near(at, is_field, &self.read.blocks, self.set.number);
    }

    fn block(&self, at: Option<usize>) -> Option<&Block> {
        self.read.blocks.get(at?)
    }

    /// For how many of the two macroblocks next to this one something is so.
    fn count(&self, is_so: impl Fn(&Block) -> bool) -> u8 {
        let [left, above] = [self.near.left, self.near.above].map(|at| self.block(at));
        u8::from(left.is_some_and(&is_so)).wrapping_add(above.is_some_and(is_so).into())
    }

    fn can_skip(&self) -> bool {
        self.set.slice.kind.lists() > 0
    }

    fn is_skipped(&mut self) -> bool {
        let count = self.count(|own| !own.is_skipped);
        self.can_skip() && self.codes.skip(self.set.slice.kind, count)
    }

    /// Two macroblocks above each other, that may be of one field each. Says whether the slice ends after them.
    fn pair(&mut self, upper: usize) -> Result<bool, Error> {
        let lower = upper.saturating_add(self.set.layout.across);
        // Unless it is said, they are as the pair to the left, or else as that above (§7.4.4).
        self.go_to(upper, false);
        let is_field = |own: Option<usize>| self.block(own).map(|own| own.is_field);
        let next = [self.near.left, self.near.above].map(is_field);
        let count = next.iter().fold(0u8, |sum, own| sum.wrapping_add((*own == Some(true)).into()));
        let usual = next[0].or(next[1]).unwrap_or(false);
        self.go_to(upper, usual);
        let mut told = None;
        let mut ahead = None;
        if self.is_skipped() {
            // What the lower one is says how the upper one is made.
            if C::IS_ARITHMETIC {
                self.note_kind(upper, usual);
                self.go_to(lower, usual);
                let is_skipped = self.is_skipped();
                if !is_skipped {
                    told = Some(self.codes.is_field(count));
                }
                ahead = Some(is_skipped);
            } else {
                told = self.codes.is_field_ahead();
            }
            self.go_to(upper, told.unwrap_or(usual));
            self.note_kind(upper, self.is_field);
            self.skip()?;
            if !C::IS_ARITHMETIC {
                told = None;
                if self.codes.ends() {
                    return Ok(true);
                }
            }
        } else {
            told = Some(self.codes.is_field(count));
            self.go_to(upper, told.unwrap_or(usual));
            self.note_kind(upper, self.is_field);
            self.macroblock()?;
            if !C::IS_ARITHMETIC && self.codes.ends() {
                return Ok(true);
            }
        }
        let is_field = self.is_field;
        self.go_to(lower, is_field);
        let is_skipped = match ahead {
            Some(own) => own,
            None => self.is_skipped(),
        };
        if is_skipped {
            self.skip()?;
        } else {
            if told.is_none() {
                // (It was looked at before, if the upper one needed it.)
                let own = self.codes.is_field(count);
                self.go_to(lower, own);
            }
            self.macroblock()?;
        }
        Ok(self.codes.ends())
    }

    /// Notes how the lines of a pair are shared, before it is read: of both, so that each has its own if the lower one never comes.
    fn note_kind(&mut self, upper: usize, is_field: bool) {
        let number = self.set.number;
        if let Some(own) = self.read.blocks.get_mut(upper) {
            *own = Block { slice: number, is_field, ..Block::EMPTY };
        }
        let lower = upper.saturating_add(self.set.layout.across);
        if let Some(own) = self.read.blocks.get_mut(lower) {
            own.is_field = is_field;
        }
    }

    fn one(&mut self) -> Result<(), Error> {
        if self.is_skipped() { self.skip() } else { self.macroblock() }
    }

    /// The lines that the macroblock at hand is of.
    fn lines(&self) -> Lines {
        if !self.is_field {
            return self.set.slice.lines;
        }
        let (_, row) = split(self.at, self.set.layout.across);
        if row & 1 == 0 { Lines::Upper } else { Lines::Lower }
    }

    fn empty(&self) -> Block {
        Block {
            slice: self.set.number,
            is_field: self.is_field,
            quantizer: i8::try_from(self.quantizer).unwrap_or(0),
            from: u32::try_from(self.read.coefficients.len()).unwrap_or(u32::MAX),
            ..Block::EMPTY
        }
    }

    fn put(&mut self, own: Block) {
        if let Some(to) = self.read.blocks.get_mut(self.at) {
            *to = own;
        }
    }

    fn around(&self, list: usize) -> Around {
        let steps = if C::IS_ARITHMETIC { &self.read.steps[..] } else { &[] };
        let all = (&self.read.motion[..], steps, &self.read.blocks[..]);
        Around::new(list, &self.near, (self.set.layout.is_mixed, self.is_field), all)
    }

    fn skip(&mut self) -> Result<(), Error> {
        self.has_changed = false;
        let mut own = self.empty();
        let mut motion = Motion::NONE;
        if self.set.slice.kind == Kind::Two {
            own.direct = 15 | ALL_DIRECT;
            let around = [self.around(0), self.around(1)];
            self.direct(&around)?.put(15, &mut motion);
        } else {
            let mut around = self.around(0);
            let vector = around.guess_skipped();
            around.fill((0, 0), (4, 4), (0, vector));
            let [vectors, _] = &mut motion.vectors;
            let [refs, _] = &mut motion.refs;
            around.store(vectors, refs);
        }
        self.finish(motion, None);
        self.put(own);
        Ok(())
    }

    fn direct(&self, around: &[Around; 2]) -> Result<Direct, Error> {
        Direct::new(self.set, around, self.at, self.lines(), self.is_field)
    }

    /// Writes down the vectors of the macroblock.
    fn finish(&mut self, mut motion: Motion, steps: Option<Steps>) {
        let lines = self.lines();
        motion.is_field = lines != Lines::All;
        for (list, (refs, to)) in motion.refs.iter().zip(&mut motion.who).enumerate() {
            for (which, to) in refs.iter().zip(to) {
                let own = self.set.other(list, *which, lines);
                *to = own.map_or(NOBODY, |own| who(own.frame, own.lines));
            }
        }
        if let Some(to) = self.read.motion.get_mut(self.at) {
            *to = motion;
        }
        if let (Some(steps), Some(to)) = (steps, self.read.steps.get_mut(self.at)) {
            *to = steps;
        }
    }

    /// `macroblock_layer` (§7.3.5).
    fn macroblock(&mut self) -> Result<(), Error> {
        self.read.coefficients.try_reserve(MOST).map_err(|_e| Error::OutOfMemory)?;
        let kind = self.set.slice.kind;
        let count = match kind {
            Kind::Two => self.count(|own| own.direct & ALL_DIRECT == 0),
            Kind::Own | Kind::One | Kind::SwitchOne | Kind::SwitchOwn => {
                self.count(|own| own.made != Made::Small && own.made != Made::Large)
            }
        };
        let made = self.codes.made(kind, count);
        let mut own = self.empty();
        own.is_skipped = false;
        let first_own = match kind {
            Kind::Own => 0,
            Kind::One | Kind::SwitchOne => 5,
            Kind::Two => 23,
            Kind::SwitchOwn => return Err(Error::Unsupported("slices for switching")),
        };
        if let Some(made) = made.checked_sub(first_own) {
            return self.own(own, made);
        }
        let mut quarters = [Quarter::default(); 4];
        // Whether all vectors are of squares of 8 by 8 or larger.
        let mut is_coarse = true;
        let mut motion = Motion::NONE;
        let mut steps = [[[0; 2]; 16]; 2];
        let mut around = [self.around(0), self.around(1)];
        if kind == Kind::Two && made == 0 {
            own.direct = 15 | ALL_DIRECT;
            is_coarse = self.set.sequence.is_coarse;
            self.direct(&around)?.put(15, &mut motion);
        } else if let Some(halves) = halves(kind, made) {
            self.halves(halves, &mut around, &mut motion, &mut steps)?;
        } else {
            for quarter in &mut quarters {
                *quarter = quarter_of(kind, self.codes.part(kind))?;
            }
            for (quarter, bit) in quarters.iter().zip([1u8, 2, 4, 8]) {
                if quarter.is_direct {
                    own.direct |= bit;
                    is_coarse &= self.set.sequence.is_coarse;
                } else {
                    is_coarse &= quarter.wide == 2 && quarter.high == 2;
                }
            }
            let is_first = kind != Kind::Two && made == 4;
            self.quarters(&quarters, is_first, &mut around, (&mut motion, &mut steps))?;
        }
        self.finish(motion, Some(steps));
        self.patterns(&mut own, is_coarse)?;
        self.rest(own)
    }

    /// How many pictures there are to choose from in a list.
    fn most(&self, list: usize) -> u8 {
        let own = self.set.slice.counts.get(list).copied().unwrap_or(0);
        if self.is_field { own.saturating_mul(2) } else { own }.saturating_sub(1)
    }

    /// Which picture a part is made of; `is_first` are those next to it, as [`Codes::choice`] has them.
    fn choice(&mut self, list: usize, count: u8) -> Result<i8, Error> {
        let most = self.most(list);
        if most == 0 {
            return Ok(0);
        }
        let own = i8::try_from(self.codes.choice(count, most)).ok();
        let own = own.filter(|own| own.unsigned_abs() <= most);
        own.ok_or(Error::Corrupt("the number of a picture in a list"))
    }

    /// For each quarter of the macroblock, with those next to it on the left and above: whether it has another picture than the first
    /// one, by what was told (§9.3.3.1.1.6).
    fn chosen(&self, list: usize) -> [bool; 9] {
        let mut own = [false; 9];
        if !C::IS_ARITHMETIC {
            return own;
        }
        let is_other = |at: usize, quarter: usize| {
            let (Some(block), Some(motion)) = (self.read.blocks.get(at), self.read.motion.get(at))
            else {
                return false;
            };
            let which = motion.refs.get(list).and_then(|own| own.get(quarter)).copied();
            let least = i8::from(!self.is_field && block.is_field);
            let shift = u32::try_from(quarter).unwrap_or(0);
            let is_told = block.direct.wrapping_shr(shift) & 1 == 0;
            is_told && which.is_some_and(|own| own > least)
        };
        if let Some(at) = self.near.above {
            own[1] = is_other(at, 2);
            own[2] = is_other(at, 3);
        }
        if self.near.left.is_some() {
            let of = |(at, row): (usize, usize)| is_other(at, (row & 2) | 1);
            own[3] = of(self.near.rows[0]);
            own[6] = of(self.near.rows[2]);
        }
        own
    }

    /// Reads one vector, and says how far it is from `guess`.
    fn vector(&mut self, sum: [u16; 2], guess: [i16; 2]) -> ([i16; 2], [u8; 2]) {
        let [x, y] = self.codes.vector(sum);
        let short = |own: i32| {
            let [low, high, ..] = own.to_le_bytes();
            i16::from_le_bytes([low, high])
        };
        let size = |own: i32| u8::try_from(own.unsigned_abs()).unwrap_or(u8::MAX);
        let own = [guess[0].wrapping_add(short(x)), guess[1].wrapping_add(short(y))];
        (own, [size(x), size(y)])
    }

    /// A macroblock that is of one part, or of two that lie above each other or side by side.
    fn halves(
        &mut self,
        (first, second, is_tall): (u8, u8, bool),
        around: &mut [Around; 2],
        motion: &mut Motion,
        steps: &mut Steps,
    ) -> Result<(), Error> {
        let is_one = second == 0;
        let parts = [(first, false), (second, true)];
        let mut which = [[UNUSED; 2]; 2];
        for (list, which) in which.iter_mut().enumerate() {
            let mut chosen = self.chosen(list);
            for ((lists, is_second), to) in parts.into_iter().zip(which) {
                // (The quarter that a part begins with, among nine.)
                let at: usize = match (is_second, is_tall) {
                    (false, _) => 4,
                    (true, false) => 7,
                    (true, true) => 5,
                };
                if lists.wrapping_shr(u32::from(list == 1)) & 1 == 0 {
                    continue;
                }
                *to = self.choice(list, count_of(&chosen, at))?;
                let next = if is_tall { 7 } else { 5 };
                for own in [at, if is_second { 8 } else { next }] {
                    if let Some(slot) = chosen.get_mut(own) {
                        *slot = *to > 0;
                    }
                }
            }
        }
        let lists = around.iter_mut().zip(which).zip(0..);
        for ((around, which), list) in lists {
            for ((_, is_second), which) in parts.into_iter().zip(which) {
                let (x, y) = match (is_second, is_tall) {
                    (false, _) => (0, 0),
                    (true, false) => (0, 2),
                    (true, true) => (2, 0),
                };
                let size = match (is_one, is_tall) {
                    (true, _) => (4, 4),
                    (false, false) => (4, 2),
                    (false, true) => (2, 4),
                };
                if is_one && is_second {
                    break;
                }
                if which < 0 {
                    around.fill((x, y), size, (UNUSED, [0; 2]));
                    continue;
                }
                let guess = if is_one {
                    around.guess(0, 0, 4, which)
                } else {
                    around.guess_half(is_tall, is_second, which)
                };
                let (vector, far) = self.vector(around.sum(x, y), guess);
                around.fill((x, y), size, (which, vector));
                around.fill_steps((x, y), size, far);
            }
            store(around, list, motion, steps);
        }
        Ok(())
    }

    /// A macroblock of four quarters, which may have parts of their own.
    fn quarters(
        &mut self,
        quarters: &[Quarter; 4],
        is_first: bool,
        around: &mut [Around; 2],
        (motion, steps): (&mut Motion, &mut Steps),
    ) -> Result<(), Error> {
        let direct = if quarters.iter().any(|own| own.is_direct) {
            Some(self.direct(around)?)
        } else {
            None
        };
        let mut which = [[UNUSED; 4]; 2];
        for (list, which) in which.iter_mut().enumerate() {
            let mut chosen = self.chosen(list);
            for ((quarter, to), at) in quarters.iter().zip(which).zip([4usize, 5, 7, 8]) {
                if quarter.lists.wrapping_shr(u32::from(list == 1)) & 1 == 0 {
                    continue;
                }
                *to = if is_first { 0 } else { self.choice(list, count_of(&chosen, at))? };
                if let Some(slot) = chosen.get_mut(at) {
                    *slot = *to > 0;
                }
            }
        }
        let corners = [(0usize, 0usize), (2, 0), (0, 2), (2, 2)];
        for ((around, which), list) in around.iter_mut().zip(which).zip(0usize..) {
            for (((quarter, which), corner), at) in quarters.iter().zip(which).zip(corners).zip(0..)
            {
                let (left, top) = corner;
                if let Some(direct) = direct.as_ref().filter(|_| quarter.is_direct) {
                    direct.fill(list, at, corner, around);
                    continue;
                }
                if which < 0 {
                    around.fill(corner, (2, 2), (UNUSED, [0; 2]));
                    continue;
                }
                let size = (quarter.wide, quarter.high);
                let rows: &[usize] = if quarter.high == 1 { &[0, 1] } else { &[0] };
                let columns: &[usize] = if quarter.wide == 1 { &[0, 1] } else { &[0] };
                for row in rows {
                    for column in columns {
                        let (x, y) = (left.wrapping_add(*column), top.wrapping_add(*row));
                        let guess = around.guess(x, y, quarter.wide, which);
                        let (vector, far) = self.vector(around.sum(x, y), guess);
                        around.fill((x, y), size, (which, vector));
                        around.fill_steps((x, y), size, far);
                    }
                }
            }
            store(around, list, motion, steps);
        }
        Ok(())
    }

    /// Which parts have coefficients, and whether transforms are of 8 by 8.
    fn patterns(&mut self, own: &mut Block, can_be_large: bool) -> Result<(), Error> {
        let has_colour = matches!(self.set.sequence.colours(), 1 | 2);
        let next = self.next_patterns();
        own.pattern = self.codes.pattern(own.is_own(), has_colour, next)?;
        let is_asked = !own.is_own() && can_be_large && self.set.parameters.has_large;
        if is_asked && own.pattern & 15 != 0 {
            own.is_large = self.codes.is_large(self.count(|own| own.is_large));
        }
        Ok(())
    }

    fn next_patterns(&self) -> Patterns {
        if !C::IS_ARITHMETIC {
            return Patterns::default();
        }
        let is_empty = |at: usize, quarter: u32| {
            let own = self.read.blocks.get(at);
            own.is_some_and(|own| own.pattern.wrapping_shr(quarter) & 1 == 0)
        };
        let row = |own: usize| {
            let (at, row) = self.near.rows.get(own).copied().unwrap_or_default();
            self.near.left.is_some() && is_empty(at, if row < 2 { 1 } else { 3 })
        };
        let above = |quarter| self.near.above.is_some_and(|at| is_empty(at, quarter));
        let colour = |least: u8| {
            let next = [self.near.left, self.near.above].map(|at| self.block(at));
            let [left, above] = next.map(|own| own.is_some_and(|own| own.pattern >= least));
            u8::from(left).wrapping_add(u8::from(above).wrapping_mul(2))
        };
        Patterns {
            left: [row(0), row(2)],
            above: [above(2), above(3)],
            colour: [colour(16), colour(32)],
        }
    }

    /// A macroblock that is made of its own picture: `made` is its number in Table 7-11.
    fn own(&mut self, mut own: Block, made: u32) -> Result<(), Error> {
        if let Some(to) = self.read.steps.get_mut(self.at) {
            *to = [[[0; 2]; 16]; 2];
        }
        let field = self.lines() != Lines::All;
        if let Some(to) = self.read.motion.get_mut(self.at) {
            to.is_field = field;
        }
        match made {
            0 => {
                own.made = Made::Small;
                if self.set.parameters.has_large
                    && self.codes.is_large(self.count(|own| own.is_large))
                {
                    own.made = Made::Large;
                    own.is_large = true;
                }
                self.modes(&mut own);
                self.colour_mode(&mut own)?;
                self.patterns(&mut own, false)?;
                self.rest(own)
            }
            1..=24 => {
                own.made = Made::Whole;
                let number = made.wrapping_sub(1);
                let rest = number.wrapping_shr(2);
                own.modes = [number.to_le_bytes()[0] & 3; 16];
                let colour = rest.wrapping_rem(3).wrapping_mul(16);
                own.pattern = colour.to_le_bytes()[0] | if rest >= 3 { 15 } else { 0 };
                self.colour_mode(&mut own)?;
                self.rest(own)
            }
            25 => self.raw(own),
            _ => Err(Error::Corrupt("a kind of macroblocks")),
        }
    }

    /// How the squares of a macroblock are made of what is next to them (§8.3.1.1, §8.3.2.1).
    fn modes(&mut self, own: &mut Block) {
        // Those to the left and above, a row being 5: 255 for one that is not there.
        let mut around = [MEAN; 25];
        let is_strict = self.set.parameters.is_strict;
        let mode = |own: Option<&Block>, spot: usize| match own {
            None => 255,
            Some(own) if !own.is_own() && is_strict => 255,
            Some(own) if matches!(own.made, Made::Small | Made::Large) => {
                own.modes.get(spot).copied().unwrap_or(MEAN)
            }
            Some(_) => MEAN,
        };
        let above = self.block(self.near.above);
        for (to, spot) in around.iter_mut().skip(1).zip(12..16) {
            *to = mode(above, spot);
        }
        for (&(at, row), y) in self.near.rows.iter().zip(1usize..) {
            let left = self.block(self.near.left.map(|_| at));
            if let Some(to) = around.get_mut(y.wrapping_mul(5)) {
                *to = mode(left, row.wrapping_mul(4).wrapping_add(3));
            }
        }
        let is_large = own.made == Made::Large;
        for (spot, at) in ORDER.iter().zip(0usize..) {
            if is_large && at & 3 != 0 {
                continue;
            }
            let (x, y) = (spot & 3, spot.wrapping_shr(2));
            let slot = y.wrapping_mul(5).wrapping_add(x).wrapping_add(6);
            let get = |by: usize| around.get(slot.wrapping_sub(by)).copied().unwrap_or(MEAN);
            let (left, above) = (get(1), get(5));
            let likely = if left == 255 || above == 255 { MEAN } else { left.min(above) };
            let mode = match self.codes.mode() {
                None => likely,
                Some(own) => own.wrapping_add((own >= likely).into()),
            };
            let same: &[usize] = if is_large { &[0, 1, 5, 6] } else { &[0] };
            for by in same {
                if let Some(to) = around.get_mut(slot.wrapping_add(*by)) {
                    *to = mode;
                }
            }
        }
        let rows = around.as_chunks::<5>().0.iter().skip(1);
        for (to, [_, from @ ..]) in own.modes.as_chunks_mut::<4>().0.iter_mut().zip(rows) {
            *to = *from;
        }
    }

    fn colour_mode(&mut self, own: &mut Block) -> Result<(), Error> {
        if matches!(self.set.sequence.colours(), 1 | 2) {
            let count = self.count(|own| own.colour_mode > 0);
            let mode = u8::try_from(self.codes.colour_mode(count)).ok().filter(|own| *own < 4);
            own.colour_mode = mode.ok_or(Error::Corrupt("how colours are made"))?;
        }
        Ok(())
    }

    /// Samples as they are.
    fn raw(&mut self, mut own: Block) -> Result<(), Error> {
        self.codes.align();
        let [light, colour] = self.set.sequence.depths;
        self.codes.raw(256, light.into(), &mut self.read.coefficients)?;
        let count = match self.set.sequence.colours() {
            0 => 0,
            1 => 128,
            2 => 256,
            _ => 512,
        };
        self.codes.raw(count, colour.into(), &mut self.read.coefficients)?;
        self.codes.go_on();
        own.made = Made::Raw;
        own.quantizer = 0;
        own.pattern = 47;
        own.slowest = 7;
        own.counts = [[16; 16]; 3];
        self.has_changed = false;
        self.put(own);
        Ok(())
    }

    /// The quantizer and coefficients.
    fn rest(&mut self, mut own: Block) -> Result<(), Error> {
        let is_whole = own.made == Made::Whole;
        if own.pattern == 0 && !is_whole {
            self.has_changed = false;
            self.put(own);
            return Ok(());
        }
        let by = self.codes.step(self.has_changed);
        self.has_changed = by != 0;
        // It goes round (7-37); with more bits a sample there are more below 0.
        let more = i32::from(self.set.sequence.depths[0]).wrapping_sub(8).wrapping_mul(6);
        let all = more.wrapping_add(52);
        // (By half of them at the most, §7.4.5: from 26 less to 25 more, where samples have 8 bits.)
        let half = all.wrapping_shr(1);
        if by < half.wrapping_neg() || by >= half {
            return Err(Error::Corrupt("a change of the quantizer"));
        }
        let round = self.quantizer.wrapping_add(by).wrapping_add(more).wrapping_add(all);
        self.quantizer = round.checked_rem(all).unwrap_or(0).wrapping_sub(more);
        own.quantizer = i8::try_from(self.quantizer).unwrap_or(0);
        let colours = self.set.sequence.colours();
        self.light(&mut own, 0)?;
        if colours == 3 {
            self.light(&mut own, 1)?;
            self.light(&mut own, 2)?;
        } else if colours > 0 {
            self.colours(&mut own, colours == 2)?;
        }
        self.put(own);
        Ok(())
    }

    /// How many coefficients the squares of 4 by 4 have that are to the left of one of this macroblock, and above it.
    #[inline]
    fn next_counts(&self, own: &Block, plane: usize, spot: usize) -> [Option<u8>; 2] {
        let count = |own: &Block, spot: usize| {
            own.counts.get(plane).and_then(|own| own.get(spot)).copied().unwrap_or(0)
        };
        let left = if spot & 3 > 0 {
            Some(count(own, spot.wrapping_sub(1)))
        } else {
            let (at, row) = self.near.rows.get(spot.wrapping_shr(2)).copied().unwrap_or_default();
            let next = self.block(self.near.left.map(|_| at));
            next.map(|own| count(own, row.wrapping_mul(4).wrapping_add(3)))
        };
        let above = if spot > 3 {
            Some(count(own, spot.wrapping_sub(4)))
        } else {
            self.block(self.near.above).map(|own| count(own, spot.wrapping_add(12)))
        };
        [left, above]
    }

    /// Whether the slowest waves that are stored apart are there for the macroblocks next to this one.
    fn next_slowest(&self, bit: u8) -> [Option<u8>; 2] {
        [self.near.left, self.near.above].map(|at| self.block(at).map(|own| own.slowest & bit))
    }

    /// The coefficients of brightness, or of a colour that is stored like it (§7.3.5.3.1).
    fn light(&mut self, own: &mut Block, plane: usize) -> Result<(), Error> {
        let is_whole = own.made == Made::Whole;
        let is_field = self.lines() != Lines::All;
        let scan = SMALL.get(usize::from(is_field)).unwrap_or(&SMALL[0]);
        let bit = [1u8, 2, 4].get(plane).copied().unwrap_or(1);
        let square = Square {
            which: Which::All,
            plane,
            is_field,
            next: [None; 2],
            is_own: own.is_own(),
            has_flag: true,
            places: scan,
        };
        if is_whole {
            let next = if C::IS_ARITHMETIC {
                self.next_slowest(bit)
            } else {
                self.next_counts(own, plane, 0)
            };
            let square = Square { which: Which::Slowest, next, ..square };
            let count = self.codes.square(square, &mut self.read.coefficients)?;
            put_first(own, plane, bit, count);
        }
        let is_all_large = own.is_large && C::IS_ARITHMETIC;
        for (spot, at) in ORDER.iter().zip(0usize..) {
            let quarter = at.wrapping_shr(2);
            let is_there =
                u32::try_from(quarter).is_ok_and(|by| own.pattern.wrapping_shr(by) & 1 == 1);
            if !is_there {
                continue;
            }
            if is_all_large {
                if at.trailing_zeros() >= 2 {
                    let count = self.large(own, *spot, square)?;
                    for by in [0usize, 1, 4, 5] {
                        put_count(own, plane, spot.wrapping_add(by), count);
                    }
                }
                continue;
            }
            let next = self.next_counts(own, plane, *spot);
            let square = if is_whole {
                let places = scan.get(1..).unwrap_or_default();
                Square { which: Which::Others, next, places, ..square }
            } else if own.is_large {
                let turns = BY_TURNS.get(usize::from(is_field)).and_then(|own| own.get(at & 3));
                Square { next, places: turns.unwrap_or(scan), ..square }
            } else {
                Square { next, ..square }
            };
            let count = self.codes.square(square, &mut self.read.coefficients)?;
            put_count(own, plane, *spot, count);
        }
        Ok(())
    }

    /// A square of 8 by 8 as one.
    fn large(&mut self, own: &Block, spot: usize, square: Square<'_>) -> Result<u8, Error> {
        let has_flag = self.set.sequence.colours() == 3;
        let mut next = self.next_counts(own, square.plane, spot);
        if has_flag {
            // (One whose transforms are of 4 by 4 has no such squares: §9.3.3.1.1.9.)
            let is_large = |at: Option<usize>| {
                self.block(at).is_none_or(|own| own.is_large || own.made == Made::Raw)
            };
            let row = self.near.rows.get(spot.wrapping_shr(2)).map(|own| own.0);
            if spot.trailing_zeros() >= 2 && !is_large(self.near.left.and(row)) {
                next[0] = Some(0);
            }
            if spot < 4 && !is_large(self.near.above) {
                next[1] = Some(0);
            }
        }
        let places = LARGE.get(usize::from(square.is_field)).unwrap_or(&LARGE[0]);
        let square = Square { which: Which::Large, next, has_flag, places, ..square };
        self.codes.square(square, &mut self.read.coefficients)
    }

    /// The coefficients of colours that have less of them.
    fn colours(&mut self, own: &mut Block, is_tall: bool) -> Result<(), Error> {
        let is_field = self.lines() != Lines::All;
        let square = Square {
            which: Which::ColourSlowest,
            plane: 0,
            is_field,
            next: [None; 2],
            is_own: own.is_own(),
            has_flag: true,
            places: if is_tall { &TALL } else { &SQUARE },
        };
        if own.pattern >= 16 {
            for (plane, bit) in [(1, 2), (2, 4)] {
                let square = Square { next: self.next_slowest(bit), ..square };
                let count = self.codes.square(square, &mut self.read.coefficients)?;
                put_first(own, plane, bit, count);
            }
        }
        if own.pattern < 32 {
            return Ok(());
        }
        let scan = SMALL.get(usize::from(is_field)).and_then(|own| own.get(1..));
        let places = scan.unwrap_or_default();
        let count = if is_tall { 8usize } else { 4 };
        for plane in [1, 2] {
            for spot in 0..count {
                let next = self.next_colour(own, plane, spot, is_tall);
                let square = Square { which: Which::ColourOthers, next, places, ..square };
                let count = self.codes.square(square, &mut self.read.coefficients)?;
                put_count(own, plane, spot, count);
            }
        }
        Ok(())
    }

    /// As [`Self::next_counts`], where a row has two squares.
    fn next_colour(
        &self,
        own: &Block,
        plane: usize,
        spot: usize,
        is_tall: bool,
    ) -> [Option<u8>; 2] {
        let count = |own: &Block, spot: usize| {
            own.counts.get(plane).and_then(|own| own.get(spot)).copied().unwrap_or(0)
        };
        let left = if spot & 1 == 1 {
            Some(count(own, spot.wrapping_sub(1)))
        } else {
            // (Where there are two rows for the four of brightness, each is next to what every second of these is.)
            let row = if is_tall { spot.wrapping_shr(1) } else { spot };
            let (at, row) = self.near.rows.get(row).copied().unwrap_or_default();
            let row = if is_tall { row } else { row.wrapping_shr(1) };
            let next = self.block(self.near.left.map(|_| at));
            next.map(|own| count(own, row.wrapping_mul(2).wrapping_add(1)))
        };
        let above = if spot > 1 {
            Some(count(own, spot.wrapping_sub(2)))
        } else {
            let last = if is_tall { 6usize } else { 2 };
            self.block(self.near.above).map(|own| count(own, spot.wrapping_add(last)))
        };
        [left, above]
    }
}

fn put_count(own: &mut Block, plane: usize, spot: usize, count: u8) {
    if let Some(to) = own.counts.get_mut(plane).and_then(|own| own.get_mut(spot)) {
        *to = count;
    }
}

fn put_first(own: &mut Block, plane: usize, bit: u8, count: u8) {
    if let Some(to) = own.firsts.get_mut(plane).filter(|_| count > 0) {
        *to = count;
        own.slowest |= bit;
    }
}

/// See [`Codes::choice`]: of nine squares, of which the first of each row and the first row are of others.
fn count_of(chosen: &[bool; 9], at: usize) -> u8 {
    let get = |by: usize| chosen.get(at.wrapping_sub(by)).copied().unwrap_or(false);
    u8::from(get(1)).wrapping_add(u8::from(get(3)).wrapping_mul(2))
}

fn store(around: &Around, list: usize, motion: &mut Motion, steps: &mut Steps) {
    if let (Some(vectors), Some(refs)) = (motion.vectors.get_mut(list), motion.refs.get_mut(list)) {
        around.store(vectors, refs);
    }
    if let Some(steps) = steps.get_mut(list) {
        around.store_steps(steps);
    }
}

/// What lists the first part of a macroblock is made of, and the second, if there is one; and whether they are side by side: if it has
/// no quarters (Tables 7-13 and 7-14).
fn halves(kind: Kind, made: u32) -> Option<(u8, u8, bool)> {
    if kind != Kind::Two {
        return match made {
            0 => Some((1, 0, false)),
            1 => Some((1, 1, false)),
            2 => Some((1, 1, true)),
            _ => None,
        };
    }
    let is_tall = made & 1 == 1;
    let (first, second) = match made {
        1 => (1, 0),
        2 => (2, 0),
        3 => (3, 0),
        4 | 5 => (1, 1),
        6 | 7 => (2, 2),
        8 | 9 => (1, 2),
        10 | 11 => (2, 1),
        12 | 13 => (1, 3),
        14 | 15 => (2, 3),
        16 | 17 => (3, 1),
        18 | 19 => (3, 2),
        20 | 21 => (3, 3),
        _ => return None,
    };
    Some((first, second, is_tall && made > 3))
}

/// `sub_mb_type` (Tables 7-17 and 7-18).
fn quarter_of(kind: Kind, part: u32) -> Result<Quarter, Error> {
    let own = |lists: u8, wide: usize, high: usize| Quarter { lists, wide, high, is_direct: false };
    let wrong = Error::Corrupt("a kind of parts of a macroblock");
    if kind != Kind::Two {
        return Ok(match part {
            0 => own(1, 2, 2),
            1 => own(1, 2, 1),
            2 => own(1, 1, 2),
            3 => own(1, 1, 1),
            _ => return Err(wrong),
        });
    }
    Ok(match part {
        0 => Quarter { is_direct: true, ..Quarter::default() },
        1 => own(1, 2, 2),
        2 => own(2, 2, 2),
        3 => own(3, 2, 2),
        4 => own(1, 2, 1),
        5 => own(1, 1, 2),
        6 => own(2, 2, 1),
        7 => own(2, 1, 2),
        8 => own(3, 2, 1),
        9 => own(3, 1, 2),
        10 => own(1, 1, 1),
        11 => own(2, 1, 1),
        12 => own(3, 1, 1),
        _ => return Err(wrong),
    })
}
