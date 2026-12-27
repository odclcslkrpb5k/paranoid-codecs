//! A slice's squares, and the blocks they are split into (§7.3.8).

use crate::bits::Bits;
use crate::cabac::{self, Cabac, Codes};
use crate::edges::colour_step;
use crate::frame::Olds;
use crate::grid::{Kind, Map, Offsets};
use crate::predict;
use crate::residual::{Told, What};
use crate::sets::{Sequence, Settings, Stored};
use crate::slice::Slice;
use crate::vectors::{Around, Made, Motion, Parts, is_edge};
use crate::works::{One, Rest, Work, Works};
use crate::{Error, at, size};
use std::sync::atomic::{AtomicBool, Ordering};

/// How colours are predicted: these, or as light is (`intra_chroma_pred_mode`, Table 8-2).
const COLOUR_MODES: [u8; 4] = [predict::PLANAR, predict::DOWN, predict::ACROSS, predict::EVEN];
/// The direction in the place of one that light has already.
const OTHER_MODE: u8 = 34;
/// Directions where colours have half the columns, but all rows (Table 8-3).
const HALF_MODES: [u8; 35] = [
    0, 1, 2, 2, 2, 2, 3, 5, 7, 8, 10, 12, 13, 15, 17, 18, 19, 20, 21, 22, 23, 23, 24, 24, 25, 25,
    26, 27, 27, 28, 28, 29, 29, 30, 31,
];

/// What goes on from one slice to those that depend on it, and from one row to the next.
#[derive(Default)]
pub(crate) struct Carried {
    /// The states at the end of the slice before.
    codes: Option<Codes>,
    /// The states after the second square of the last row, for the next.
    above: Option<Codes>,
    step: i32,
    pub(crate) slice: Option<Slice>,
}

pub(crate) struct Tree<'a> {
    pub(crate) sequence: &'a Sequence,
    pub(crate) settings: &'a Settings,
    pub(crate) slice: Slice,
    /// The other pictures that it is made of, if it is.
    made: Option<&'a Made<'a>>,
    pub(crate) map: &'a mut Map,
    pub(crate) works: &'a mut Works,
    /// The corner of the largest square at hand.
    corner: (u32, u32),
    pub(crate) cabac: Cabac<'a>,
    /// How coarse steps are: of the block before this one, of this one, and what they are likely to be in this group.
    last_step: i32,
    step: i32,
    likely_step: i32,
    step_there: bool,
    colour_step_there: bool,
    some_colour_steps: (i8, i8),
    broken: Option<&'static str>,
}

/// A block that is predicted.
#[derive(Clone, Copy)]
#[expect(clippy::struct_excessive_bools, reason = "what is said of a block, each apart")]
struct Block {
    x: u32,
    y: u32,
    side: u32,
    /// It is stored without loss.
    exact: bool,
    /// It has four parts, each predicted by itself.
    parted: bool,
    /// It is made of other pictures.
    made: bool,
    /// Its transforms are split at least once, and at most so often.
    split: bool,
    splits: u32,
    modes: [u8; 4],
    /// How colours are, and whether that is as light is.
    colours: [(u8, bool); 4],
}

/// Part of one, that is transformed.
#[derive(Clone, Copy)]
struct Part {
    x: u32,
    y: u32,
    side: u32,
    depth: u32,
    /// Where the four are that this is one of, and which it is.
    base: (u32, u32),
    which: usize,
    /// Whether there is something for the two colours, each in up to two squares one below the other.
    colours: [[bool; 2]; 2],
}

/// Decodes a slice from the square that is `from` on; `dependent`: it goes on from the one before; `made`: the other pictures that it is made of.
pub(crate) fn slice(
    (sequence, settings): (&Sequence, &Settings),
    (slice, from, dependent, made): (Slice, u32, bool, Option<&Made<'_>>),
    cabac: Cabac<'_>,
    (map, works): (&mut Map, &mut Works),
    (carried, old, stop): (&mut Carried, &Olds, &AtomicBool),
) -> Result<(), Error> {
    // (`initType`: 1 for one list and 2 for two, or the other way round.)
    let kind = made.map_or(0, |own| {
        if own.own.other_codes { 3usize.wrapping_sub(own.own.lists) } else { own.own.lists }
    });
    let fresh = Codes::new(kind, slice.step);
    let codes = carried.codes.filter(|_| dependent).unwrap_or(fresh);
    let mut tree = Tree {
        sequence,
        settings,
        slice,
        made,
        map,
        works,
        corner: (0, 0),
        cabac,
        last_step: if dependent { carried.step } else { slice.step },
        step: slice.step,
        likely_step: 0,
        step_there: false,
        colour_step_there: false,
        some_colour_steps: (0, 0),
        broken: None,
    };
    tree.cabac.codes = codes;
    let number = tree.map.begin_slice(slice)?;
    let mut after = tree.map.grid.place(from).0;
    let mut first = true;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let which = tree.map.grid.stored(after).ok_or(Error::Corrupt("a slice without an end"))?;
        let (_, tile, begins) = tree.map.grid.place(which);
        let across = tree.map.grid.across.max(1);
        let col = which.checked_rem(across).unwrap_or(0);
        let before = after.checked_sub(1).and_then(|own| tree.map.grid.stored(own));
        let new_tile = before.is_none_or(|own| tree.map.grid.place(own).1 != tile);
        let new_row = settings.rows_apart && col == begins;
        if tree.map.slice(which).is_some() {
            return Err(Error::Corrupt("a square that is there already"));
        }
        tree.map.begin_square(which, number, slice.from, tree.works.mark());
        if new_tile || new_row {
            if !first {
                let next = tree.cabac.next_byte();
                #[cfg(test)]
                tree.cabac.pen.iter().for_each(|pen| pen.borrow_mut().part());
                tree.cabac.begin(next);
            }
            let side = 1u32.wrapping_shl(tree.map.grid.side);
            let (x, y) = tree.corner(which);
            let there = !new_tile
                && tree.map.is_there((x, y), (x.wrapping_add(side), y.wrapping_sub(side)));
            // (It is not there for a slice that begins here, unless that is part of the same.)
            let kept = carried.above;
            tree.cabac.codes = kept.filter(|_| there).unwrap_or(fresh);
            tree.last_step = slice.step;
        }
        first = false;
        let done = tree.square(which);
        let row = tree.map.end_square(which, tree.works.mark());
        if tree.works.is_short {
            return Err(Error::OutOfMemory);
        }
        done?;
        if let Some(row) = row {
            old.tell(row, tree.map)?;
        }
        if let Some(why) = tree.broken {
            return Err(Error::Corrupt(why));
        }
        if tree.cabac.is_over() {
            return Err(Error::Truncated);
        }
        if settings.rows_apart && col == begins.wrapping_add(1) {
            carried.above = Some(tree.cabac.codes);
        }
        #[cfg(test)]
        tree.cabac.pen.iter().for_each(|pen| pen.borrow_mut().end_is_next(Some(after)));
        if tree.cabac.ends() {
            carried.codes = Some(tree.cabac.codes);
            carried.step = tree.last_step;
            return Ok(());
        }
        after = after.wrapping_add(1);
        let Some(next) = tree.map.grid.stored(after) else {
            return Err(Error::Corrupt("a slice without an end"));
        };
        let (_, next_tile, next_begins) = tree.map.grid.place(next);
        let next_col = next.checked_rem(across).unwrap_or(0);
        let parts = next_tile != tile || settings.rows_apart && next_col == next_begins;
        #[cfg(test)]
        tree.cabac.pen.iter().filter(|_| parts).for_each(|pen| pen.borrow_mut().end_is_next(None));
        if parts && !tree.cabac.ends() {
            return Err(Error::Corrupt("a part of a slice without an end"));
        }
    }
}

impl Tree<'_> {
    fn corner(&self, which: u32) -> (u32, u32) {
        let (across, side) = (self.map.grid.across, self.map.grid.side);
        let (col, row) = (which.checked_rem(across), which.checked_div(across));
        (col.unwrap_or(0).wrapping_shl(side), row.unwrap_or(0).wrapping_shl(side))
    }

    fn square(&mut self, which: u32) -> Result<(), Error> {
        let corner = self.corner(which);
        self.corner = corner;
        if self.slice.offsets.0 || self.slice.offsets.1 {
            self.offsets(which, corner);
        }
        self.split(corner, self.sequence.blocks.1, 0)
    }

    /// §7.3.8.3.
    fn offsets(&mut self, which: u32, (x, y): (u32, u32)) {
        let left = (x.wrapping_sub(1), y);
        let above = (x, y.wrapping_sub(1));
        for other in [left, above] {
            if self.map.is_there((x, y), other) && self.cabac.yes(cabac::SAO_MERGE) {
                let same = self.map.squares.get(size(self.map.square_of(other.0, other.1)));
                let same = same.map_or([Offsets::None; 3], |own| own.offsets);
                if let Some(slot) = self.map.squares.get_mut(size(which)) {
                    slot.offsets = same;
                }
                return;
            }
        }
        let mut all = [Offsets::None; 3];
        let (mut kind, mut line) = (0u32, 0u8);
        let format = self.sequence.format;
        for (number, slot) in (0..if format.grey { 1usize } else { 3 }).zip(all.iter_mut()) {
            let on = if number == 0 { self.slice.offsets.0 } else { self.slice.offsets.1 };
            if !on {
                continue;
            }
            if number < 2 {
                kind = u32::from(self.cabac.yes(cabac::SAO_TYPE));
                if kind == 1 {
                    kind = kind.wrapping_add(self.cabac.bits(1));
                }
            }
            if kind == 0 {
                continue;
            }
            let (depth, shift) = if number == 0 {
                (format.depth, self.settings.offset_shifts.0)
            } else {
                (format.colour_depth, self.settings.offset_shifts.1)
            };
            let most = 1i16.wrapping_shl(u32::from(depth.min(10)).wrapping_sub(5)).wrapping_sub(1);
            let mut list = [0i16; 4];
            for own in &mut list {
                while *own < most && self.cabac.bit() {
                    *own = own.wrapping_add(1);
                }
            }
            let signed = |v: i16, less: bool| {
                let v = v.wrapping_shl(shift);
                if less { v.wrapping_neg() } else { v }
            };
            *slot = if kind == 1 {
                for own in &mut list {
                    *own = signed(*own, *own != 0 && self.cabac.bit());
                }
                Offsets::Levels(u8::try_from(self.cabac.bits(5)).unwrap_or(0), list)
            } else {
                for (own, less) in list.iter_mut().zip([false, false, true, true]) {
                    *own = signed(*own, less);
                }
                if number < 2 {
                    line = u8::try_from(self.cabac.bits(2)).unwrap_or(0);
                }
                Offsets::Lines(line, list)
            };
        }
        if let Some(slot) = self.map.squares.get_mut(size(which)) {
            slot.offsets = all;
        }
    }

    /// §7.3.8.4: `log2` is its side, `depth` how often it was split.
    fn split(&mut self, (x, y): (u32, u32), log2: u32, depth: u8) -> Result<(), Error> {
        let side = 1u32.wrapping_shl(log2);
        let (wide, high) = self.sequence.size;
        let least = self.sequence.blocks.0;
        let inside = x.wrapping_add(side) <= wide && y.wrapping_add(side) <= high;
        let split = if inside && log2 > least {
            let deeper = |other: (u32, u32)| {
                usize::from(
                    self.map.is_there((x, y), other)
                        && self.map.cell(other.0, other.1).depth > depth,
                )
            };
            let which = deeper((x.wrapping_sub(1), y)).wrapping_add(deeper((x, y.wrapping_sub(1))));
            self.cabac.yes(cabac::SPLIT.wrapping_add(which))
        } else {
            log2 > least
        };
        let square = self.sequence.blocks.1;
        if log2 >= square.saturating_sub(self.settings.step_depth.unwrap_or(0)) {
            self.group((x, y));
        }
        let some = self.settings.some_colour_steps.map_or(0, |own| own.depth);
        if log2 >= square.saturating_sub(some) {
            self.colour_step_there = false;
        }
        if !split {
            return self.block((x, y), log2, depth);
        }
        let half = side / 2;
        for (x, y) in [
            (x, y),
            (x.wrapping_add(half), y),
            (x, y.wrapping_add(half)),
            (x.wrapping_add(half), y.wrapping_add(half)),
        ] {
            if x < wide && y < high {
                self.split((x, y), log2.wrapping_sub(1), depth.wrapping_add(1))?;
            }
        }
        Ok(())
    }

    /// Blocks that share their steps begin here: what these are likely to be, by those at the left and above (§8.6.1).
    fn group(&mut self, (x, y): (u32, u32)) {
        self.step_there = false;
        let inside = 1u32.wrapping_shl(self.sequence.blocks.1).wrapping_sub(1);
        // (In the same square all that is at the left or above is there.)
        let near = |there: bool, x: u32, y: u32| {
            if there { i32::from(self.map.cell(x, y).step) } else { self.last_step }
        };
        let left = near(x & inside != 0, x.wrapping_sub(1), y);
        let above = near(y & inside != 0, x, y.wrapping_sub(1));
        self.likely_step = left.wrapping_add(above).wrapping_add(1).wrapping_shr(1);
        self.step = self.likely_step;
    }

    /// §7.3.8.5.
    fn block(&mut self, (x, y): (u32, u32), log2: u32, depth: u8) -> Result<(), Error> {
        let side = 1u32.wrapping_shl(log2);
        let exact = self.settings.exact && self.cabac.yes(cabac::BYPASS);
        if let Some(made) = self.made {
            let skipped = self.skipped((x, y));
            if skipped || !self.cabac.yes(cabac::OWN) {
                return self.made_block(made, (x, y), (log2, depth), (exact, skipped));
            }
        }
        let parted = log2 == self.sequence.blocks.0 && !self.cabac.yes(cabac::PART);
        let mut own = Block {
            x,
            y,
            side,
            exact,
            parted,
            made: false,
            split: parted,
            splits: self.sequence.splits.1.wrapping_add(parted.into()),
            modes: [predict::EVEN; 4],
            colours: [(predict::EVEN, false); 4],
        };
        let stored = self
            .sequence
            .stored
            .filter(|own| !parted && (own.sizes.0..=own.sizes.1).contains(&log2));
        let mut kept = exact;
        self.edge((x, y), (side, side), true);
        if let Some(stored) = stored.filter(|_| self.cabac.ends()) {
            kept |= stored.kept;
            self.map.change((x, y), side, |cell| cell.mode = predict::EVEN);
            self.stored(stored, (x, y), side)?;
        } else {
            self.modes(&mut own);
            let part =
                Part { x, y, side, depth: 0, base: (x, y), which: 0, colours: [[true; 2]; 2] };
            self.transforms(&own, part);
        }
        self.end((x, y), side, depth, kept)
    }

    /// What is known of a block once it is there.
    fn end(&mut self, place: (u32, u32), side: u32, depth: u8, kept: bool) -> Result<(), Error> {
        if let Some(why) = self.broken {
            return Err(Error::Corrupt(why));
        }
        if self.cabac.is_over() {
            return Err(Error::Truncated);
        }
        self.map.some_kept |= kept;
        self.last_step = self.step;
        let step = i8::try_from(self.step).unwrap_or(0);
        self.map.change(place, side, |cell| {
            (cell.depth, cell.kept, cell.step) = (depth, kept, step);
        });
        Ok(())
    }

    /// Whether a block is like another and nothing else is said of it.
    fn skipped(&mut self, (x, y): (u32, u32)) -> bool {
        let near = |other: (u32, u32)| {
            let is_there = self.map.is_there((x, y), other);
            usize::from(is_there && self.map.cell(other.0, other.1).kind == Kind::Skipped)
        };
        let which = near((x.wrapping_sub(1), y)).wrapping_add(near((x, y.wrapping_sub(1))));
        self.cabac.yes(cabac::SKIPPED.wrapping_add(which))
    }

    /// A block that is made of other pictures.
    fn made_block(
        &mut self,
        made: &Made<'_>,
        (x, y): (u32, u32),
        (log2, depth): (u32, u8),
        (exact, skipped): (bool, bool),
    ) -> Result<(), Error> {
        let side = 1u32.wrapping_shl(log2);
        let kind = if skipped { Kind::Skipped } else { Kind::Others };
        self.map.change((x, y), side, |cell| (cell.kind, cell.mode) = (kind, predict::EVEN));
        let parts = if skipped { Parts::One } else { self.parts(log2) };
        let mut is_merged = skipped;
        for number in 0..4usize {
            let Some(area) = parts.area((x, y), side, number) else { break };
            let around = Around { map: self.map, made, block: (x, y, side), parts, number, area };
            let motion = if skipped || self.cabac.yes(cabac::MERGED) {
                is_merged = true;
                Some(around.merged(crate::vectors::choice(&mut self.cabac, made.own.choices)))
            } else {
                around.read(&mut self.cabac, depth)
            };
            let motion = motion.ok_or(Error::Corrupt("a vector that is too long"))?;
            self.map.set_motion(area, motion);
            self.edge((area.x, area.y), (area.wide, area.high), false);
            let within = |v: u32, from: u32| u8::try_from(v.wrapping_sub(from)).unwrap_or(0);
            self.works.push(Work::Take {
                x: within(area.x, self.corner.0),
                y: within(area.y, self.corner.1),
                wide: within(area.wide, 0),
                high: within(area.high, 0),
            });
        }
        self.edge((x, y), (side, side), true);
        let is_whole = parts == Parts::One && is_merged;
        if !skipped && (is_whole || self.cabac.yes(cabac::SOME_THERE)) {
            let splits = self.sequence.splits.0;
            let own = Block {
                x,
                y,
                side,
                exact,
                parted: false,
                made: true,
                split: splits == 0 && parts != Parts::One,
                splits,
                // (Any that is along no line.)
                modes: [predict::PLANAR; 4],
                colours: [(predict::PLANAR, true); 4],
            };
            let part =
                Part { x, y, side, depth: 0, base: (x, y), which: 0, colours: [[true; 2]; 2] };
            self.transforms(&own, part);
        }
        self.end((x, y), side, depth, exact)
    }

    /// How a block is parted that is made of others (§9.3.3.7).
    fn parts(&mut self, log2: u32) -> Parts {
        if self.cabac.yes(cabac::PART) {
            return Parts::One;
        }
        let rows = self.cabac.yes(cabac::PART_MORE);
        let whole = |rows: bool, quarters: u8| {
            if rows { Parts::Rows(quarters) } else { Parts::Columns(quarters) }
        };
        if log2 == self.sequence.blocks.0 {
            // (Four parts only if they are not too small.)
            let is_four = !rows && log2 > 3 && !self.cabac.yes(cabac::PART_MORE.wrapping_add(1));
            return if is_four { Parts::Four } else { whole(rows, 2) };
        }
        if !self.sequence.uneven || self.cabac.yes(cabac::PART_MORE.wrapping_add(2)) {
            return whole(rows, 2);
        }
        whole(rows, if self.cabac.bit() { 3 } else { 1 })
    }

    /// Samples as they are (§7.3.8.7).
    fn stored(&mut self, stored: Stored, (x, y): (u32, u32), side: u32) -> Result<(), Error> {
        let begin = self.cabac.next_byte();
        let mut bits = Bits::new(self.cabac.rest(begin));
        let format = self.sequence.format;
        let area = side.wrapping_mul(side);
        self.works.store(size(area.wrapping_mul(3)))?;
        for number in 0..if format.grey { 1usize } else { 3 } {
            let (x_by, y_by) = format.shifts(number);
            let (own, depth) = if number == 0 {
                (stored.depths.0, format.depth)
            } else {
                (stored.depths.1, format.colour_depth)
            };
            for _ in 0..area.wrapping_shr(x_by).wrapping_shr(y_by) {
                let v = u16::try_from(bits.number(own.into())?).unwrap_or(0);
                self.works.stored.push(v.wrapping_shl(u32::from(depth.wrapping_sub(own))));
            }
        }
        let within = |v: u32, from: u32| u8::try_from(v.wrapping_sub(from)).unwrap_or(0);
        self.works.push(Work::Stored {
            x: within(x, self.corner.0),
            y: within(y, self.corner.1),
            side: within(side, 0),
        });
        self.cabac.begin(begin.saturating_add(bits.next_byte()));
        Ok(())
    }

    /// How a block's parts are predicted.
    fn modes(&mut self, own: &mut Block) {
        let count = if own.parted { 4 } else { 1 };
        let part = if own.parted { own.side / 2 } else { own.side };
        let mut likely = [false; 4];
        for slot in likely.iter_mut().take(count) {
            *slot = self.cabac.yes(cabac::LIKELY_MODE);
        }
        for (i, likely) in (0..count).zip(likely) {
            let place = own.part(i, part);
            let mode = self.mode(place, likely);
            if let Some(slot) = own.modes.get_mut(i) {
                *slot = mode;
            }
            self.map.change(place, part, |cell| cell.mode = mode);
        }
        let format = self.sequence.format;
        if format.grey {
            return;
        }
        let each = if format.halved.0 { 1 } else { count };
        for i in 0..each {
            let light = at(&own.modes, i);
            let as_light = !self.cabac.yes(cabac::COLOUR_MODE);
            let mode = if as_light {
                light
            } else {
                let mode = at(&COLOUR_MODES, size(self.cabac.bits(2)));
                if mode == light { OTHER_MODE } else { mode }
            };
            let half = format.halved == (true, false);
            let mode = if half { at(&HALF_MODES, usize::from(mode)) } else { mode };
            if let Some(slot) = own.colours.get_mut(i) {
                *slot = (mode, as_light);
            }
        }
    }

    /// §8.4.2.
    fn mode(&mut self, (x, y): (u32, u32), likely: bool) -> u8 {
        let near = |other: (u32, u32)| {
            if self.map.is_there((x, y), other) {
                self.map.cell(other.0, other.1).mode
            } else {
                predict::EVEN
            }
        };
        let left = near((x.wrapping_sub(1), y));
        // (Not of the squares above: a row of them would have to be kept.)
        let inside = y & 1u32.wrapping_shl(self.sequence.blocks.1).wrapping_sub(1) != 0;
        let above = if inside { near((x, y.wrapping_sub(1))) } else { predict::EVEN };
        let mut list = if left != above {
            let third = [predict::PLANAR, predict::EVEN, predict::DOWN];
            let third = third.into_iter().find(|own| *own != left && *own != above);
            [left, above, third.unwrap_or(predict::DOWN)]
        } else if left < 2 {
            [predict::PLANAR, predict::EVEN, predict::DOWN]
        } else {
            let next = |by: u8| (left.wrapping_add(by) & 31).wrapping_add(2);
            [left, next(29), next(31)]
        };
        if likely {
            let which =
                if self.cabac.bit() { usize::from(self.cabac.bit()).wrapping_add(1) } else { 0 };
            return at(&list, which);
        }
        list.sort_unstable();
        let mode = u8::try_from(self.cabac.bits(5)).unwrap_or(0);
        list.iter().fold(mode, |mode, own| mode.wrapping_add(u8::from(mode >= *own)))
    }

    /// How strong the edge is between two cells (§8.7.2.4): `whole` is one between blocks that are transformed.
    fn strength(&self, own: (u32, u32), other: (u32, u32), whole: bool) -> u8 {
        let (a, b) = (self.map.cell(own.0, own.1), self.map.cell(other.0, other.1));
        if a.kind == Kind::Own || b.kind == Kind::Own {
            return 2;
        }
        if whole && (a.coded || b.coded) {
            return 1;
        }
        let motions = (self.map.motion(own.0, own.1), self.map.motion(other.0, other.1));
        // (In the same square both are of the same slice, and so are the numbers of pictures.)
        let is_near = self.map.square_of(own.0, own.1) == self.map.square_of(other.0, other.1);
        if is_near && motions.0 == motions.1 {
            return 0;
        }
        let of = |(x, y): (u32, u32), motion: Motion| {
            let mut turns = [0i32; 2];
            let lists = self.map.turns((x, y)).into_iter().flatten().zip(motion.which);
            for (slot, (list, which)) in turns.iter_mut().zip(lists) {
                *slot = which.map_or(0, |which| at(list, which.into()).0);
            }
            (motion, turns)
        };
        u8::from(is_edge(of(own, motions.0), of(other, motions.1)))
    }

    /// Notes the edges at the left of a block and above it that are to be filtered (§8.7.2).
    fn edge(&mut self, (x, y): (u32, u32), (wide, high): (u32, u32), whole: bool) {
        if self.slice.strengths.off {
            return;
        }
        let inside = 1u32.wrapping_shl(self.sequence.blocks.1).wrapping_sub(1);
        let over = |v: u32, other: (u32, u32)| {
            if v == 0 {
                return false;
            }
            if v & inside != 0 {
                return true;
            }
            let (now, then) = (self.map.square_of(x, y), self.map.square_of(other.0, other.1));
            if self.map.slice(then).is_none() {
                return false;
            }
            let tile = |which: u32| self.map.grid.place(which).1;
            (tile(now) == tile(then) || self.map.across_tiles)
                && (self.map.is_same_slice(now, then) || self.slice.across)
        };
        let left = x.is_multiple_of(8) && over(x, (x.wrapping_sub(1), y));
        let above = y.is_multiple_of(8) && over(y, (x, y.wrapping_sub(1)));
        for by in (0..if left { high } else { 0 }).step_by(4) {
            let y = y.wrapping_add(by);
            let own = self.strength((x, y), (x.wrapping_sub(1), y), whole);
            self.map.set_edge((x, y), false, own);
        }
        for by in (0..if above { wide } else { 0 }).step_by(4) {
            let x = x.wrapping_add(by);
            let own = self.strength((x, y), (x, y.wrapping_sub(1)), whole);
            self.map.set_edge((x, y), true, own);
        }
    }

    /// §7.3.8.8.
    fn transforms(&mut self, own: &Block, mut part: Part) {
        let format = self.sequence.format;
        let log2 = part.side.trailing_zeros();
        let (least, largest) = self.sequence.transforms;
        let split = if log2 <= largest
            && log2 > least
            && part.depth < own.splits
            && !(own.split && part.depth == 0)
        {
            self.cabac.yes(cabac::SPLIT_TRANSFORM.wrapping_add(size(5u32.wrapping_sub(log2))))
        } else {
            log2 > largest || own.split && part.depth == 0
        };
        if format.grey {
            part.colours = [[false; 2]; 2];
        } else if log2 > 2 || !format.halved.0 {
            let half = format.halved == (true, false);
            let which = cabac::COLOUR_THERE.wrapping_add(size(part.depth.min(4)));
            for own in &mut part.colours {
                if own[0] || own[1] {
                    own[0] = self.cabac.yes(which);
                    own[1] = half && (!split || log2 == 3) && self.cabac.yes(which);
                }
            }
        }
        if split && log2 > 2 {
            let half = part.side / 2;
            for which in 0..4 {
                let (x, y) = quarter((part.x, part.y), half, which);
                self.transforms(
                    own,
                    Part {
                        x,
                        y,
                        side: half,
                        depth: part.depth.wrapping_add(1),
                        base: (part.x, part.y),
                        which,
                        colours: part.colours,
                    },
                );
            }
            return;
        }
        // (Where there is something, it is light if it is no colour.)
        let some = part.colours.iter().any(|own| own[0] || own[1]);
        let which = cabac::LIGHT_THERE.wrapping_add(usize::from(part.depth == 0));
        let light = own.made && part.depth == 0 && !some || self.cabac.yes(which);
        self.unit(own, part, light);
    }

    /// §7.3.8.10.
    fn unit(&mut self, own: &Block, part: Part, light: bool) {
        let format = self.sequence.format;
        if own.made {
            self.map.change((part.x, part.y), part.side, |cell| cell.coded = light);
        }
        self.edge((part.x, part.y), (part.side, part.side), true);
        let some = part.colours.iter().any(|own| own[0] || own[1]);
        if light || some {
            self.steps(some && !own.exact);
        }
        // Which of a parted block's four this is in.
        let which = if own.parted {
            let half = own.side / 2;
            let after = |v: u32, from: u32| usize::from(v.wrapping_sub(from) >= half);
            after(part.y, own.y).wrapping_mul(2).wrapping_add(after(part.x, own.x))
        } else {
            0
        };
        let mode = at(&own.modes, which);
        self.one(own, 0, (part.x, part.y), part.side, mode, light, 0);
        if format.grey {
            return;
        }
        let whole = !format.halved.0;
        let (place, side) = if whole {
            ((part.x, part.y), part.side)
        } else if part.side > 4 {
            ((part.x, part.y), part.side / 2)
        } else if part.which == 3 {
            (part.base, 4)
        } else {
            return;
        };
        let (mode, as_light) = at(&own.colours, if whole { which } else { 0 });
        for (number, there) in (1..3usize).zip(part.colours) {
            let scale = if self.settings.from_light && whole && light && as_light {
                self.scale(number)
            } else {
                0
            };
            let (x_by, y_by) = format.shifts(number);
            let (x, y) = (place.0.wrapping_shr(x_by), place.1.wrapping_shr(y_by));
            let count = if format.halved == (true, false) { 2 } else { 1 };
            for (there, y) in there.into_iter().zip([y, y.wrapping_add(side)]).take(count) {
                self.one(own, number, (x, y), side, mode, there, scale);
            }
        }
    }

    /// By how much of what light is off a colour is (§7.3.8.12), of 8ths.
    fn scale(&mut self, number: usize) -> i32 {
        let colour = number.wrapping_sub(1);
        let first = cabac::FROM_LIGHT.wrapping_add(colour.wrapping_mul(4));
        let mut size = 0u32;
        while size < 4 && self.cabac.yes(first.wrapping_add(crate::size(size))) {
            size = size.wrapping_add(1);
        }
        let Some(power) = size.checked_sub(1) else { return 0 };
        let much = 1i32.wrapping_shl(power);
        if self.cabac.yes(cabac::FROM_LIGHT_SIGN.wrapping_add(colour)) {
            much.wrapping_neg()
        } else {
            much
        }
    }

    /// §7.3.8.14, §7.3.8.15.
    fn steps(&mut self, colours: bool) {
        if self.settings.step_depth.is_some() && !self.step_there {
            self.step_there = true;
            let mut much = 0u32;
            while much < 5 && self.cabac.yes(cabac::STEP.wrapping_add(usize::from(much > 0))) {
                much = much.wrapping_add(1);
            }
            if much == 5 {
                let mut bits = 0u32;
                while bits < 8 && self.cabac.bit() {
                    much = much.wrapping_add(1u32.wrapping_shl(bits));
                    bits = bits.wrapping_add(1);
                }
                much = much.wrapping_add(self.cabac.bits(bits));
            }
            let much = much.cast_signed();
            let much = if much != 0 && self.cabac.bit() { much.wrapping_neg() } else { much };
            let lower = i32::from(self.sequence.format.depth).wrapping_sub(8).wrapping_mul(6);
            let all = lower.wrapping_add(52);
            if much.unsigned_abs() > all.unsigned_abs() {
                self.broken = Some("steps too far from those before");
                return;
            }
            let sum = self.likely_step.wrapping_add(much).wrapping_add(lower);
            self.step = sum.rem_euclid(all.max(1)).wrapping_sub(lower);
        }
        let Some(some) = self.settings.some_colour_steps else { return };
        if colours && self.slice.some_colour_steps && !self.colour_step_there {
            self.colour_step_there = true;
            self.some_colour_steps = (0, 0);
            if self.cabac.yes(cabac::COLOUR_STEP) {
                let mut which = 0usize;
                while which.wrapping_add(1) < some.count && self.cabac.yes(cabac::COLOUR_STEP_WHICH)
                {
                    which = which.wrapping_add(1);
                }
                self.some_colour_steps = at(&some.list, which);
            }
        }
    }

    /// How coarse steps are in a plane (§8.6.1), from 0 on.
    fn step_of(&self, number: usize) -> u32 {
        let format = self.sequence.format;
        let lower = |depth: u8| i32::from(depth).wrapping_sub(8).wrapping_mul(6);
        let (more, some) = match number {
            0 => return self.step.wrapping_add(lower(format.depth)).max(0).cast_unsigned(),
            1 => (self.slice.colour_steps.0, self.some_colour_steps.0),
            _ => (self.slice.colour_steps.1, self.some_colour_steps.1),
        };
        let lower = lower(format.colour_depth);
        let step = self.step.wrapping_add(more.into()).wrapping_add(some.into());
        let step = step.max(lower.wrapping_neg()).min(57);
        colour_step(step, format.halved == (true, true)).wrapping_add(lower).max(0).cast_unsigned()
    }

    /// Notes one square of a plane: how it is predicted, and how it differs.
    #[expect(clippy::too_many_arguments, reason = "a square, and all that is said of it")]
    fn one(
        &mut self,
        own: &Block,
        number: usize,
        place: (u32, u32),
        side: u32,
        mode: u8,
        there: bool,
        scale: i32,
    ) {
        let mut told = Told { rest: Rest::None, differences: None, far: (0, 0), count: 0 };
        if there {
            let what = What {
                number,
                log2: side.trailing_zeros(),
                mode,
                exact: own.exact,
                made: own.made,
                step: self.step_of(number),
            };
            match self.residual(what) {
                Ok(own) => told = own,
                Err(why) => {
                    self.broken = Some(why);
                    return;
                }
            }
        }
        if own.made && !there && scale == 0 {
            return;
        }
        let (x_by, y_by) = self.sequence.format.shifts(number);
        let within = |v: u32, from: u32| u8::try_from(v.wrapping_sub(from)).unwrap_or(0);
        self.works.push(Work::One(One {
            x: within(place.0, self.corner.0.wrapping_shr(x_by)),
            y: within(place.1, self.corner.1.wrapping_shr(y_by)),
            plane: u8::try_from(number).unwrap_or(0),
            log2: u8::try_from(side.trailing_zeros()).unwrap_or(0),
            mode: (!own.made).then_some(mode),
            rest: told.rest,
            is_exact: own.exact,
            differences: told.differences,
            scale: i8::try_from(scale).unwrap_or(0),
            far: told.far,
            count: told.count,
        }));
    }
}

impl Block {
    /// Where one of its parts is.
    fn part(&self, which: usize, side: u32) -> (u32, u32) {
        quarter((self.x, self.y), side, which)
    }
}

/// Where one of four squares of so large a side is.
fn quarter((x, y): (u32, u32), side: u32, which: usize) -> (u32, u32) {
    let by = |yes: bool| if yes { side } else { 0 };
    (x.wrapping_add(by(which & 1 == 1)), y.wrapping_add(by(which & 2 == 2)))
}
