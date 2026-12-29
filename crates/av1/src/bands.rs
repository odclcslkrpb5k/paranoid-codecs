//! A frame made from what was read of it, a row of squares at a time: its blocks, and then all filters, while its samples are near. So several threads
//! can each make a row.
//!
//! A row needs little of the one above it: for its blocks the last line as it was before all filters, up to the square after the one that is made; and
//! for the filters some lines more, once those of its own edges from side to side were filtered. What is final then is a region that begins and ends
//! [`EARLY`] lines before the row does: edges of the row below change fewer lines than that, and AV1 lays the strips that are mended out for just this.

use crate::apart::{next, rooms};
use crate::frame::{Frame, Mending};
use crate::make::{Hands, Maker};
use crate::mend::{self, EARLY, HIGH};
use crate::obu::stopped;
use crate::predict::Plane;
use crate::record::Record;
use crate::seen::{ALL, Shape};
use crate::sequence::Sequence;
use crate::tile::{Map, Past, size};
use crate::{Error, edges, lines, many, part, shown};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};

/// How many squares of the row above have to be done for one: that above it, and the next, whose samples may be seen from its last block.
const AHEAD: usize = 2;
/// How many lines the filter along lines looks at above a region, and below it.
const SEEN: usize = 2;
/// The rows of samples that are kept around a strip that is mended: two before it and two after it.
const KEPT: usize = 4;
/// The most strips a region has: two of a square of 128, and in the last row of a frame its last few lines may be one more.
const STRIPS: usize = 3;

/// What was read of a tile.
pub(crate) struct Tiled {
    /// Where it begins and ends: rows, and columns.
    pub(crate) rows: (u32, u32),
    pub(crate) cols: (u32, u32),
    /// Of each row of squares; the last may break off, if not all of it was there.
    pub(crate) records: Vec<Record>,
    pub(crate) is_whole: bool,
}

/// What a row of squares leaves for the one below it.
pub(crate) struct Joint {
    /// Its last line before all filters, and how many squares of it are done.
    line: [Vec<AtomicU16>; 3],
    done: Mutex<usize>,
    news: Condvar,
    /// Its last lines, once its edges are filtered; and the memory for them.
    tail: OnceLock<[Vec<u16>; 3]>,
    room: Mutex<[Vec<u16>; 3]>,
}

impl Joint {
    /// For planes whose lines are so long, and tails of so many samples.
    fn new(wide: [usize; 3], tails: [usize; 3]) -> Result<Self, Error> {
        let mut line = [const { Vec::new() }; 3];
        for (line, wide) in line.iter_mut().zip(wide) {
            line.try_reserve_exact(wide).map_err(|_e| Error::OutOfMemory)?;
            line.resize_with(wide, AtomicU16::default);
        }
        let [a, b, c] = tails;
        Ok(Self {
            line,
            done: Mutex::new(0),
            news: Condvar::new(),
            tail: OnceLock::new(),
            room: Mutex::new([many(a, 0)?, many(b, 0)?, many(c, 0)?]),
        })
    }

    fn wait(&self, squares: usize) {
        let mut done = self.done.lock().unwrap_or_else(PoisonError::into_inner);
        while *done < squares {
            done = self.news.wait(done).unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn tell(&self, squares: usize) {
        *self.done.lock().unwrap_or_else(PoisonError::into_inner) = squares;
        self.news.notify_all();
    }
}

/// Says that a row is done, whatever ended it: or whoever waits for it would for ever.
struct Ending<'l>(&'l Joint);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.0.tell(usize::MAX);
        // (It is there already, but for a row that was left.)
        let _it_is_there = self.0.tail.set([const { Vec::new() }; 3]);
    }
}

/// What a thread has to make rows.
pub(crate) struct Room {
    /// What it is for: frames of another need another.
    layout: Layout,
    hands: Hands,
    /// A row of squares, and some lines above it: see [`Whole::lead`].
    planes: [Plane; 3],
    strips: Vec<lines::Strip>,
    /// Only if anything is mended: what that needs; and the lines around strips as they were before the filter along lines.
    part: Option<mend::Part>,
    kept: [Vec<u16>; 3],
}

/// A square of a plane: its first column and row, and its sides.
#[derive(Clone, Copy)]
struct Square {
    from: (usize, usize),
    wide: usize,
    high: usize,
}

/// How a frame is laid out in rows of squares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    /// How many fours of samples the side of a square has, and how many the frame has across and down.
    side: u32,
    fours: (u32, u32),
    /// Whether colours have half the columns, and half the rows.
    halved: (bool, bool),
    /// How many samples a row of each plane has where it is made; none of a plane that isn't there.
    wide: [usize; 3],
    /// It can be made so: see [`Self::of`].
    in_rows: bool,
}

/// All that threads share.
#[derive(Clone, Copy)]
pub(crate) struct Whole<'w> {
    pub(crate) own: (&'w Frame, &'w Sequence),
    pub(crate) map: &'w Map,
    pub(crate) past: &'w Past<'w>,
    /// In their order.
    pub(crate) tiles: &'w [Option<Tiled>],
    pub(crate) joints: &'w [Joint],
    pub(crate) layout: Layout,
}

/// Makes a frame of all its tiles, on so many threads.
pub(crate) fn make(
    own: (&Frame, &Sequence),
    past: &Past<'_>,
    (map, planes): (&Map, &mut [Plane; 3]),
    tiles: &[Option<Tiled>],
    threads: usize,
) -> Result<(), Error> {
    let layout = Layout::of(own.0, own.1);
    let joints = layout.joints(Vec::new())?;
    let whole = Whole { own, map, past, tiles, joints: &joints, layout };
    let mut rooms = rooms(threads, || Room::new(layout, own.0).map(Some))?;
    // The regions, one below the other: each of a row, the last with all that is left.
    let count = layout.count();
    let mut regions = Vec::new();
    regions.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    let mut rest = planes.each_mut().map(|own| (&mut own.samples[..], own.stride));
    for row in 0..count {
        let mut region: [&mut [u16]; 3] = [&mut [], &mut [], &mut []];
        for (number, (region, (rest, stride))) in (0..3).zip(region.iter_mut().zip(&mut rest)) {
            let (first, end) = layout.region(number, row);
            let all = std::mem::take(rest);
            let count = if layout.is_last(row) {
                all.len()
            } else {
                end.wrapping_sub(first).saturating_mul(*stride).min(all.len())
            };
            (*region, *rest) = all.split_at_mut_checked(count).unwrap_or_default();
        }
        regions.push(region);
    }
    let left = Mutex::new((0..count).zip(regions));
    let failed = Mutex::new(None);
    let work = |room: &mut Option<Room>| {
        while let Some((row, to)) = next(&left) {
            if let Err(why) = whole.row(room, row, to) {
                *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(why);
            }
        }
    };
    crate::parallel::run(&mut rooms, work);
    // (All of it, if there was no room for threads.)
    rooms.first_mut().into_iter().for_each(work);
    failed.into_inner().unwrap_or_else(PoisonError::into_inner).map_or(Ok(()), Err)
}

impl Layout {
    /// It cannot be made in rows if blocks may be copies of others of the frame, which can be far from them; nor if it is stretched, as it is as
    /// wide as others see it only at the end.
    pub(crate) fn of(frame: &Frame, sequence: &Sequence) -> Self {
        let format = sequence.format;
        let last = |all: &[u32]| all.last().copied().unwrap_or(0);
        let fours = (last(&frame.columns), last(&frame.rows));
        let in_rows = !frame.copies && frame.stretch == 8;
        let wide = [0usize, 1, 2].map(|number| {
            if number > 0 && format.grey {
                0
            } else if in_rows {
                // (As `crate::blank` has it.)
                let halved = number > 0 && format.halved.0;
                part(fours.0.div_ceil(32).saturating_mul(32), halved)
            } else {
                shown((frame.full_width, frame.size.1), format, number).0
            }
        });
        let side = if sequence.large { 32 } else { 16 };
        Self { side, fours, halved: format.halved, wide, in_rows }
    }

    pub(crate) fn is_in_rows(&self) -> bool {
        self.in_rows
    }

    /// How many rows of squares there are; or one region, if it is not made in rows.
    pub(crate) fn count(&self) -> usize {
        if self.in_rows { size(self.fours.1.div_ceil(self.side.max(1))) } else { 1 }
    }

    /// How others see it.
    pub(crate) fn shape(&self) -> Shape {
        let is_there = |number: usize| self.wide.get(number).is_some_and(|own| *own > 0);
        let high = [0usize, 1, 2].map(|number| {
            if is_there(number) { part(self.fours.1, self.halved(number).1) } else { 0 }
        });
        if !self.in_rows {
            return Shape { wide: self.wide, high, each: [ALL; 3], early: [0; 3] };
        }
        let each = [0, 1, 2].map(|number| self.sides(number).1.trailing_zeros());
        Shape { wide: self.wide, high, each, early: [0, 1, 2].map(|number| self.early(number)) }
    }

    /// One for each row, in the memory of others.
    pub(crate) fn joints(&self, mut gone: Vec<Joint>) -> Result<Vec<Joint>, Error> {
        if !self.in_rows {
            return Ok(gone);
        }
        let tails = [0, 1, 2].map(|number| self.wide(number).saturating_mul(self.lead(number)));
        let fits = |own: &Joint| own.line.each_ref().map(Vec::len) == self.wide;
        if gone.len() != self.count() || !gone.iter().all(fits) {
            gone.clear();
            gone.try_reserve_exact(self.count()).map_err(|_e| Error::OutOfMemory)?;
            for _ in 0..self.count() {
                gone.push(Joint::new(self.wide, tails)?);
            }
            return Ok(gone);
        }
        for own in &mut gone {
            *own.done.get_mut().unwrap_or_else(PoisonError::into_inner) = 0;
            let room = own.room.get_mut().unwrap_or_else(PoisonError::into_inner);
            if let Some(tail) = own.tail.take().filter(|own| !own[0].is_empty()) {
                *room = tail;
            } else if room[0].is_empty() {
                // (A row that was left: its memory went with it.)
                let [a, b, c] = tails;
                *room = [many(a, 0)?, many(b, 0)?, many(c, 0)?];
            }
        }
        Ok(gone)
    }

    fn wide(&self, number: usize) -> usize {
        self.wide.get(number).copied().unwrap_or(0)
    }

    fn halved(&self, number: usize) -> (bool, bool) {
        if number > 0 { self.halved } else { (false, false) }
    }

    /// How many lines before a row its region begins.
    fn early(&self, number: usize) -> usize {
        if self.halved(number).1 { EARLY / 2 } else { EARLY }
    }

    /// How many lines there are above a row where it is made: those from its region on, and as many more as the filter along lines looks at.
    fn lead(&self, number: usize) -> usize {
        self.early(number).wrapping_add(SEEN)
    }

    /// How many samples the side of a square has in a plane, across and down.
    fn sides(&self, number: usize) -> (usize, usize) {
        let (x, y) = self.halved(number);
        (part(self.side, x), part(self.side, y))
    }

    /// The first line of what is final after a row, and that after its last (but for the last row, which goes on to the end).
    fn region(&self, number: usize, row: usize) -> (usize, usize) {
        let (high, early) = (self.sides(number).1, self.early(number));
        let top = row.wrapping_mul(high);
        (top.saturating_sub(early), top.wrapping_add(high).wrapping_sub(early))
    }

    fn is_last(&self, row: usize) -> bool {
        row.wrapping_add(1) == self.count()
    }
}

impl Room {
    fn new(layout: Layout, frame: &Frame) -> Result<Self, Error> {
        let one = |number: usize| -> Result<Plane, Error> {
            let stride = layout.wide(number);
            if stride == 0 {
                return Ok(Plane::NONE);
            }
            let halved = layout.halved(number);
            let high = layout.sides(number).1.saturating_add(layout.lead(number));
            let samples = many(stride.checked_mul(high).ok_or(Error::OutOfMemory)?, 0)?;
            let (wide, high) = (part(layout.fours.0, halved.0), part(layout.fours.1, halved.1));
            Ok(Plane { samples, stride, before: 0, wide, high })
        };
        let planes = [one(0)?, one(1)?, one(2)?];
        let mut strips = Vec::new();
        strips.try_reserve_exact(planes.len()).map_err(|_e| Error::OutOfMemory)?;
        for (number, plane) in (0..3).zip(&planes) {
            if !plane.samples.is_empty() {
                strips.push(lines::Strip::new(plane, part(2, layout.halved(number).1))?);
            }
        }
        let kept = [const { Vec::new() }; 3];
        let mut own = Self { layout, hands: Hands::default(), planes, strips, part: None, kept };
        own.ready(frame)?;
        Ok(own)
    }

    /// Makes room for mending, if that is still to come.
    fn ready(&mut self, frame: &Frame) -> Result<(), Error> {
        if self.part.is_some() || frame.mending.iter().all(|own| *own == Mending::None) {
            return Ok(());
        }
        for (slot, plane) in self.kept.iter_mut().zip(&self.planes) {
            *slot = many(plane.wide.saturating_mul(KEPT * STRIPS), 0)?;
        }
        self.part = Some(mend::Part::new()?);
        Ok(())
    }
}

impl Whole<'_> {
    /// Makes a row, and filters its region: that is written to `to`. The room is made if there is none that fits.
    pub(crate) fn row(
        &self,
        room: &mut Option<Room>,
        row: usize,
        to: [&mut [u16]; 3],
    ) -> Result<(), Error> {
        let Some(own) = self.joints.get(row) else { return Ok(()) };
        let _ending = Ending(own);
        if stopped(self.past.stop) {
            return Ok(());
        }
        let layout = self.layout;
        let room = match room {
            Some(own) if own.layout == layout => {
                own.ready(self.own.0)?;
                own
            }
            _ => room.insert(Room::new(layout, self.own.0)?),
        };
        let above = row.checked_sub(1).and_then(|row| self.joints.get(row));
        // Its samples are where those of the frame would be, if that began so much later: with the first line of the lead.
        for (number, plane) in (0..3).zip(&mut room.planes) {
            let first = row.wrapping_mul(layout.sides(number).1).wrapping_sub(layout.lead(number));
            plane.before = first.wrapping_mul(plane.stride);
        }
        let mut maker = Maker::new(self.own, self.past, std::mem::take(&mut room.hands))?;
        self.blocks((&mut maker, &mut room.planes), row, (above, own));
        room.hands = maker.hands();
        let first = u32::try_from(row).unwrap_or(0).saturating_mul(layout.side);
        let rows = (first, first.saturating_add(layout.side));
        let what = (self.own.0, self.map);
        let format = self.own.1.format;
        let how = (format.halved, format.depth);
        edges::rows(what, &mut room.planes, how, (rows, false));
        if let Some(above) = above {
            for (plane, tail) in room.planes.iter_mut().zip(above.tail.wait()) {
                plane.samples.iter_mut().zip(tail).for_each(|(slot, v)| *slot = *v);
            }
        }
        edges::rows(what, &mut room.planes, how, (rows, true));
        if !layout.is_last(row) {
            let mut tail =
                std::mem::take(&mut *own.room.lock().unwrap_or_else(PoisonError::into_inner));
            for (number, (tail, plane)) in (0..3).zip(tail.iter_mut().zip(&room.planes)) {
                let from = layout.sides(number).1.wrapping_mul(plane.stride);
                let from = plane.samples.get(from..).unwrap_or_default();
                tail.iter_mut().zip(from).for_each(|(slot, v)| *slot = *v);
            }
            // (Each is written once.)
            let _it_is_empty = own.tail.set(tail);
        }
        let is_mended = self.own.0.mending.iter().any(|own| *own != Mending::None);
        if is_mended {
            self.keep(room, row);
        }
        self.lines(room, row);
        if is_mended {
            self.mend(room, row);
        }
        for (number, (plane, to)) in (0..3).zip(room.planes.iter().zip(to)) {
            let from = layout.region(number, row).0.wrapping_mul(plane.stride);
            let from = plane.samples.get(from.wrapping_sub(plane.before)..).unwrap_or_default();
            to.iter_mut().zip(from).for_each(|(slot, v)| *slot = *v);
        }
        Ok(())
    }

    /// The blocks of a row, before all filters.
    fn blocks(
        &self,
        (maker, planes): (&mut Maker<'_>, &mut [Plane; 3]),
        row: usize,
        (above, own): (Option<&Joint>, &Joint),
    ) {
        let layout = self.layout;
        let grey = 1u16.wrapping_shl(u32::from(self.own.1.format.depth).wrapping_sub(1));
        let first = u32::try_from(row).unwrap_or(0).saturating_mul(layout.side);
        let count = size(self.map.across.div_ceil(layout.side.max(1)));
        let square = |number: usize, which: usize| {
            let (wide, high) = layout.sides(number);
            Square { from: (which.wrapping_mul(wide), row.wrapping_mul(high)), wide, high }
        };
        for tile in self.tiles.iter().flatten() {
            if !(tile.rows.0..tile.rows.1).contains(&first) {
                continue;
            }
            let which = first.wrapping_sub(tile.rows.0).div_ceil(layout.side.max(1));
            let mut squares =
                tile.records.get(size(which)).map(Record::squares).into_iter().flatten();
            let from = size(tile.cols.0.div_ceil(layout.side.max(1)));
            let end = size(tile.cols.1.div_ceil(layout.side.max(1)));
            for which in from..end {
                if let Some(above) = above {
                    above.wait(which.wrapping_add(AHEAD).min(count));
                    // (Those of the first square, and then always of one more.)
                    let first = if which == from { which } else { which.wrapping_add(1) };
                    for which in first..which.wrapping_add(AHEAD) {
                        for (number, plane) in (0..3).zip(planes.iter_mut()) {
                            see(plane, square(number, which), above.line.get(number));
                        }
                    }
                }
                if !tile.is_whole {
                    // (What is missing is grey, whatever this thread made here before.)
                    for (number, plane) in (0..3).zip(planes.iter_mut()) {
                        let Square { from: (x, y), wide, high } = square(number, which);
                        plane.rows(x, y, wide).take(high).for_each(|row| row.fill(grey));
                    }
                }
                if let Some(read) = squares.next() {
                    maker.make((self.map, &mut *planes), read);
                }
                for (number, (plane, line)) in (0..3).zip(planes.iter_mut().zip(&own.line)) {
                    let Square { from: (x, y), wide, high } = square(number, which);
                    let last = plane.rows(x, y.wrapping_add(high).wrapping_sub(1), wide).next();
                    let line = line.get(x..).unwrap_or_default();
                    for (slot, v) in line.iter().zip(last.unwrap_or_default()) {
                        slot.store(*v, Ordering::Relaxed);
                    }
                }
                own.tell(which.wrapping_add(1));
            }
        }
    }

    /// The strips of a plane that are mended with a row: which each is, and its first line, and that after its last.
    fn strips(
        &self,
        number: usize,
        row: usize,
        high: usize,
    ) -> impl Iterator<Item = (usize, usize, usize)> + use<> {
        let layout = self.layout;
        let (first, end) = layout.region(number, row);
        let end = if layout.is_last(row) { high } else { end.min(high) };
        let early = layout.early(number);
        let step = if layout.halved(number).1 { HIGH / 2 } else { HIGH };
        // (Regions begin where strips do.)
        let which = first.wrapping_add(early).checked_div(step).unwrap_or(0);
        (which..which.wrapping_add(STRIPS)).map_while(move |which| {
            let top = which.wrapping_mul(step).saturating_sub(early);
            let last = which.wrapping_add(1).wrapping_mul(step).wrapping_sub(early).min(high);
            (top < end).then_some((which, top, last))
        })
    }

    /// Keeps the lines around strips, as they are before the filter along lines.
    fn keep(&self, room: &mut Room, row: usize) {
        for (number, (plane, kept)) in (0..3).zip(room.planes.iter().zip(&mut room.kept)) {
            let high = shown(self.own.0.size, self.own.1.format, number).1;
            let mut to = kept.chunks_exact_mut(plane.wide.max(1));
            for (_, top, end) in self.strips(number, row, high) {
                let last = end.wrapping_add(1).min(high.wrapping_sub(1));
                for y in [top.wrapping_sub(2), top.wrapping_sub(1), end, last] {
                    let from = y.wrapping_mul(plane.stride).wrapping_sub(plane.before);
                    let from = plane.samples.get(from..).unwrap_or_default();
                    if let Some(to) = to.next() {
                        to.iter_mut().zip(from).for_each(|(slot, v)| *slot = *v);
                    }
                }
            }
        }
    }

    /// The filter along lines, of a row's region.
    fn lines(&self, room: &mut Room, row: usize) {
        if !lines::is_any_filtered(self.map) {
            return;
        }
        let layout = self.layout;
        let first = u32::try_from(row).unwrap_or(0).saturating_mul(layout.side);
        // (In fours of samples of light, of which `EARLY` lines are two.)
        let end = first.saturating_add(layout.side).saturating_sub(2);
        let end = if layout.is_last(row) { self.map.down } else { end.min(self.map.down) };
        let first = first.saturating_sub(2);
        let [a, b, c] = &mut room.planes;
        let mut bands = [(0, a), (1, b), (2, c)].map(|(number, plane)| {
            let Plane { samples, stride, wide, high, .. } = plane;
            if samples.is_empty() {
                return None;
            }
            // (Above the first row of all there is nothing, but as many lines all the same.)
            let before = if row == 0 { layout.lead(number) } else { SEEN };
            let (before, samples) =
                samples.split_at_mut_checked(before.wrapping_mul(*stride)).unwrap_or_default();
            let top = layout.region(number, row).0;
            Some(lines::Band {
                samples,
                stride: *stride,
                wide: *wide,
                high: high.saturating_sub(top),
                apart: *stride,
                before: if row == 0 { &[] } else { before },
                after: &[],
            })
        });
        let format = self.own.1.format;
        let how = (format.halved, format.depth);
        lines::band((self.own.0, self.map), &mut bands, &mut room.strips, (first, end), how);
    }

    /// Mends the strips of a row's region.
    fn mend(&self, room: &mut Room, row: usize) {
        let layout = self.layout;
        let Some(part) = &mut room.part else { return };
        for (number, (plane, kept)) in (0..3).zip(room.planes.iter_mut().zip(&room.kept)) {
            let is_mended = self.own.0.mending.get(number).is_some_and(|own| *own != Mending::None);
            if !is_mended || plane.samples.is_empty() {
                continue;
            }
            let seen = shown(self.own.0.size, self.own.1.format, number);
            let halved = u32::from(layout.halved(number).1);
            let kept = kept.chunks_exact(plane.wide.saturating_mul(KEPT).max(1));
            for ((strip, top, _), kept) in self.strips(number, row, seen.1).zip(kept) {
                let mut around = [&[][..]; KEPT];
                for (slot, own) in around.iter_mut().zip(kept.chunks_exact(plane.wide.max(1))) {
                    *slot = own;
                }
                let from = top.wrapping_mul(plane.stride).wrapping_sub(plane.before);
                let samples = plane.samples.get_mut(from..).unwrap_or_default();
                let mut rows = mend::Rows { samples, stride: plane.stride };
                let own = mend::Strip { number, which: strip, size: seen, halved };
                let depth = self.own.1.format.depth;
                part.strip((self.own.0, self.map), &mut rows, (own, around), depth);
            }
        }
    }
}

/// Takes the last line of the row above, as far as it is over a square. (Whoever wrote it said so after that, under a lock: so it is all there.)
fn see(plane: &mut Plane, square: Square, line: Option<&Vec<AtomicU16>>) {
    let Square { from: (x, y), wide, .. } = square;
    let line = line.and_then(|own| own.get(x..)).unwrap_or_default();
    // (Past the last square there is nothing.)
    let to = if line.is_empty() { None } else { plane.rows(x, y.wrapping_sub(1), wide).next() };
    for (slot, v) in to.unwrap_or_default().iter_mut().zip(line) {
        *slot = v.load(Ordering::Relaxed);
    }
}
