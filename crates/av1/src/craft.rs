//! How frames of a film are read and made, for the threads of `paranoid-reel` that share the work.
//!
//! A frame is read tile by tile, by one thread at a time, once those that it is made of are read; and then made, a row of squares by each thread. What it is
//! made of may still be made then: whoever needs samples of it waits for them. Some frames can't be made in rows (see
//! [`Layout::of`](crate::bands::Layout::of)): those are read and made at once, in one go.

use crate::apart::worth;
use crate::bands::{Joint, Layout, Room, Tiled, Whole};
use crate::codes::Codes;
use crate::obu::{
    Before, FRAME, Leaves, NOT_THERE, Refs, TILES, TIME, Trail, Units, before, cost, count_of,
    group, leaves, make, past, segments, used,
};
use crate::predict::Plane;
use crate::record::Record;
use crate::run::{Entry, Known};
use crate::seen::Seen;
use crate::tile::{Map, Own, Tile, place_of, size};
use crate::{Error, many};
use paranoid_reel::crew::{Craft, Data, Slot, Went, shared};
use std::sync::{Arc, OnceLock};

/// The tiles of a frame, by their numbers: those that are not there have no data.
#[derive(Default)]
struct Tiles {
    data: Vec<u8>,
    /// Where each begins and ends.
    places: Vec<(usize, usize)>,
}

impl Tiles {
    fn get(&self, number: usize) -> &[u8] {
        let (from, end) = self.places.get(number).copied().unwrap_or_default();
        self.data.get(from..end).unwrap_or_default()
    }
}

/// What is read of a frame, and what it is read from.
pub(crate) struct Job {
    tiles: Arc<Tiles>,
    /// Once those that it is made of are read.
    before: Option<Arc<Before>>,
    map: Map,
    /// The tile that is being read, and its number.
    now: Option<Own>,
    number: usize,
    told: Vec<Option<Tiled>>,
    /// After the tile that says what the next frame begins with.
    codes: Option<Codes>,
    /// It cannot be made in rows, or what was read of it takes more memory than it may.
    in_one: bool,
    spare: Vec<Record>,
    joints: Vec<Joint>,
    /// Its tiles, while they are read at once; and what was used for that before.
    pieces: Vec<Option<Piece>>,
    maps: Vec<Map>,
}

/// A tile that is read apart from others.
pub(crate) struct Piece {
    tiles: Arc<Tiles>,
    before: Arc<Before>,
    number: usize,
    /// Until it is read.
    now: Option<Own>,
    /// Its part of the frame.
    map: Map,
    /// What came of it; none if that takes more memory than it may.
    told: Option<Tiled>,
    codes: Option<Codes>,
    spare: Vec<Record>,
}

/// All that was read of a frame, to make it.
pub(crate) struct Told {
    layout: Layout,
    job: Job,
    /// All of its tiles are whole; of a frame that is made in one go that is known then.
    is_whole: OnceLock<bool>,
}

/// Memory that is there for reading another.
#[derive(Default)]
pub(crate) struct Spare {
    tiles: Tiles,
    map: Map,
    told: Vec<Option<Tiled>>,
    records: Vec<Record>,
    joints: Vec<Joint>,
    maps: Vec<Map>,
}

/// What a thread has to make rows.
#[derive(Default)]
pub(crate) struct Makers(Option<Room>);

/// Whatever ends it, the region is there: or whoever waits for it would for ever. (If it was written this changes nothing.)
struct Ending<'s>(&'s Seen, usize);

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        self.0.put(self.1, [const { Vec::new() }; 3]);
    }
}

impl Craft for Known {
    type Frame = Trail;
    type Job = Job;
    type Told = Told;
    type Piece = Piece;
    type Spare = Spare;
    type Makers = Makers;
    type Error = Error;

    const MISSING: Error = NOT_THERE;
    const STOPPED: Error = Error::Stopped;
    const WORK_LIMIT: Error = Error::WorkLimit;
    const OUT_OF_MEMORY: Error = Error::OutOfMemory;

    fn refused(&self, number: usize, own: paranoid_reel::Error) -> Error {
        match (own, self.frames.get(number)) {
            (paranoid_reel::Error::Full, Some(own)) => {
                Error::TooLarge { width: own.frame.full_width, height: own.frame.size.1 }
            }
            _ => own.into(),
        }
    }

    fn samples(&self, number: usize) -> [Option<usize>; 2] {
        [self.frames.get(number).map(|own| own.sample), None]
    }

    fn cost(&self, number: usize, _: usize) -> u64 {
        let own = self.frames.get(number);
        own.map_or(0, |own| cost(&own.frame, &own.sequence, count_of(&own.frame)))
    }

    fn frame(&self, number: usize, gone: Option<Trail>) -> Result<Trail, Error> {
        let Entry { frame, sequence, .. } = self.frames.get(number).ok_or(NOT_THERE)?;
        let layout = Layout::of(frame, sequence);
        let planes = Seen::new(layout.shape(), layout.count(), gone.map(|own| own.planes))?;
        Ok(Trail::new((frame, sequence), planes))
    }

    fn begin(&self, slot: &Slot<Self>, data: Data<'_>, spare: Spare) -> Result<Job, Error> {
        let entry = self.frames.get(slot.number).ok_or(NOT_THERE)?;
        let Entry { frame, sequence, .. } = entry;
        let Spare { mut tiles, map, mut told, records, joints, maps } = spare;
        self.take(entry, data[0].unwrap_or_default(), &mut tiles)?;
        told.clear();
        told.try_reserve_exact(count_of(frame)).map_err(|_e| Error::OutOfMemory)?;
        let layout = Layout::of(frame, sequence);
        Ok(Job {
            tiles: shared(tiles)?,
            before: None,
            map: Map::new(frame, sequence, Some(map))?,
            now: None,
            number: 0,
            told,
            codes: None,
            in_one: !layout.is_in_rows(),
            spare: records,
            joints: layout.joints(joints)?,
            pieces: Vec::new(),
            maps,
        })
    }

    fn read(
        &self,
        slot: &Slot<Self>,
        job: &mut Job,
        is_over: &dyn Fn() -> bool,
    ) -> Result<Went, Error> {
        // (One that is made in one go needs what those leave no less: it is read when it is made, and must not wait then.)
        if job.before.is_none() && !slot.uses.iter().all(|own| Self::is_read(&own.1, 0)) {
            return Ok(Went::Waits(0));
        }
        if job.in_one {
            return Ok(Went::Ended);
        }
        let entry = self.frames.get(slot.number).ok_or(NOT_THERE)?;
        if job.before.is_none() {
            let own = before((&entry.frame, &entry.sequence), &entry.refs(slot))?;
            job.before = Some(shared(own)?);
            // (On one thread nothing is won by it, and something is lost: the parts of the frame have to be put together.)
            if worth(&entry.frame, self.threads) > 1 && count_of(&entry.frame) > 1 {
                return job.part(entry);
            }
        }
        if !job.pieces.is_empty() {
            job.join();
            return Ok(Went::Ended);
        }
        job.read(entry, &entry.refs(slot), is_over)
    }

    fn take(job: &mut Job, which: u32) -> Option<Piece> {
        job.pieces.get_mut(size(which))?.take()
    }

    fn piece(
        &self,
        slot: &Slot<Self>,
        own: &mut Piece,
        is_over: &dyn Fn() -> bool,
    ) -> Result<bool, Error> {
        let entry = self.frames.get(slot.number).ok_or(NOT_THERE)?;
        own.read(entry, &entry.refs(slot), is_over)
    }

    fn give(job: &mut Job, which: u32, own: Piece) {
        if own.now.is_none() && own.told.is_some() {
            job.map.take(&own.map);
        }
        if let Some(slot) = job.pieces.get_mut(size(which)) {
            *slot = Some(own);
        }
    }

    fn is_read(frame: &Trail, _: u32) -> bool {
        frame.is_read()
    }

    fn told(&self, slot: &Slot<Self>, mut job: Job) -> Result<Told, Error> {
        let entry = self.frames.get(slot.number).ok_or(NOT_THERE)?;
        let Entry { frame, sequence, .. } = entry;
        let is_whole = OnceLock::new();
        if !job.in_one {
            let mut left = Leaves::default();
            if frame.takes != 0 {
                let before = job.before.as_deref().ok_or(NOT_THERE)?;
                let parts = segments(frame, sequence, &entry.refs(slot))?;
                let codes = (job.codes.take(), before);
                left = leaves((frame, sequence), &job.map, codes, parts)?;
            }
            slot.frame.leave(left);
            is_whole.get_or_init(|| job.told.iter().flatten().all(|own| own.is_whole));
        }
        Ok(Told { layout: Layout::of(frame, sequence), job, is_whole })
    }

    fn rows(told: &Told) -> u32 {
        if told.job.in_one { 1 } else { u32::try_from(told.layout.count()).unwrap_or(0) }
    }

    fn make(
        &self,
        (slot, told): (&Slot<Self>, &Told),
        row: u32,
        makers: &mut Makers,
    ) -> Result<(), Error> {
        let entry = self.frames.get(slot.number).ok_or(NOT_THERE)?;
        let seen = &slot.frame.planes;
        if told.job.in_one {
            let _endings = AllEnding(seen);
            return told.in_one(entry, &slot.frame, &entry.refs(slot));
        }
        let row = size(row);
        let _ending = Ending(seen, row);
        let Job { map, before, told: tiles, joints, .. } = &told.job;
        let own = (&entry.frame, &entry.sequence);
        let refs = entry.refs(slot);
        let used = used(&refs, own.0)?;
        let past = past(before.as_deref().ok_or(NOT_THERE)?, &used, &[], None);
        let whole = Whole { own, map, past: &past, tiles, joints, layout: told.layout };
        let mut to = seen.room(row);
        whole.row(&mut makers.0, row, to.each_mut().map(|own| &mut own[..]))?;
        seen.put(row, to);
        Ok(())
    }

    fn end(frame: &Trail, told: Option<Told>, is_whole: bool) -> Option<Spare> {
        let own = told.as_ref().and_then(|own| own.is_whole.get());
        let _it_is_empty = frame.is_whole.set(is_whole && own == Some(&true));
        let Job { tiles, map, mut told, mut spare, joints, maps, .. } = told?.job;
        let tiles = Arc::into_inner(tiles).unwrap_or_default();
        for own in told.drain(..).flatten().flat_map(|own| own.records) {
            if spare.try_reserve(1).is_ok() {
                spare.push(own);
            }
        }
        Some(Spare { tiles, map, told, records: spare, joints, maps })
    }

    fn is_whole(frame: &Trail) -> Option<bool> {
        frame.is_whole.get().copied()
    }
}

/// [`Ending`], of all regions.
struct AllEnding<'s>(&'s Seen);

impl Drop for AllEnding<'_> {
    fn drop(&mut self) {
        (0..self.0.count()).for_each(|region| drop(Ending(self.0, region)));
    }
}

impl Known {
    /// Copies the tiles of a frame out of its sample.
    fn take(&self, entry: &Entry, data: &[u8], to: &mut Tiles) -> Result<(), Error> {
        let Entry { frame, sequence, .. } = entry;
        let mut tiles = Vec::new();
        let units = Units { rest: data }.skip(entry.unit);
        for (unit, is_first) in units.zip(std::iter::once(true).chain(std::iter::repeat(false))) {
            if !is_first && unit.is_left_out(Some(sequence), self.choice) {
                continue;
            }
            let own = match unit.kind {
                FRAME if is_first => {
                    group(frame, &mut tiles, unit.data.get(entry.long..).unwrap_or_default())
                }
                TILES => group(frame, &mut tiles, unit.data),
                TIME => break,
                _ => Ok(()),
            };
            // (Tiles before those that are wrong are not lost for them.)
            if own.is_err() || tiles.len() == count_of(frame) {
                break;
            }
        }
        to.data.clear();
        to.places.clear();
        let all = tiles.iter().fold(0usize, |sum, own| sum.saturating_add(own.len()));
        to.data.try_reserve_exact(all).map_err(|_e| Error::OutOfMemory)?;
        to.places.try_reserve_exact(tiles.len()).map_err(|_e| Error::OutOfMemory)?;
        for own in tiles {
            let from = to.data.len();
            to.data.extend_from_slice(own);
            to.places.push((from, to.data.len()));
        }
        Ok(())
    }
}

impl Entry {
    /// What is in each of the eight places, of what a frame is made of.
    fn refs<'s>(&self, slot: &'s Slot<Known>) -> Refs<'s> {
        self.places.map(|own| {
            let number = own?;
            slot.uses.iter().find(|used| used.0 == number).map(|used| &*used.1)
        })
    }
}

impl Job {
    fn read(
        &mut self,
        entry: &Entry,
        refs: &Refs<'_>,
        is_over: &dyn Fn() -> bool,
    ) -> Result<Went, Error> {
        let own @ (frame, sequence) = (&entry.frame, &entry.sequence);
        let before = self.before.as_deref().ok_or(NOT_THERE)?;
        let used = used(refs, frame)?;
        let past = past(before, &used, segments(frame, sequence, refs)?, None);
        let mut planes = [Plane::NONE; 3];
        while self.number < count_of(frame) {
            let data = self.tiles.get(self.number);
            let (rows, cols) = place_of(frame, self.number);
            if data.is_empty() {
                self.told.push(Some(Tiled { rows, cols, records: Vec::new(), is_whole: false }));
                self.number = self.number.saturating_add(1);
                continue;
            }
            let now = if let Some(own) = self.now.take() {
                own
            } else {
                let spare = std::mem::take(&mut self.spare);
                Own::new(frame, (data, self.number), past.codes.clone(), spare)?
            };
            let mut tile = Tile::on(own, (&mut self.map, &mut planes), data, &past, now);
            let Some(is_whole) = tile.read(is_over) else {
                self.now = Some(tile.left());
                return Ok(Went::On);
            };
            if tile.is_short {
                // (Nothing of it is of use then: it is read again, and each block made at once.)
                self.in_one = true;
                self.told.clear();
                return Ok(Went::Ended);
            }
            if frame.codes_last.is_some_and(|own| size(own) == self.number) {
                self.codes = Some(tile.codes);
            }
            self.spare = tile.spare;
            self.told.push(Some(Tiled { rows, cols, records: tile.records, is_whole }));
            self.number = self.number.saturating_add(1);
        }
        Ok(Went::Ended)
    }
}

impl Job {
    /// Gives each tile what it takes to be read apart from the others.
    fn part(&mut self, entry: &Entry) -> Result<Went, Error> {
        let Entry { frame, sequence, .. } = entry;
        let before = self.before.as_ref().ok_or(NOT_THERE)?;
        let count = count_of(frame);
        self.pieces.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for number in 0..count {
            let data = self.tiles.get(number);
            let (rows, cols) = place_of(frame, number);
            // (Each has as much of the memory that is there as any other.)
            let mut spare = Vec::new();
            for _ in 0..self.spare.len().div_ceil(count.saturating_sub(number).max(1)) {
                if spare.try_reserve(1).is_ok() {
                    spare.extend(self.spare.pop());
                }
            }
            let now = if data.is_empty() {
                None
            } else {
                let codes = before.codes.clone();
                Some(Own::new(frame, (data, number), codes, std::mem::take(&mut spare))?)
            };
            let told = Tiled { rows, cols, records: Vec::new(), is_whole: false };
            self.pieces.push(Some(Piece {
                tiles: Arc::clone(&self.tiles),
                before: Arc::clone(before),
                number,
                now,
                map: Map::of(frame, sequence, rows, cols, self.maps.pop())?,
                told: Some(told),
                codes: None,
                spare,
            }));
        }
        u32::try_from(count).map(Went::Apart).map_err(|_e| Error::OutOfMemory)
    }

    /// Puts together what was read apart.
    fn join(&mut self) {
        for own in std::mem::take(&mut self.pieces).into_iter().flatten() {
            self.in_one |= own.told.is_none();
            self.told.push(own.told);
            self.codes = self.codes.take().or(own.codes);
            for own in own.spare {
                if self.spare.try_reserve(1).is_ok() {
                    self.spare.push(own);
                }
            }
            if self.maps.try_reserve(1).is_ok() {
                self.maps.push(own.map);
            }
        }
        if self.in_one {
            // (Nothing of it is of use then: it is read again, and each block made at once.)
            self.told.clear();
        }
    }
}

impl Piece {
    fn read(
        &mut self,
        entry: &Entry,
        refs: &Refs<'_>,
        is_over: &dyn Fn() -> bool,
    ) -> Result<bool, Error> {
        let own @ (frame, sequence) = (&entry.frame, &entry.sequence);
        // (A tile that is not there.)
        let Some(now) = self.now.take() else { return Ok(true) };
        let used = used(refs, frame)?;
        let past = past(&self.before, &used, segments(frame, sequence, refs)?, None);
        let mut planes = [Plane::NONE; 3];
        let data = self.tiles.get(self.number);
        let mut tile = Tile::on(own, (&mut self.map, &mut planes), data, &past, now);
        let Some(is_whole) = tile.read(is_over) else {
            self.now = Some(tile.left());
            return Ok(false);
        };
        if tile.is_short {
            self.told = None;
            return Ok(true);
        }
        if frame.codes_last.is_some_and(|own| size(own) == self.number) {
            self.codes = Some(tile.codes);
        }
        self.spare = tile.spare;
        if let Some(told) = &mut self.told {
            (told.records, told.is_whole) = (tile.records, is_whole);
        }
        Ok(true)
    }
}

impl Told {
    /// Reads a frame and makes it, all at once.
    fn in_one(&self, entry: &Entry, to: &Trail, refs: &Refs<'_>) -> Result<(), Error> {
        let frame = &entry.frame;
        let tiles = &self.job.tiles;
        let mut all = many(tiles.places.len(), &[][..])?;
        for (number, slot) in (0..tiles.places.len()).zip(&mut all) {
            *slot = tiles.get(number);
        }
        let own = make((&entry.sequence, frame, &all), refs, frame.takes != 0, (1, None))?;
        self.is_whole.get_or_init(|| own.is_whole());
        let (planes, left) = own.parts().ok_or(NOT_THERE)?;
        to.planes.fill(&planes);
        to.leave(left);
        Ok(())
    }
}
