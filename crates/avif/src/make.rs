//! Pictures from items: a frame, or a grid of them.

use crate::file::{FRAME, File, GRID};
use crate::{Error, Meter, many};
use paranoid_av1::{Layer, Picture};

/// A grid: so many frames in rows, the first ones of all of the same size.
#[derive(Clone, Copy, Debug)]
struct Grid {
    across: u32,
    down: u32,
    size: (u32, u32),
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
    pub(crate) fn find(file: &File<'_>, id: u32, meter: &mut Meter<'_>) -> Result<Self, Error> {
        match file.kind(id, meter)? {
            Some(FRAME) => return Ok(Self::Frame(id)),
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
    pub(crate) fn alpha(
        &self,
        file: &File<'_>,
        id: u32,
        meter: &mut Meter<'_>,
    ) -> Result<Option<(Self, u32)>, Error> {
        if let Some(own) = file.alpha_of(id, meter)? {
            return Ok(Some((Self::find(file, own, meter)?, own)));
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
    pub(crate) fn probe(
        &self,
        file: &File<'_>,
        meter: &mut Meter<'_>,
    ) -> Result<paranoid_av1::Info, Error> {
        let mut one = |id: u32| {
            let (data, _) = file.data(id, meter)?;
            meter.spend(crate::file::length(&data))?;
            Ok::<_, Error>(paranoid_av1::probe(&data, meter.frame_limits())?)
        };
        match self {
            Self::Frame(id) => one(*id),
            Self::Grid(cells) => {
                let mut last = Error::Corrupt("a grid of nothing");
                for id in cells.items.iter().flatten() {
                    match one(*id) {
                        Ok(info) => {
                            let (width, height) = cells.grid.size;
                            return Ok(paranoid_av1::Info { width, height, ..info });
                        }
                        Err(why) if why.is_limit() => return Err(why),
                        Err(why) => last = why,
                    }
                }
                Err(last)
            }
        }
    }

    pub(crate) fn picture(&self, file: &File<'_>, meter: &mut Meter<'_>) -> Result<Picture, Error> {
        match self {
            Self::Frame(id) => frame(file, *id, meter),
            Self::Grid(cells) => cells.picture(file, meter),
        }
    }
}

fn frame(file: &File<'_>, id: u32, meter: &mut Meter<'_>) -> Result<Picture, Error> {
    let (data, whole) = file.data(id, meter)?;
    let mut work = 0;
    let found = paranoid_av1::decode_metered(&data, meter.frame_limits(), &mut work);
    meter.spend(work)?;
    let mut picture = found?;
    picture.complete &= whole;
    Ok(picture)
}

impl Cells {
    fn picture(&self, file: &File<'_>, meter: &mut Meter<'_>) -> Result<Picture, Error> {
        let (width, height) = self.grid.size;
        meter.allow(width, height)?;
        let mut all: Option<(Picture, (u32, u32))> = None;
        let mut complete = true;
        let mut why = Error::Corrupt("a grid of nothing");
        for (which, id) in (0..u32::MAX).zip(&self.items) {
            let own = id.map(|id| {
                // (The same frame may be in many places.)
                frame(file, id, meter)
            });
            let own = match own {
                Some(Ok(own)) => own,
                Some(Err(error)) if error.is_limit() => return Err(error),
                other => {
                    complete = false;
                    if let Some(Err(error)) = other {
                        why = error;
                    }
                    continue;
                }
            };
            complete &= own.complete;
            let (all, size) = match &mut all {
                Some(all) => all,
                none => none.insert((blank(&own, self.grid.size)?, (own.width, own.height))),
            };
            if own.format != all.format || (own.width, own.height) != *size {
                complete = false;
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
        let (mut all, size) = all.ok_or(why)?;
        let covers = |side: u32, count: u32, all: u32| side.saturating_mul(count) >= all;
        complete &=
            covers(size.0, self.grid.across, width) && covers(size.1, self.grid.down, height);
        all.complete = complete;
        Ok(all)
    }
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
    Ok(Picture { width, height, format, planes, complete: true })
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
