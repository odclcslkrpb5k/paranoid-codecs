//! Reads a frame: all but its samples.

use crate::codes::{Counts, Probs};
use crate::frame::Shape;
use crate::header::Header;
use crate::map::{Cell, Column, Table};
use crate::tile::{Reading, Tile, bounds, tiles};
use crate::vectors::{Old, left};
use crate::{Error, many, parallel, size};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError};

/// What a frame leaves for those after it, besides its samples.
pub(crate) struct Left {
    /// The probabilities, if any frame may use them.
    pub(crate) probs: Option<Probs>,
    pub(crate) old: Table<Old>,
    /// Which part of the frame each block is of, if that was told.
    pub(crate) parts: Option<Table<u8>>,
    pub(crate) is_whole: bool,
}

/// What a frame's samples are made from.
pub(crate) struct Drawn {
    pub(crate) columns: Vec<Column>,
    pub(crate) cells: Table<Cell>,
}

/// What a frame is read with.
pub(crate) struct Source<'a> {
    /// All of the frame.
    pub(crate) data: &'a [u8],
    pub(crate) head: &'a Header,
    pub(crate) shape: Shape,
    /// The probabilities it begins with, if not those that all begin with.
    pub(crate) probs: Option<&'a Probs>,
    pub(crate) old: Option<&'a Table<Old>>,
    pub(crate) parts: Option<&'a Table<u8>>,
    /// The frame before it was made of no others, and all began with it.
    pub(crate) is_first: bool,
    /// Its samples are wanted.
    pub(crate) keep: bool,
    pub(crate) threads: usize,
    pub(crate) stop: &'a AtomicBool,
}

/// A column of tiles that is to be read, or was.
struct Job<'a> {
    from: u32,
    to: u32,
    tile: Mutex<Option<Result<Tile<'a>, Error>>>,
}

/// # Errors
/// [`Error::OutOfMemory`] and [`Error::Stopped`]: what is damaged is read as far as it goes.
pub(crate) fn read(own: &Source<'_>) -> Result<(Left, Drawn), Error> {
    let head = own.head;
    let before = own.probs.cloned().unwrap_or_default();
    let mut probs = before.clone();
    let rest = own.data.get(head.long..).unwrap_or_default();
    let (second, rest) = rest.split_at_checked(head.second).unwrap_or((rest, &[]));
    let read = probs.read(second, head);
    let is_there = read.is_ok();
    let ways = read.unwrap_or_default();
    // (Without its probabilities nothing can be read.)
    let rest = if is_there { rest } else { &[] };
    let frame =
        Reading::new((head, ways, &probs), own.shape, (own.old, own.parts), own.keep, own.stop);
    let jobs = columns(&frame, rest, own.threads)?;
    let (wide, high) = own.shape.eights();
    let mut cells = Table::new(wide, high)?;
    let mut parts = head.segments.and(head.told).map(|_| Table::new(wide, high)).transpose()?;
    let mut counts = Counts::default();
    let mut drawn = Vec::new();
    drawn.try_reserve_exact(jobs.len()).map_err(|_e| Error::OutOfMemory)?;
    let mut is_whole = is_there;
    for job in jobs {
        let tile = job.tile.into_inner().unwrap_or_else(PoisonError::into_inner);
        let tile = tile.ok_or(Error::OutOfMemory)??;
        is_whole &= tile.is_whole;
        let (column, own_cells, own_parts, own_counts) = tile.done()?;
        cells.put(&own_cells, column.from);
        if let (Some(parts), Some(own)) = (&mut parts, own_parts) {
            parts.put(&own, column.from);
        }
        counts.add(&own_counts);
        drawn.push(column);
    }
    // (What a damaged frame had says nothing.)
    let after = head.keeps.then(|| {
        if head.learns && is_whole {
            probs.learned(&before, &counts, (head, &ways), own.is_first)
        } else {
            probs.clone()
        }
    });
    let left = Left { probs: after, old: left(&cells)?, parts, is_whole };
    Ok((left, Drawn { columns: drawn, cells }))
}

/// Reads all columns of tiles, some at once if there are threads.
fn columns<'a>(
    frame: &'a Reading<'a>,
    data: &'a [u8],
    threads: usize,
) -> Result<Vec<Job<'a>>, Error> {
    let head = frame.head;
    let (wide, high) = frame.shape.eights();
    let across = size(1u32.wrapping_shl(head.columns.into()));
    let down = size(1u32.wrapping_shl(head.rows.into()));
    let all = tiles(data, across.saturating_mul(down))?;
    let mut jobs = Vec::new();
    jobs.try_reserve_exact(across).map_err(|_e| Error::OutOfMemory)?;
    for (from, to) in bounds(wide, head.columns) {
        jobs.push(Job { from, to, tile: Mutex::new(None) });
    }
    let one = |job: &Job<'a>, number: usize| {
        let mut tile = Tile::new(frame, job.from, job.to)?;
        let mut which = number;
        for (top, bottom) in bounds(high, head.rows) {
            tile.read(all.get(which).copied().unwrap_or_default(), top, bottom)?;
            which = which.wrapping_add(across);
        }
        Ok(tile)
    };
    let next = AtomicUsize::new(0);
    let mut each = many(threads.max(1).min(jobs.len()), ())?;
    parallel::run(&mut each, |()| {
        loop {
            let number = next.fetch_add(1, Ordering::Relaxed);
            let Some(job) = jobs.get(number) else { return };
            let own = one(job, number);
            *job.tile.lock().unwrap_or_else(PoisonError::into_inner) = Some(own);
        }
    });
    Ok(jobs)
}
