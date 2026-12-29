//! Reads a frame: all but its samples. Its columns of tiles are read apart from each other, and then put together.

use crate::codes::{Counts, Probs, Ways};
use crate::frame::Shape;
use crate::header::Header;
use crate::map::{Cell, Column, Table, Works};
use crate::tile::{Own, Reading, bounds, tiles};
use crate::vectors::{Old, left};
use crate::{Error, size};
use paranoid_reel::crew::{Went, shared};
use std::sync::Arc;

/// What a frame leaves for those after it, besides its samples.
#[derive(Debug)]
pub(crate) struct Left {
    /// The probabilities, if any frame may use them.
    pub(crate) probs: Option<Probs>,
    pub(crate) old: Table<Old>,
    /// Which part of the frame each block is of, if that was told.
    pub(crate) parts: Option<Table<u8>>,
    pub(crate) is_whole: bool,
}

/// What a frame's samples are made from.
#[derive(Debug)]
pub(crate) struct Drawn {
    pub(crate) columns: Vec<Column>,
    pub(crate) cells: Table<Cell>,
}

/// What a frame is read with.
pub(crate) struct Source<'a> {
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
}

/// What is said before the tiles, and where they are: the same for all columns.
struct Opened {
    /// All of the frame.
    data: Vec<u8>,
    tiles: Vec<(usize, usize)>,
    probs: Probs,
    ways: Ways,
    /// The probabilities could be read.
    is_there: bool,
}

/// A column of tiles that is read apart from the others.
pub(crate) struct Piece {
    opened: Arc<Opened>,
    number: usize,
    own: Own,
}

/// Memory for reading another frame.
#[derive(Default)]
pub(crate) struct Spare {
    data: Vec<u8>,
    columns: Vec<Own>,
    works: Vec<Works>,
    cells: Table<Cell>,
}

/// A frame that is being read.
pub(crate) struct Job {
    /// All of it, until it is opened.
    data: Vec<u8>,
    opened: Option<Arc<Opened>>,
    pieces: Vec<Option<Piece>>,
    spare: Spare,
}

/// One more, if there is memory.
fn put<T>(list: &mut Vec<T>, own: T) {
    if list.try_reserve(1).is_ok() {
        list.push(own);
    }
}

impl Spare {
    /// What samples were made from.
    pub(crate) fn take(&mut self, own: Drawn) {
        self.cells = own.cells;
        own.columns.into_iter().for_each(|own| put(&mut self.works, own.works));
    }
}

impl Job {
    /// Of all the data of a frame.
    pub(crate) fn new(data: &[u8], mut spare: Spare) -> Result<Self, Error> {
        let mut own = std::mem::take(&mut spare.data);
        own.clear();
        own.try_reserve_exact(data.len()).map_err(|_e| Error::OutOfMemory)?;
        own.extend_from_slice(data);
        Ok(Self { data: own, opened: None, pieces: Vec::new(), spare })
    }

    /// Reads on: first what is said before the tiles, and then, once all of these are read, there is nothing more.
    ///
    /// # Errors
    /// [`Error::OutOfMemory`]: what is damaged is read as far as it goes.
    pub(crate) fn read(&mut self, own: &Source<'_>) -> Result<Went, Error> {
        if self.opened.is_some() {
            return Ok(Went::Ended);
        }
        let Source { head, shape, .. } = own;
        let mut probs = own.probs.cloned().unwrap_or_default();
        let data = std::mem::take(&mut self.data);
        let rest = data.get(head.long..).unwrap_or_default();
        let (second, rest) = rest.split_at_checked(head.second).unwrap_or((rest, &[]));
        let read = probs.read(second, head);
        let is_there = read.is_ok();
        let ways = read.unwrap_or_default();
        // (Without its probabilities nothing can be read.)
        let rest = if is_there { rest } else { &[] };
        let across = size(1u32.wrapping_shl(head.columns.into()));
        let down = size(1u32.wrapping_shl(head.rows.into()));
        let mut tiles = tiles(rest, across.saturating_mul(down))?;
        // (These are of what is after the header.)
        let from = data.len().saturating_sub(rest.len());
        for (first, end) in &mut tiles {
            (*first, *end) = (first.saturating_add(from), end.saturating_add(from));
        }
        let opened = shared(Opened { data, tiles, probs, ways, is_there })?;
        self.pieces.try_reserve_exact(across).map_err(|_e| Error::OutOfMemory)?;
        for ((from, to), number) in bounds(shape.eights().0, head.columns).zip(0..usize::MAX) {
            let mut gone = self.spare.columns.pop().unwrap_or_default();
            if let Some(works) = self.spare.works.pop() {
                gone.works = works;
            }
            let own = Own::new((head, shape), (from, to), gone)?;
            self.pieces.push(Some(Piece { opened: Arc::clone(&opened), number, own }));
        }
        self.opened = Some(opened);
        Ok(Went::Apart(u32::try_from(across).unwrap_or(0)))
    }

    /// Whether anything of it was read.
    pub(crate) fn is_begun(&self) -> bool {
        self.opened.is_some()
    }

    /// Memory for another, if nothing of this one had to be read.
    pub(crate) fn unused(self) -> Spare {
        Spare { data: self.data, ..self.spare }
    }

    pub(crate) fn take(&mut self, which: u32) -> Option<Piece> {
        self.pieces.get_mut(size(which))?.take()
    }

    pub(crate) fn give(&mut self, which: u32, own: Piece) {
        if let Some(slot) = self.pieces.get_mut(size(which)) {
            *slot = Some(own);
        }
    }

    /// Puts together what was read of all columns: what the frame leaves, if that is asked for, whether all of it was there, what its samples are
    /// made from, and memory for another.
    pub(crate) fn end(
        self,
        own: &Source<'_>,
        leaves: bool,
    ) -> Result<(Option<Left>, bool, Drawn, Spare), Error> {
        let Self { opened, pieces, mut spare, .. } = self;
        let head = own.head;
        let opened = opened.ok_or(Error::OutOfMemory)?;
        let mut is_whole = opened.is_there;
        let (wide, high) = own.shape.eights();
        let mut cells = Table::again(wide, high, std::mem::take(&mut spare.cells))?;
        let is_told = leaves && head.segments.and(head.told).is_some();
        let mut parts = is_told.then(|| Table::new(wide, high)).transpose()?;
        let mut counts = Counts::default();
        let mut columns = Vec::new();
        columns.try_reserve_exact(pieces.len()).map_err(|_e| Error::OutOfMemory)?;
        for piece in pieces {
            let mut piece = piece.ok_or(Error::OutOfMemory)?.own;
            is_whole &= piece.is_whole;
            let column = piece.column();
            let (own_cells, own_parts, own_counts) = piece.cells();
            cells.put(own_cells, column.from);
            if let (Some(parts), Some(own)) = (&mut parts, own_parts) {
                parts.put(own, column.from);
            }
            counts.add(own_counts);
            columns.push(column);
            put(&mut spare.columns, piece);
        }
        let left = if leaves {
            // (What a damaged frame had says nothing.)
            let after = head.keeps.then(|| {
                if head.learns && is_whole {
                    let before = own.probs.cloned().unwrap_or_default();
                    opened.probs.learned(&before, &counts, (head, &opened.ways), own.is_first)
                } else {
                    opened.probs.clone()
                }
            });
            Some(Left { probs: after, old: left(&cells)?, parts, is_whole })
        } else {
            None
        };
        if let Some(opened) = Arc::into_inner(opened) {
            spare.data = opened.data;
        }
        Ok((left, is_whole, Drawn { columns, cells }, spare))
    }
}

impl Piece {
    /// Reads on, as far as there is time: whether that is all of it.
    ///
    /// # Errors
    /// As [`Job::read`].
    pub(crate) fn read(
        &mut self,
        own: &Source<'_>,
        is_over: &dyn Fn() -> bool,
    ) -> Result<bool, Error> {
        let Opened { data, tiles, probs, ways, .. } = &*self.opened;
        let frame =
            Reading::new((own.head, *ways, probs), own.shape, (own.old, own.parts), own.keep);
        let across = 1usize.wrapping_shl(own.head.columns.into());
        let tile = |row: u32| {
            let number = size(row).wrapping_mul(across).wrapping_add(self.number);
            let (from, to) = tiles.get(number).copied().unwrap_or_default();
            data.get(from..to).unwrap_or_default()
        };
        self.own.read(&frame, tile, is_over)
    }
}
