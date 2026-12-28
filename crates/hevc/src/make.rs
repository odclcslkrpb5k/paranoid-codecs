//! The samples of a picture, square by square, from what was read of it.

use crate::blend::{Room, Spot, View};
use crate::frame::{Frame, Sample, Shape};
use crate::grid::{Kind, Map, Square};
use crate::predict::{self, MOST_ROUND, Round, Way};
use crate::sets::{Sequence, Settings};
use crate::slice::MOST;
use crate::transform::{Block, transform};
use crate::weights::Weights;
use crate::works::{One, Rest, Work, Works};
use crate::{Error, at, many, size};
use std::sync::Arc;

/// Lines of a plane, one after the other.
pub(crate) struct Plane<T> {
    pub(crate) samples: Vec<T>,
    pub(crate) stride: usize,
}

impl<T: Sample> Plane<T> {
    #[inline]
    pub(crate) fn row(&mut self, x: usize, y: usize, count: usize) -> &mut [T] {
        let from = y.wrapping_mul(self.stride).wrapping_add(x);
        self.samples.get_mut(from..from.saturating_add(count)).unwrap_or_default()
    }

    #[inline]
    pub(crate) fn line(&self, x: usize, y: usize, count: usize) -> &[T] {
        let from = y.wrapping_mul(self.stride).wrapping_add(x);
        self.samples.get(from..from.saturating_add(count)).unwrap_or_default()
    }

    pub(crate) fn put(&mut self, x: usize, y: usize, v: T) {
        if let Some(slot) = self.samples.get_mut(y.wrapping_mul(self.stride).wrapping_add(x)) {
            *slot = v;
        }
    }
}

/// The pictures of a slice's lists, by our numbers; and how much each counts, if that is said.
pub(crate) struct Lists {
    pub(crate) numbers: [[Option<usize>; MOST]; 2],
    pub(crate) weights: Option<Weights>,
}

/// These pictures themselves; none where one is missing.
pub(crate) type Frames = [[Option<Arc<Frame>>; MOST]; 2];

/// All that a picture is made from.
pub(crate) struct Whole<'a> {
    pub(crate) shape: Shape,
    pub(crate) sequence: &'a Sequence,
    pub(crate) settings: &'a Settings,
    pub(crate) map: &'a Map,
    pub(crate) works: &'a Works,
    /// By [`crate::slice::Slice::lists`].
    pub(crate) lists: &'a [Lists],
    pub(crate) frames: &'a [Frames],
    /// Something of it is missing: another picture, or nothing, is in its place.
    pub(crate) is_all: bool,
    pub(crate) spare: Option<&'a Frame>,
}

/// Room for what is made.
pub(crate) struct Maker<T> {
    /// A row of the largest squares, with some lines of the one above it.
    pub(crate) planes: [Plane<T>; 3],
    block: Vec<i32>,
    /// How much there is of each wave in a square: nothing, but while one is made.
    waves: Vec<i16>,
    light: Vec<i32>,
    room: Room<T>,
    /// Which pictures it is for.
    like: (Shape, u32),
}

/// So many lines of the row above are with a row: what the filters of edges and offsets look at (see [`crate::rows`]).
pub(crate) const ABOVE: usize = 5;

impl<T: Sample> Maker<T> {
    pub(crate) fn new(whole: &Whole<'_>) -> Result<Self, Error> {
        let grid = &whole.map.grid;
        let one = |plane: usize| {
            if plane >= whole.shape.count() {
                return Ok::<_, Error>(Plane { samples: Vec::new(), stride: 0 });
            }
            let (x_by, y_by) = whole.shape.format.shifts(plane);
            let stride = size(grid.across.wrapping_shl(grid.side).wrapping_shr(x_by));
            let lines = size(1u32.wrapping_shl(grid.side).wrapping_shr(y_by));
            let count = lines.wrapping_add(ABOVE).checked_mul(stride).ok_or(Error::OutOfMemory)?;
            Ok(Plane { samples: many(count, T::default())?, stride })
        };
        Ok(Self {
            planes: [one(0)?, one(1)?, one(2)?],
            block: many(crate::transform::MOST, 0)?,
            waves: many(crate::transform::MOST, 0)?,
            light: many(crate::transform::MOST, 0)?,
            room: Room::new()?,
            like: (whole.shape, grid.side),
        })
    }

    pub(crate) fn is_for(&self, whole: &Whole<'_>) -> bool {
        self.like == (whole.shape, whole.map.grid.side)
    }

    /// Makes a square of the picture.
    pub(crate) fn square(&mut self, whole: &Whole<'_>, col: u32, row: u32) {
        let map = whole.map;
        let which = row.wrapping_mul(map.grid.across).wrapping_add(col);
        let Some(square) = map.squares.get(size(which)) else { return };
        let corner = (col.wrapping_shl(map.grid.side), row.wrapping_shl(map.grid.side));
        if !whole.is_all {
            self.missing(whole, corner);
        }
        let mut numbers = whole.works.numbers.get(square.from.numbers..).unwrap_or_default();
        let mut stored = whole.works.stored.get(square.from.stored..).unwrap_or_default();
        for work in whole.works.between(square.from, square.to) {
            match *work {
                Work::One(own) => {
                    let count = usize::from(own.count);
                    let (now, rest) = numbers.split_at_checked(count).unwrap_or_default();
                    numbers = rest;
                    self.one(whole, corner, own, now);
                }
                Work::Take { x, y, wide, high } => {
                    let area = [x, y, wide, high].map(u32::from);
                    self.take(whole, square, corner, area);
                }
                Work::Stored { x, y, side } => {
                    let place = (u32::from(x), u32::from(y));
                    stored = self.stored(whole, place, (corner.0, side.into()), stored);
                }
            }
        }
    }

    /// Puts what another picture has in the place of a square, or the middle of all levels.
    fn missing(&mut self, whole: &Whole<'_>, (left, top): (u32, u32)) {
        let side = 1u32.wrapping_shl(whole.map.grid.side);
        let spare = whole.spare.filter(|own| own.shape.is_like(&whole.shape));
        let spare = spare.and_then(|own| T::planes(&own.planes));
        for number in 0..whole.shape.count() {
            let (x_by, y_by) = whole.shape.format.shifts(number);
            let depth = u32::from(whole.shape.depth(number));
            let middle = T::narrow(1u16.wrapping_shl(depth.wrapping_sub(1)));
            let (wide, high) = whole.shape.plane(number);
            let (x, y) = (size(left.wrapping_shr(x_by)), size(top.wrapping_shr(y_by)));
            let (across, down) = (size(side.wrapping_shr(x_by)), size(side.wrapping_shr(y_by)));
            let Some(plane) = self.planes.get_mut(number) else { return };
            for line in 0..down {
                let to = plane.row(x, line.wrapping_add(ABOVE), across);
                to.fill(middle);
                let line = y.wrapping_add(line);
                let count = across.min(wide.saturating_sub(x));
                let own = spare.filter(|_| line < high).map(|own| own.line(number, line));
                let own = own.and_then(|own| own.get(x..x.wrapping_add(count)));
                to.iter_mut().zip(own.unwrap_or_default()).for_each(|(to, own)| *to = *own);
            }
        }
    }

    /// Samples as they are.
    fn stored<'b>(
        &mut self,
        whole: &Whole<'_>,
        (x, y): (u32, u32),
        (left, side): (u32, u32),
        mut all: &'b [u16],
    ) -> &'b [u16] {
        for (number, plane) in (0..whole.shape.count()).zip(&mut self.planes) {
            let (x_by, y_by) = whole.shape.format.shifts(number);
            let count = size(side.wrapping_shr(x_by));
            let x = size(left.wrapping_add(x).wrapping_shr(x_by));
            for line in 0..size(side.wrapping_shr(y_by)) {
                let y = size(y.wrapping_shr(y_by)).wrapping_add(line).wrapping_add(ABOVE);
                let (own, rest) = all.split_at_checked(count).unwrap_or_default();
                all = rest;
                for (to, &own) in plane.row(x, y, count).iter_mut().zip(own) {
                    *to = T::narrow(own);
                }
            }
        }
        all
    }

    /// The samples of a part that is made of others.
    fn take(
        &mut self,
        whole: &Whole<'_>,
        square: &Square,
        (left, top): (u32, u32),
        [x, y, wide, high]: [u32; 4],
    ) {
        let motion = whole.map.motion(left.wrapping_add(x), top.wrapping_add(y));
        let Some(lists) = whole.map.slice_of(square).map(|own| own.lists) else { return };
        let frames = whole.frames.get(lists);
        let weights = whole.lists.get(lists).and_then(|own| own.weights.as_ref());
        let is_used = motion.which.map(|own| own.is_some());
        for (number, plane) in (0..whole.shape.count()).zip(&mut self.planes) {
            let depth = whole.shape.depth(number);
            let shifts = whole.shape.format.shifts(number);
            let size_of = whole.shape.plane(number);
            let mut spot = Spot {
                x: left.wrapping_add(x).wrapping_shr(shifts.0),
                y: top.wrapping_add(y).wrapping_shr(shifts.1),
                wide: size(wide.wrapping_shr(shifts.0)),
                high: size(high.wrapping_shr(shifts.1)),
            };
            // (Where it is in the picture, for what it is taken from; and in the row, for where it is put.)
            let mut to = spot;
            to.y = y.wrapping_shr(shifts.1).wrapping_add(u32::try_from(ABOVE).unwrap_or(0));
            spot.y = top.wrapping_shr(shifts.1).wrapping_add(y.wrapping_shr(shifts.1));
            let view = |list: usize| {
                let which = usize::from(at(&motion.which, list)?);
                let frame = frames?.get(list)?.get(which)?.as_ref()?;
                Some(View {
                    bands: T::planes(&frame.planes)?,
                    plane: number,
                    wide: size_of.0,
                    high: size_of.1,
                    shifts,
                })
            };
            let views = [view(0), view(1)];
            if weights.is_none() && is_used != [true; 2] {
                let list = usize::from(!is_used[0]);
                let by = at(&motion.vectors, list);
                if let Some(view) = at(&views, list)
                    && self.room.copy(&view, plane, (spot, to), by)
                {
                    continue;
                }
            }
            for (list, view) in (0..2usize).zip(&views) {
                if at(&is_used, list) {
                    self.room.take(list, view.as_ref(), spot, at(&motion.vectors, list), depth);
                }
            }
            if let Some(weights) = weights {
                let mut own = [None; 2];
                for (slot, (list, which)) in
                    own.iter_mut().zip(weights.all.iter().zip(motion.which))
                {
                    let weight = which.and_then(|which| list.get(usize::from(which))?.get(number));
                    *slot = weight.copied();
                }
                let bits = if number == 0 { weights.shifts[0] } else { weights.shifts[1] };
                self.room.put_weighted(plane, to, own, (bits, depth));
            } else {
                self.room.put(plane, to, is_used, depth);
            }
        }
    }

    /// Predicts one square of a plane, and adds what is said of how it differs.
    fn one(
        &mut self,
        whole: &Whole<'_>,
        (left, top): (u32, u32),
        own: One,
        numbers: &[(u16, i16)],
    ) {
        let number = usize::from(own.plane);
        let (x_by, y_by) = whole.shape.format.shifts(number);
        let depth = whole.shape.depth(number);
        let x = left.wrapping_shr(x_by).wrapping_add(own.x.into());
        let y = top.wrapping_shr(y_by).wrapping_add(own.y.into());
        let line = usize::from(own.y).wrapping_add(ABOVE);
        let side = 1u32.wrapping_shl(own.log2.into());
        if let Some(mode) = own.mode {
            let range = whole.sequence.range;
            let round = self.round(whole, number, (x, y, line), side, depth);
            let halved = whole.shape.format.halved.0;
            let way = Way {
                mode,
                smooth: !range.rough && (number == 0 || !halved),
                line: whole.sequence.smooth && number == 0,
                edges: number == 0
                    && !whole.sequence.hard_edges
                    && !(range.differences && own.is_exact && mode != predict::EVEN),
                depth,
            };
            if let Some(plane) = self.planes.get_mut(number) {
                predict::predict(plane, (size(x), line), size(side), round, way);
            }
        }
        let count = size(side).wrapping_mul(size(side));
        let is_there = own.rest != Rest::None;
        if is_there {
            self.rest(whole, own, numbers, depth);
        }
        if number == 0 && whole.settings.from_light {
            for (slot, &own) in self.light.iter_mut().zip(&self.block).take(count) {
                *slot = if is_there { own } else { 0 };
            }
        }
        if own.scale != 0 {
            // (§8.6.6.)
            let format = whole.shape.format;
            for (slot, &light) in self.block.iter_mut().zip(&self.light).take(count) {
                let light = light.wrapping_shl(format.colour_depth.into());
                let light = light.wrapping_shr(format.depth.into());
                let base = if is_there { *slot } else { 0 };
                let more = i32::from(own.scale).wrapping_mul(light).wrapping_shr(3);
                *slot = base.wrapping_add(more);
            }
        }
        if !is_there && own.scale == 0 {
            return;
        }
        let most = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
        let Some(plane) = self.planes.get_mut(number) else { return };
        let rows = line..line.saturating_add(size(side));
        for (row, by) in rows.zip(self.block.chunks_exact(size(side).max(1))) {
            for (slot, &by) in plane.row(size(x), row, size(side)).iter_mut().zip(by) {
                let own: i32 = (*slot).into();
                *slot = T::near(own.wrapping_add(by), most);
            }
        }
    }

    /// How a square differs from what is predicted (§8.6.2).
    fn rest(&mut self, whole: &Whole<'_>, own: One, numbers: &[(u16, i16)], depth: u8) {
        let side = size(1u32.wrapping_shl(own.log2.into()));
        let count = side.wrapping_mul(side);
        let Some(block) = self.block.first_chunk_mut::<{ crate::transform::MOST }>() else {
            return;
        };
        let shift = 20u32.wrapping_sub(depth.into());
        if own.rest == Rest::Waves {
            let Some(waves) = self.waves.first_chunk_mut::<{ crate::transform::MOST }>() else {
                return;
            };
            for &(place, v) in numbers {
                if let Some(slot) = waves.get_mut(usize::from(place)) {
                    *slot = v;
                }
            }
            let far = (own.far.0.into(), own.far.1.into());
            let is_small = own.plane == 0 && side == 4 && own.mode.is_some();
            transform(waves, block, side, far, shift, is_small);
            for &(place, _) in numbers {
                if let Some(slot) = waves.get_mut(usize::from(place)) {
                    *slot = 0;
                }
            }
            return;
        }
        block.iter_mut().take(count).for_each(|slot| *slot = 0);
        for &(place, v) in numbers {
            if let Some(slot) = block.get_mut(usize::from(place)) {
                *slot = v.into();
            }
        }
        let rotate = whole.sequence.range.rotate && side == 4 && own.mode.is_some();
        if let Some(all) = block.get_mut(..16).filter(|_| rotate) {
            all.reverse();
        }
        if own.rest == Rest::Steps {
            let half = 1i32.wrapping_shl(shift.wrapping_sub(1));
            let up = u32::from(own.log2).wrapping_add(5);
            for slot in block.iter_mut().take(count) {
                *slot = slot.wrapping_shl(up).wrapping_add(half).wrapping_shr(shift);
            }
        }
        if let Some(down) = own.differences {
            add_up(block, side, down);
        }
    }

    /// The samples round a square; those that are not there are as the nearest that are (§8.4.4.2.2).
    fn round(
        &self,
        whole: &Whole<'_>,
        number: usize,
        (x, y, line): (u32, u32, usize),
        side: u32,
        depth: u8,
    ) -> Round {
        let (x_by, y_by) = whole.shape.format.shifts(number);
        let own = (x.wrapping_shl(x_by), y.wrapping_shl(y_by));
        let alone = whole.settings.others.own_alone;
        let map = whole.map;
        let there = |x: u32, y: u32| {
            let (x, y) = (x.wrapping_shl(x_by), y.wrapping_shl(y_by));
            map.is_there(own, (x, y)) && !(alone && map.cell(x, y).kind != Kind::Own)
        };
        let middle = 1u16.wrapping_shl(u32::from(depth).wrapping_sub(1));
        let Some(plane) = self.planes.get(number) else { return [middle; MOST_ROUND] };
        let mut filled = Filled { round: [middle; MOST_ROUND], count: 0, last: None };
        let (tall, long) = (4u32.wrapping_shr(y_by), 4u32.wrapping_shr(x_by));
        let (left, above) = (x.wrapping_sub(1), y.wrapping_sub(1));
        let twice = side.wrapping_mul(2);
        // How many are there from one of them on: all that come after one that is not there are not there either, as they are stored later;
        // but of those beside the square itself all are or none.
        let reach = |is_there: &dyn Fn(u32) -> bool, each: u32| {
            let mut reach = if is_there(0) { side } else { 0 };
            while (side..twice).contains(&reach) && is_there(reach) {
                reach = reach.wrapping_add(each);
            }
            reach
        };
        // From below up, at the left; then the corner; then above.
        let is_left = |by: u32| x > 0 && there(left, y.wrapping_add(by));
        let column = |filled: &mut Filled, from: u32, to: u32, is_there: bool| {
            let count = size(to.wrapping_sub(from));
            if !is_there {
                filled.miss(count);
                return;
            }
            let first = line.wrapping_add(size(from)).wrapping_mul(plane.stride);
            let own = plane.samples.get(first.wrapping_add(size(left))..).unwrap_or_default();
            // (A sample of each row.)
            let each = own.chunks(plane.stride.max(1)).filter_map(|own| own.first());
            filled.put(count, each.take(count), true);
        };
        if alone {
            for i in (0..twice.checked_div(tall).unwrap_or(0)).rev() {
                let from = i.wrapping_mul(tall);
                column(&mut filled, from, from.wrapping_add(tall), is_left(from));
            }
        } else {
            let reach = reach(&is_left, tall);
            column(&mut filled, reach, twice, false);
            column(&mut filled, 0, reach, true);
        }
        let before = line.wrapping_sub(1);
        if x > 0 && y > 0 && there(left, above) {
            filled.put(1, plane.line(size(left), before, 1).iter(), false);
        } else {
            filled.miss(1);
        }
        let is_above = |by: u32| y > 0 && there(x.wrapping_add(by), above);
        let row = |filled: &mut Filled, from: u32, to: u32, is_there: bool| {
            let count = size(to.wrapping_sub(from));
            if is_there {
                let own = plane.line(size(x.wrapping_add(from)), before, count);
                filled.put(count, own.iter(), false);
            } else {
                filled.miss(count);
            }
        };
        if alone || !is_above(0) {
            // (A slice may begin between those above the square and those after them.)
            for i in 0..twice.checked_div(long).unwrap_or(0) {
                let from = i.wrapping_mul(long);
                row(&mut filled, from, from.wrapping_add(long), is_above(from));
            }
        } else {
            let reach = reach(&is_above, long);
            row(&mut filled, 0, reach, true);
            row(&mut filled, reach, twice, false);
        }
        filled.round
    }
}

/// Samples round a square while they are gathered.
struct Filled {
    round: Round,
    count: usize,
    /// The last that was there.
    last: Option<u16>,
}

impl Filled {
    /// So many are not there: they are as the last one that is.
    fn miss(&mut self, count: usize) {
        let end = self.count.wrapping_add(count);
        if let Some(last) = self.last {
            self.round.get_mut(self.count..end).unwrap_or_default().fill(last);
        }
        self.count = end;
    }

    /// So many are, given from the first on or from the last.
    fn put<'a, T: Sample>(
        &mut self,
        count: usize,
        own: impl Iterator<Item = &'a T>,
        is_back: bool,
    ) {
        let end = self.count.wrapping_add(count);
        let slots = self.round.get_mut(self.count..end).unwrap_or_default();
        if is_back {
            slots.iter_mut().rev().zip(own).for_each(|(to, own)| *to = own.wide().cast_unsigned());
        } else {
            slots.iter_mut().zip(own).for_each(|(to, own)| *to = own.wide().cast_unsigned());
        }
        let (first, last) = (slots.first().copied(), slots.last().copied());
        // (Those before the first that is there are as that.)
        if self.last.is_none()
            && let Some(first) = first
        {
            self.round.get_mut(..self.count).unwrap_or_default().fill(first);
        }
        self.last = last.or(self.last);
        self.count = end;
    }
}

/// Each sample says how it differs from the one before it (§8.6.5).
fn add_up(block: &mut Block, side: usize, down: bool) {
    let apart = if down { side } else { 1 };
    for i in 0..side.wrapping_mul(side) {
        let first = if down { i < side } else { i.checked_rem(side) == Some(0) };
        if first {
            continue;
        }
        let before = at(block, i.wrapping_sub(apart));
        if let Some(slot) = block.get_mut(i) {
            *slot = slot.wrapping_add(before);
        }
    }
}
