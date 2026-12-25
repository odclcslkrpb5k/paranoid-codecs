//! Pictures from items: a frame, or a grid of them.

use crate::file::{File, GRID, length};
use crate::{Codec, Error, FrameInfo, Layer, Meter, Missing, Picture, many};

/// What a frame says it is.
fn said_by<C: Codec>(file: &File<'_>, id: u32, meter: &mut Meter<'_>) -> Result<FrameInfo, Error> {
    let (data, _) = file.data(id, meter)?;
    let said = file.said(id, meter)?;
    // (What is said for many frames is read for each.)
    let long = length(&data).saturating_add(length(said.config.unwrap_or_default()));
    meter.spend(long.saturating_mul(C::PROBE_WORK))?;
    C::probe(&data, &said, meter.frame_limits())
}

/// A grid: so many frames in rows, the first ones of all of the same size.
#[derive(Clone, Copy, Debug)]
struct Grid {
    across: u32,
    down: u32,
    size: (u32, u32),
}

impl Grid {
    /// How large it is with frames of a size: no larger than they fill.
    fn filled(self, (width, height): (u32, u32)) -> (u32, u32) {
        let side = |all: u32, own: u32, count: u32| all.min(own.saturating_mul(count));
        (side(self.size.0, width, self.across), side(self.size.1, height, self.down))
    }
}

fn grid(data: &[u8]) -> Option<Grid> {
    let mut from = crate::boxes::Bytes(data);
    let _version = from.number(1)?;
    let long = if from.small(1)? & 1 == 1 { 4 } else { 2 };
    let mut count = || from.small(1).map(|v| v.wrapping_add(1));
    let (down, across) = (count()?, count()?);
    let size = (from.small(long)?, from.small(long)?);
    (size.0 > 0 && size.1 > 0).then_some(Grid { across, down, size })
}

/// Which items a picture is made of.
pub(crate) enum Made {
    Frame(u32),
    Grid(Cells),
}

pub(crate) struct Cells {
    grid: Grid,
    /// In rows; some may be missing.
    items: Vec<Option<u32>>,
}

impl Made {
    pub(crate) fn find<C: Codec>(
        file: &File<'_>,
        id: u32,
        meter: &mut Meter<'_>,
    ) -> Result<Self, Error> {
        match file.kind(id, meter)? {
            Some(kind) if C::FRAMES.contains(&kind) => return Ok(Self::Frame(id)),
            Some(GRID) => {}
            _ => return Err(Error::Unsupported("an item that is neither a frame nor a grid")),
        }
        let (data, _) = file.data(id, meter)?;
        let grid = grid(&data).ok_or(Error::Corrupt("a grid that says nothing"))?;
        let count = usize::try_from(grid.across.saturating_mul(grid.down)).unwrap_or(0);
        let mut items = many(count, None)?;
        for (slot, id) in items.iter_mut().zip(file.linked(id, *b"dimg", meter)?) {
            *slot = Some(id);
        }
        Ok(Self::Grid(Cells { grid, items }))
    }

    /// The picture of how much of this one is to be seen: one for all, or one for each frame of a grid.
    pub(crate) fn alpha<C: Codec>(
        &self,
        file: &File<'_>,
        id: u32,
        meter: &mut Meter<'_>,
    ) -> Result<Option<(Self, u32)>, Error> {
        if let Some(own) = file.alpha_of(id, meter)? {
            return Ok(Some((Self::find::<C>(file, own, meter)?, own)));
        }
        let Self::Grid(cells) = self else { return Ok(None) };
        let mut items = many(cells.items.len(), None)?;
        for (slot, id) in items.iter_mut().zip(&cells.items) {
            if let Some(id) = *id {
                *slot = file.alpha_of(id, meter)?;
            }
        }
        let first = items.iter().flatten().next().copied();
        Ok(first.map(|first| (Self::Grid(Cells { grid: cells.grid, items }), first)))
    }

    /// The first frame of it that says what it is; and how large all of it is.
    pub(crate) fn probe<C: Codec>(
        &self,
        file: &File<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<FrameInfo, Error> {
        match self {
            Self::Frame(id) => said_by::<C>(file, *id, meter),
            Self::Grid(cells) => {
                let mut last = Error::Corrupt("a grid of nothing");
                for id in cells.items.iter().flatten() {
                    match said_by::<C>(file, *id, meter) {
                        Ok(info) => {
                            let (width, height) = cells.grid.size;
                            meter.allow(width, height)?;
                            let (width, height) = cells.grid.filled((info.width, info.height));
                            return Ok(FrameInfo { width, height, ..info });
                        }
                        Err(why) if why.is_limit() => return Err(why),
                        Err(why) => last = why,
                    }
                }
                Err(last)
            }
        }
    }

    /// The picture, and what of it is missing.
    pub(crate) fn picture<C: Codec>(
        &self,
        file: &File<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<(Picture, Missing), Error> {
        match self {
            Self::Frame(id) => frame::<C>(file, *id, None, meter),
            Self::Grid(cells) => cells.picture::<C>(file, meter),
        }
    }
}

/// The most frames of a grid that threads are begun for. To begin one takes some 30 microseconds, which no limit counts, and a
/// file of 500 bytes may have a grid of 65,536 frames that are not there: 1.2 seconds on three threads, and 1 millisecond on
/// one (found by fuzzing, 2026-12-24). As many as this take 30 milliseconds at most; with frames of 512 by 512 they are 268
/// megapixels, more than the limits allow unless they are raised.
const MOST_EARLY: usize = 1024;

/// How many frames of so many to read at once.
fn at_once(all: usize, threads: usize) -> usize {
    if all > MOST_EARLY { 1 } else { threads.max(1) }
}

/// A frame read before its turn: what came of it, and the work it was.
type Early = (Result<Picture, Error>, u64);

/// Reads frames at once, each on a thread. What cannot be read so, for want of room or whatever it is, is left to be read in
/// its turn, which then says why.
fn early<C: Codec>(file: &File<'_>, ids: &[Option<u32>], meter: &Meter<'_>) -> Vec<Option<Early>> {
    let (mut found, mut jobs) = (Vec::new(), Vec::new());
    let count = ids.len();
    if count < 2
        || found.try_reserve_exact(count).is_err()
        || jobs.try_reserve_exact(count).is_err()
    {
        return found;
    }
    found.resize_with(count, || None);
    let mut limits = meter.frame_limits();
    // (All that are held at once are no more than one may be.)
    let threads = u64::try_from(count).unwrap_or(u64::MAX);
    limits.max_pixels = limits.max_pixels.checked_div(threads).unwrap_or(0);
    for (id, slot) in ids.iter().zip(&mut found) {
        // (Its data is asked for again in its turn, and paid for then.)
        let mut spent = *meter.spent;
        let mut trial = Meter { spent: &mut spent, limits: meter.limits, threads: 1 };
        let data = id.and_then(|id| {
            let (data, _) = file.data(id, &mut trial).ok()?;
            Some((data, file.said(id, &mut trial).ok()?))
        });
        jobs.push((data, slot));
    }
    crate::parallel::run(&mut jobs, |(data, slot)| {
        if let Some((data, said)) = data {
            let mut work = 0;
            let own = C::decode(data, said, limits, &mut work, 1);
            **slot = Some((own, work));
        }
    });
    drop(jobs);
    found
}

fn frame<C: Codec>(
    file: &File<'_>,
    id: u32,
    early: Option<Early>,
    meter: &mut Meter<'_>,
) -> Result<(Picture, Missing), Error> {
    let (data, whole) = file.data(id, meter)?;
    let said = file.said(id, meter)?;
    let limits = meter.frame_limits();
    // (Read early, it had more work left to it, and less of all else. Work is paid for before it is done: if no limit was
    // met, and there is still as much left as it was, it would be the same now.)
    let early = early.filter(|(own, work)| {
        let why = own.as_ref().map_or_else(|why| Some(*why), |own| own.more);
        *work <= limits.max_work && !why.is_some_and(Error::is_limit)
    });
    let (found, work) = early.unwrap_or_else(|| {
        let mut work = 0;
        (C::decode(&data, &said, limits, &mut work, meter.threads), work)
    });
    meter.spend(work)?;
    let picture = found?;
    let mut missing = Missing::default();
    missing.damage(!picture.complete || !whole);
    if let Some(why) = picture.more {
        missing.unread(why);
    }
    Ok((picture, missing))
}

/// Units of work a pixel, to make a picture larger.
const STRETCH_WORK: u64 = 12;

impl Cells {
    /// How large each frame is, by the first that says so; if none does, as large as nothing.
    fn each<C: Codec>(&self, file: &File<'_>, meter: &mut Meter<'_>) -> Result<(u32, u32), Error> {
        for id in self.items.iter().flatten() {
            match said_by::<C>(file, *id, meter) {
                Ok(info) => return Ok((info.width, info.height)),
                Err(why) if why.is_limit() => return Err(why),
                Err(_) => {}
            }
        }
        Ok((0, 0))
    }

    fn picture<C: Codec>(
        &self,
        file: &File<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<(Picture, Missing), Error> {
        let (width, height) = self.grid.size;
        meter.allow(width, height)?;
        let mut all: Option<Picture> = None;
        // (The first may be one of those whose sharper layers cannot be read.)
        let size = self.each::<C>(file, meter)?;
        let mut missing = Missing::default();
        let mut why = Error::Corrupt("a grid of nothing");
        let mut places = 0..u32::MAX;
        for ids in self.items.chunks(at_once(self.items.len(), meter.threads).max(1)) {
            let mut early = early::<C>(file, ids, meter).into_iter();
            for (id, which) in ids.iter().zip(&mut places) {
                let early = early.next().flatten();
                let own = id.map(|id| {
                    // (The same frame may be in many places.)
                    frame::<C>(file, id, early, meter)
                });
                let own = match own.unwrap_or(Err(Error::Corrupt("a frame that is not there"))) {
                    Ok((own, less)) => {
                        missing.join(less);
                        if less.is_nothing() { own } else { stretched(own, size, meter)? }
                    }
                    Err(error) if error.is_limit() => return Err(error),
                    Err(error) => {
                        missing.unread(error);
                        why = error;
                        continue;
                    }
                };
                let all = match &mut all {
                    Some(all) => all,
                    none => none.insert(blank(&own, self.grid.filled(size))?),
                };
                if own.format != all.format || (own.width, own.height) != size {
                    // (Each by itself may be sound.)
                    missing.leave_out(true);
                    continue;
                }
                let place = (
                    which.checked_rem(self.grid.across).unwrap_or(0),
                    which.checked_div(self.grid.across).unwrap_or(0),
                );
                for (number, (to, from)) in (0..3u8).zip(all.planes.iter_mut().zip(&own.planes)) {
                    let halved = if number > 0 { all.format.halved } else { (false, false) };
                    let at = |place: u32, side: u32, halved: bool| {
                        long(place.saturating_mul(side)).wrapping_shr(halved.into())
                    };
                    copy(to, from, (at(place.0, size.0, halved.0), at(place.1, size.1, halved.1)));
                }
            }
        }
        let all = all.ok_or(why)?;
        // (What frames do not fill is not there.)
        missing.damage((all.width, all.height) != self.grid.size && !missing.left_out);
        Ok((all, missing))
    }
}

/// A picture as large as another of its layers, which could not be read, would be.
fn stretched(own: Picture, size: (u32, u32), meter: &mut Meter<'_>) -> Result<Picture, Error> {
    if own.width >= size.0 || own.height >= size.1 {
        return Ok(own);
    }
    meter.allow(size.0, size.1)?;
    let pixels = u64::from(size.0).saturating_mul(size.1.into());
    meter.spend(pixels.saturating_mul(STRETCH_WORK))?;
    let mut all = blank(&own, size)?;
    for (to, from) in all.planes.iter_mut().zip(&own.planes) {
        let near =
            |v: usize, all: usize, own: usize| v.saturating_mul(own).checked_div(all).unwrap_or(0);
        let rows = to.samples.chunks_exact_mut(to.width.max(1));
        for (row, y) in rows.zip(0..to.height) {
            let start = near(y, to.height, from.height).saturating_mul(from.width);
            let own = from.samples.get(start..).unwrap_or_default();
            for (slot, x) in row.iter_mut().zip(0..to.width) {
                *slot = own.get(near(x, to.width, from.width)).copied().unwrap_or(0);
            }
        }
    }
    Ok(all)
}

fn long(v: u32) -> usize {
    usize::try_from(v).unwrap_or(0)
}

/// A picture of nothing yet, like another but for its size: the middle of all levels.
fn blank(like: &Picture, (width, height): (u32, u32)) -> Result<Picture, Error> {
    let format = like.format;
    let middle = 1u16.wrapping_shl(u32::from(format.depth).saturating_sub(1));
    let mut planes = Vec::new();
    planes.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for number in 0..like.planes.len().min(3) {
        let halved = if number > 0 { format.halved } else { (false, false) };
        let side = |v: u32, halved: bool| long(if halved { v.div_ceil(2) } else { v });
        let (width, height) = (side(width, halved.0), side(height, halved.1));
        let count = width.checked_mul(height).ok_or(Error::OutOfMemory)?;
        planes.push(Layer { width, height, samples: many(count, middle)? });
    }
    Ok(Picture { width, height, format, planes, complete: true, more: None })
}

/// Puts a plane on another, as much of it as is inside.
fn copy(to: &mut Layer, from: &Layer, (x, y): (usize, usize)) {
    let rows = to.samples.chunks_exact_mut(to.width.max(1)).skip(y);
    for (row, own) in rows.zip(from.samples.chunks_exact(from.width.max(1))) {
        for (slot, &v) in row.iter_mut().skip(x).zip(own) {
            *slot = v;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{Colours, Format, Layer, Limits, Meter, Picture};

    #[test]
    fn a_grid_has_a_size() {
        let size = |data| super::grid(data).map(|own| (own.across, own.down, own.size));
        assert_eq!(size(b"\0\0\x01\x02\0\x05\0\x01"), Some((3, 2, (5, 1))));
        assert_eq!(size(b"\0\x01\0\0\0\0\0\x01\0\x01\0\0"), Some((1, 1, (1, 0x1_0000))));
        for none in [&b"\0\0\0\0\0\0\0\x01"[..], b"\0\0\0\0\0\x01\0\0", b"\0\0\0\0\0\x01"] {
            assert_eq!(size(none), None, "{none:?}");
        }
    }

    #[test]
    fn a_smaller_layer_is_made_as_large_as_the_others() {
        let colours = Colours { primaries: 1, transfer: 13, matrix: 6, full: true };
        let format = Format { depth: 8, grey: true, halved: (false, false), colours };
        let planes = vec![Layer { width: 2, height: 1, samples: vec![7, 9] }];
        let own = Picture { width: 2, height: 1, format, planes, complete: true, more: None };
        for (size, wanted) in [
            ((4, 2), &[7, 7, 9, 9, 7, 7, 9, 9][..]),
            ((3, 2), &[7, 7, 9, 7, 7, 9]),
            // (One that is as wide or as high is no smaller layer of it.)
            ((2, 2), &[7, 9]),
            ((4, 1), &[7, 9]),
            ((1, 1), &[7, 9]),
        ] {
            let mut spent = 0;
            let mut meter = Meter::new(&mut spent, Limits::default(), 1);
            let found = super::stretched(own.clone(), size, &mut meter).unwrap();
            assert_eq!(found.planes[0].samples, wanted, "{size:?}");
        }
    }

    #[test]
    fn no_thread_is_begun_for_each_of_many_frames() {
        // (It shows in no picture, only in how long a file of nothing takes.)
        for (all, threads, wanted) in [(1024, 4, 4), (1025, 4, 1), (65_536, 4, 1), (12, 0, 1)] {
            assert_eq!(super::at_once(all, threads), wanted, "{all} frames");
        }
    }
}
