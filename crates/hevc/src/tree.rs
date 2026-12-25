//! A slice's squares, and the blocks they are split into (§7.3.8).

use crate::bits::Bits;
use crate::cabac::{self, Cabac, Codes};
use crate::edges::colour_step;
use crate::grid::{Map, Offsets};
use crate::predict::{self, MOST_ROUND, Round, Way};
use crate::residual::{Numbers, What};
use crate::sets::{Sequence, Settings, Stored};
use crate::slice::Slice;
use crate::{Error, Plane, at, size};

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
    pub(crate) map: &'a mut Map,
    pub(crate) planes: &'a mut [Plane; 3],
    pub(crate) numbers: &'a mut Numbers,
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
struct Block {
    x: u32,
    y: u32,
    side: u32,
    /// It is stored without loss.
    exact: bool,
    /// It has four parts, each predicted by itself.
    parted: bool,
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

/// Decodes a slice from the square that is `from` on; `dependent`: it goes on from the one before.
pub(crate) fn slice(
    (sequence, settings): (&Sequence, &Settings),
    (slice, from, dependent): (Slice, u32, bool),
    cabac: Cabac<'_>,
    (map, planes, numbers): (&mut Map, &mut [Plane; 3], &mut Numbers),
    carried: &mut Carried,
) -> Result<(), Error> {
    let fresh = Codes::new(slice.step);
    let codes = carried.codes.filter(|_| dependent).unwrap_or(fresh);
    let mut tree = Tree {
        sequence,
        settings,
        slice,
        map,
        planes,
        numbers,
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
    let mut after = tree.map.grid.place(from).0;
    let mut first = true;
    loop {
        let which = tree.map.grid.stored(after).ok_or(Error::Corrupt("a slice without an end"))?;
        let (_, tile, begins) = tree.map.grid.place(which);
        let across = tree.map.grid.across.max(1);
        let col = which.checked_rem(across).unwrap_or(0);
        let before = after.checked_sub(1).and_then(|own| tree.map.grid.stored(own));
        let new_tile = before.is_none_or(|own| tree.map.grid.place(own).1 != tile);
        let new_row = settings.rows_apart && col == begins;
        if tree.map.square(which).slice.is_some() {
            return Err(Error::Corrupt("a square that is there already"));
        }
        if let Some(slot) = tree.map.squares.get_mut(size(which)) {
            slot.slice = Some(slice);
        }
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
        tree.square(which)?;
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
                let same = self.map.square(self.map.square_of(other.0, other.1)).offsets;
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
        let parted = log2 == self.sequence.blocks.0 && !self.cabac.yes(cabac::PART);
        let mut own = Block {
            x,
            y,
            side,
            exact,
            parted,
            modes: [predict::EVEN; 4],
            colours: [(predict::EVEN, false); 4],
        };
        let stored = self
            .sequence
            .stored
            .filter(|own| !parted && (own.sizes.0..=own.sizes.1).contains(&log2));
        let mut kept = exact;
        self.edge((x, y), side);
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
        if let Some(why) = self.broken {
            return Err(Error::Corrupt(why));
        }
        if self.cabac.is_over() {
            return Err(Error::Truncated);
        }
        self.map.some_kept |= kept;
        self.last_step = self.step;
        let step = i8::try_from(self.step).unwrap_or(0);
        self.map.change((x, y), side, |cell| {
            (cell.depth, cell.kept, cell.step) = (depth, kept, step);
        });
        Ok(())
    }

    /// Samples as they are (§7.3.8.7).
    fn stored(&mut self, stored: Stored, (x, y): (u32, u32), side: u32) -> Result<(), Error> {
        let begin = self.cabac.next_byte();
        let mut bits = Bits::new(self.cabac.rest(begin));
        let format = self.sequence.format;
        for (number, plane) in (0..if format.grey { 1usize } else { 3 }).zip(self.planes.iter_mut())
        {
            let (x_by, y_by) = format.shifts(number);
            let (own, depth) = if number == 0 {
                (stored.depths.0, format.depth)
            } else {
                (stored.depths.1, format.colour_depth)
            };
            for row in 0..side.wrapping_shr(y_by) {
                let y = size(y.wrapping_shr(y_by).wrapping_add(row));
                let (x, count) = (size(x.wrapping_shr(x_by)), size(side.wrapping_shr(x_by)));
                for slot in plane.row(x, y, count) {
                    let v = u16::try_from(bits.number(own.into())?).unwrap_or(0);
                    *slot = v.wrapping_shl(u32::from(depth.wrapping_sub(own)));
                }
            }
        }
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

    /// Notes the edges at the left of a block and above it that are to be filtered (§8.7.2).
    fn edge(&mut self, (x, y): (u32, u32), side: u32) {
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
            let Some(slice) = self.map.square(then).slice else { return false };
            let tile = |which: u32| self.map.grid.place(which).1;
            (tile(now) == tile(then) || self.map.across_tiles)
                && (slice.from == self.slice.from || self.slice.across)
        };
        let left = x.is_multiple_of(8) && over(x, (x.wrapping_sub(1), y));
        let above = y.is_multiple_of(8) && over(y, (x, y.wrapping_sub(1)));
        let ends = side / 4;
        for i in 0..ends {
            let by = i.wrapping_mul(4);
            if left {
                self.map.change((x, y.wrapping_add(by)), 4, |cell| cell.left = true);
            }
            if above {
                self.map.change((x.wrapping_add(by), y), 4, |cell| cell.above = true);
            }
        }
    }

    /// §7.3.8.8.
    fn transforms(&mut self, own: &Block, mut part: Part) {
        let format = self.sequence.format;
        let log2 = part.side.trailing_zeros();
        let (least, largest) = self.sequence.transforms;
        let most = self.sequence.splits.wrapping_add(u32::from(own.parted));
        let split = if log2 <= largest
            && log2 > least
            && part.depth < most
            && !(own.parted && part.depth == 0)
        {
            self.cabac.yes(cabac::SPLIT_TRANSFORM.wrapping_add(size(5u32.wrapping_sub(log2))))
        } else {
            log2 > largest || own.parted && part.depth == 0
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
        // (Blocks of the picture itself always say it.)
        let which = cabac::LIGHT_THERE.wrapping_add(usize::from(part.depth == 0));
        let light = self.cabac.yes(which);
        self.unit(own, part, light);
    }

    /// §7.3.8.10.
    fn unit(&mut self, own: &Block, part: Part, light: bool) {
        let format = self.sequence.format;
        self.edge((part.x, part.y), part.side);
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

    /// Predicts one square of a plane, and adds what is said of how it differs.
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
        self.predict(own, number, place, side, mode);
        if there {
            let what = What {
                number,
                log2: side.trailing_zeros(),
                mode,
                exact: own.exact,
                step: self.step_of(number),
            };
            if let Err(why) = self.residual(what) {
                self.broken = Some(why);
                return;
            }
        }
        let count = size(side).wrapping_mul(size(side));
        if number == 0 && self.settings.from_light {
            self.numbers.keep(there, count);
        }
        if scale != 0 {
            let format = self.sequence.format;
            self.numbers.add_light(there, count, scale, (format.depth, format.colour_depth));
        }
        if !there && scale == 0 {
            return;
        }
        let format = self.sequence.format;
        let depth = if number == 0 { format.depth } else { format.colour_depth };
        let most = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
        let Some(samples) = self.planes.get_mut(number) else { return };
        let (x, y) = (size(place.0), size(place.1));
        for (row, by) in (0..size(side)).zip(self.numbers.block.chunks_exact(size(side).max(1))) {
            for (slot, &by) in samples.row(x, y.wrapping_add(row), size(side)).iter_mut().zip(by) {
                *slot =
                    u16::try_from(i32::from(*slot).wrapping_add(by).clamp(0, most)).unwrap_or(0);
            }
        }
    }

    fn predict(&mut self, own: &Block, number: usize, (x, y): (u32, u32), side: u32, mode: u8) {
        let format = self.sequence.format;
        let depth = if number == 0 { format.depth } else { format.colour_depth };
        let range = self.sequence.range;
        let round = self.round(number, (x, y), side, depth);
        let way = Way {
            mode,
            smooth: !range.rough && (number == 0 || !format.halved.0),
            line: self.sequence.smooth && number == 0,
            edges: number == 0
                && !self.sequence.hard_edges
                && !(range.differences && own.exact && mode != predict::EVEN),
            depth,
        };
        if let Some(plane) = self.planes.get_mut(number) {
            predict::predict(plane, (size(x), size(y)), size(side), round, way);
        }
    }

    /// The samples round a square; those that are not there are as the nearest that are (§8.4.4.2.2).
    fn round(&self, number: usize, (x, y): (u32, u32), side: u32, depth: u8) -> Round {
        let (x_by, y_by) = self.sequence.format.shifts(number);
        let mut round = [0u16; MOST_ROUND];
        let Some(plane) = self.planes.get(number) else { return round };
        let own = (x.wrapping_shl(x_by), y.wrapping_shl(y_by));
        let there =
            |x: u32, y: u32| self.map.is_there(own, (x.wrapping_shl(x_by), y.wrapping_shl(y_by)));
        let get = |x: u32, y: u32| {
            at(&plane.samples, size(y).wrapping_mul(plane.stride).wrapping_add(size(x)))
        };
        let (tall, long) = (4u32.wrapping_shr(y_by), 4u32.wrapping_shr(x_by));
        let twice = side.wrapping_mul(2);
        // How many there are up to now from the first, and the value of the last; before any: how many are not there.
        let mut missing = 0usize;
        let mut last = None;
        let mut count = 0usize;
        let mut put =
            |round: &mut Round, some: Option<&mut dyn Iterator<Item = u16>>, len: usize| {
                let slots = round.get_mut(count..count.wrapping_add(len)).unwrap_or_default();
                match (some, last) {
                    (Some(some), _) => {
                        for slot in slots {
                            *slot = some.next().unwrap_or(0);
                            last = Some(*slot);
                        }
                    }
                    (None, Some(last)) => slots.fill(last),
                    (None, None) => missing = missing.wrapping_add(len),
                }
                count = count.wrapping_add(len);
            };
        // From below up, at the left; then the corner; then above.
        for i in (0..twice.checked_div(tall).unwrap_or(0)).rev() {
            let from = y.wrapping_add(i.wrapping_mul(tall));
            let left = x.wrapping_sub(1);
            let len = size(tall);
            if x > 0 && there(left, from) {
                let mut each = (0..tall).rev().map(|i| get(left, from.wrapping_add(i)));
                put(&mut round, Some(&mut each), len);
            } else {
                put(&mut round, None, len);
            }
        }
        let (left, above) = (x.wrapping_sub(1), y.wrapping_sub(1));
        if x > 0 && y > 0 && there(left, above) {
            put(&mut round, Some(&mut std::iter::once(get(left, above))), 1);
        } else {
            put(&mut round, None, 1);
        }
        for i in 0..twice.checked_div(long).unwrap_or(0) {
            let from = x.wrapping_add(i.wrapping_mul(long));
            if y > 0 && there(from, above) {
                let mut each = (0..long).map(|i| get(from.wrapping_add(i), above));
                put(&mut round, Some(&mut each), size(long));
            } else {
                put(&mut round, None, size(long));
            }
        }
        let first = if missing >= size(twice).wrapping_mul(2).wrapping_add(1) {
            1u16.wrapping_shl(u32::from(depth).wrapping_sub(1))
        } else {
            at(&round, missing)
        };
        round.iter_mut().take(missing).for_each(|slot| *slot = first);
        round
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
