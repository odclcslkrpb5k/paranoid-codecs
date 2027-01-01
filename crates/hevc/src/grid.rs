//! Where a picture's squares are, in which order they are stored, and what is known of them (§6.3, §6.4, §6.5).

use crate::frame::Turns;
use crate::sets::{Sequence, Settings, Tiles};
use crate::slice::Slice;
use crate::vectors::{Area, Motion};
use crate::works::Mark;
use crate::{Error, at, many, renew, size};
use std::num::NonZeroU32;
use std::ops::Range;

/// The squares a picture is made of (`CTB`), and the tiles.
pub(crate) struct Grid {
    pub(crate) across: u32,
    pub(crate) down: u32,
    /// Their side, as a power of two.
    pub(crate) side: u32,
    /// Which square of the picture, row after row, is stored after so many.
    order: Vec<u32>,
    /// After how many each is stored, in which tile it is, and the column its tile begins at.
    places: Vec<(u32, u32, u32)>,
}

/// Where tiles begin, and where the last ends.
fn bounds(count: usize, sizes: Option<&[u32]>, all: u32) -> Result<Vec<u32>, Error> {
    let mut out: Vec<u32> = many(0, 0)?;
    out.try_reserve_exact(count.max(1).saturating_add(1)).map_err(|_e| Error::OutOfMemory)?;
    out.push(0);
    let parts = u32::try_from(count).unwrap_or(1).max(1);
    let mut from = 0u32;
    for i in 1..=parts {
        from = match sizes {
            _ if i == parts => all,
            Some(sizes) => from.saturating_add(at(sizes, size(i).wrapping_sub(1))),
            None => i.saturating_mul(all).checked_div(parts).unwrap_or(0),
        };
        if from > all || out.last().is_some_and(|last| *last >= from) {
            return Err(Error::Corrupt("tiles with nothing in them"));
        }
        out.push(from);
    }
    Ok(out)
}

/// How many squares a picture has across and down, and where its tiles begin and the last ends.
pub(crate) struct Tiled {
    pub(crate) across: u32,
    pub(crate) down: u32,
    cols: Vec<u32>,
    rows: Vec<u32>,
}

impl Tiled {
    pub(crate) fn new(sequence: &Sequence, tiles: Option<&Tiles>) -> Result<Self, Error> {
        let squares = |v: u32| v.div_ceil(1u32.wrapping_shl(sequence.blocks.1));
        let (across, down) = (squares(sequence.size.0), squares(sequence.size.1));
        let counts = tiles.map_or((1, 1), |own| own.counts);
        let sizes = tiles.and_then(|own| own.sizes.as_ref());
        let cols = bounds(counts.0, sizes.map(|own| own.0.as_slice()), across)?;
        let rows = bounds(counts.1, sizes.map(|own| own.1.as_slice()), down)?;
        Ok(Self { across, down, cols, rows })
    }

    /// How wide tiles are, and how high.
    pub(crate) fn sizes(&self) -> Result<[Vec<u32>; 2], Error> {
        let mut out = [Vec::new(), Vec::new()];
        for (to, bounds) in out.iter_mut().zip([&self.cols, &self.rows]) {
            to.try_reserve_exact(bounds.len()).map_err(|_e| Error::OutOfMemory)?;
            let each = bounds.iter().zip(bounds.iter().skip(1));
            to.extend(each.map(|(from, to)| to.saturating_sub(*from)));
        }
        Ok(out)
    }
}

impl Grid {
    pub(crate) fn new(sequence: &Sequence, tiles: Option<&Tiles>) -> Result<Self, Error> {
        let side = sequence.blocks.1;
        let Tiled { across, down, cols, rows } = Tiled::new(sequence, tiles)?;
        let count = size(across.checked_mul(down).ok_or(Error::OutOfMemory)?);
        let mut order: Vec<u32> = many(0, 0)?;
        order.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        let mut places = many(count, (0, 0, 0))?;
        let (mut stored, mut tile) = (0u32, 0u32);
        for (&top, &bottom) in rows.iter().zip(rows.iter().skip(1)) {
            for (&left, &right) in cols.iter().zip(cols.iter().skip(1)) {
                for row in top..bottom {
                    for col in left..right {
                        let which = row.wrapping_mul(across).wrapping_add(col);
                        order.push(which);
                        if let Some(slot) = places.get_mut(size(which)) {
                            *slot = (stored, tile, left);
                        }
                        stored = stored.wrapping_add(1);
                    }
                }
                tile = tile.wrapping_add(1);
            }
        }
        Ok(Self { across, down, side, order, places })
    }

    pub(crate) fn count(&self) -> u32 {
        self.across.saturating_mul(self.down)
    }

    /// The square that is stored after so many, if there is one.
    pub(crate) fn stored(&self, after: u32) -> Option<u32> {
        self.order.get(size(after)).copied()
    }

    /// After how many a square is stored, its tile, and the column that begins at.
    pub(crate) fn place(&self, which: u32) -> (u32, u32, u32) {
        at(&self.places, size(which))
    }
}

/// What a block is predicted from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    /// Its own picture.
    #[default]
    Own,
    /// Other pictures.
    Others,
    /// The same, and nothing is said of how it differs (`cu_skip_flag`).
    Skipped,
}

/// What is known of four by four samples of light.
#[derive(Clone, Copy, Default)]
pub(crate) struct Cell {
    pub(crate) kind: Kind,
    /// Some number is not nothing in the square that it was transformed in.
    pub(crate) coded: bool,
    /// It stays as it is stored.
    pub(crate) kept: bool,
    /// How often its square was split.
    pub(crate) depth: u8,
    /// How it is predicted.
    pub(crate) mode: u8,
    /// How coarse its steps are.
    pub(crate) step: i8,
}

/// Offsets that are added to the samples of a square (§7.4.9.3.2).
#[derive(Clone, Copy, Default)]
pub(crate) enum Offsets {
    #[default]
    None,
    /// To samples of four of 32 levels, from this one on.
    Levels(u8, [i16; 4]),
    /// To samples unlike those next to them, along one of four lines.
    Lines(u8, [i16; 4]),
}

/// What is known of a square of the picture.
#[derive(Clone, Copy, Default)]
pub(crate) struct Square {
    /// Its slice, once it is there: its number in [`Map::slices`], and one more.
    slice: Option<NonZeroU32>,
    /// The first square of that.
    begins: u32,
    pub(crate) offsets: [Offsets; 3],
    /// How strong its strongest edges are, of those between columns and of those between rows ([`Map::mark`]).
    pub(crate) strongest: [u8; 2],
    /// What there is to do for its samples.
    pub(crate) from: Mark,
    pub(crate) to: Mark,
}

impl Square {
    pub(crate) fn is_there(&self) -> bool {
        self.slice.is_some()
    }
}

/// What a row of the largest squares has to know of the one above it: its last cells, and its squares.
pub(crate) struct Above {
    cells: Vec<Cell>,
    squares: Vec<Square>,
}

/// Copies a part of one to a part of another.
fn copy<T: Copy>(to: &mut [T], at: Range<usize>, from: &[T], own: Range<usize>) {
    let to = to.get_mut(at).unwrap_or_default();
    to.iter_mut().zip(from.get(own).unwrap_or_default()).for_each(|(to, from)| *to = *from);
}

/// What is known of a picture beside its samples.
pub(crate) struct Map {
    pub(crate) grid: Grid,
    cells: Vec<Cell>,
    /// For each cell how strong the edge at its left is, and that above it (`bS`): 0 for one that is not filtered, to 2.
    edges: [Vec<u8>; 2],
    /// How many cells a row has, and how many rows there are.
    pub(crate) wide: u32,
    pub(crate) high: u32,
    pub(crate) squares: Vec<Square>,
    slices: Vec<Slice>,
    /// How many squares of each row are not there yet.
    left: Vec<u32>,
    /// What each cell is made of; nothing as long as no slice is made of other pictures.
    motion: Vec<Motion>,
    /// The pictures that slices are made of: [`Slice::lists`] says which.
    pub(crate) lists: Vec<Turns>,
    /// Some cells are kept as they are.
    pub(crate) some_kept: bool,
    /// Filters go on over the edges of tiles.
    pub(crate) across_tiles: bool,
}

impl Map {
    /// In the memory of another, if there is one.
    pub(crate) fn new(
        sequence: &Sequence,
        settings: &Settings,
        spare: Option<Self>,
    ) -> Result<Self, Error> {
        let grid = Grid::new(sequence, settings.tiles.as_ref())?;
        let (wide, high) = (sequence.size.0.div_ceil(4), sequence.size.1.div_ceil(4));
        let count = size(wide).checked_mul(size(high)).ok_or(Error::OutOfMemory)?;
        let squares = size(grid.count());
        let mut own = Self {
            wide,
            high,
            grid,
            some_kept: false,
            across_tiles: settings.tiles.is_none_or(|own| own.across),
            cells: Vec::new(),
            edges: [Vec::new(), Vec::new()],
            squares: Vec::new(),
            slices: Vec::new(),
            left: Vec::new(),
            motion: Vec::new(),
            lists: Vec::new(),
        };
        if let Some(Self { cells, edges, squares, slices, left, motion, lists, .. }) = spare {
            own = Self { cells, edges, squares, slices, left, motion, lists, ..own };
        }
        renew(&mut own.cells, count, Cell::default())?;
        for own in &mut own.edges {
            renew(own, count, 0)?;
        }
        renew(&mut own.squares, squares, Square::default())?;
        renew(&mut own.left, size(own.grid.down), own.grid.across)?;
        own.slices.clear();
        own.motion.clear();
        own.lists.clear();
        Ok(own)
    }

    /// The cell of a sample of light.
    #[inline]
    pub(crate) fn cell(&self, x: u32, y: u32) -> Cell {
        at(&self.cells, size((y / 4).wrapping_mul(self.wide).wrapping_add(x / 4)))
    }

    /// How strong edges are at the left of so many cells in a row, or above them, from that of a sample of light on, as far as there are any.
    pub(crate) fn edges(&self, x: u32, y: u32, count: usize, is_down: bool) -> &[u8] {
        let from = size((y / 4).wrapping_mul(self.wide));
        let [left, above] = &self.edges;
        let all = if is_down { above } else { left };
        let row = all.get(from..from.saturating_add(size(self.wide))).unwrap_or_default();
        let own = row.get(size(x / 4)..).unwrap_or_default();
        own.get(..count).unwrap_or(own)
    }

    /// The same of four cells that are along an edge, one below the other or in a row: 0 where there are none.
    #[inline]
    pub(crate) fn strengths(&self, x: u32, y: u32, is_down: bool) -> [u8; 4] {
        let wide = size(self.wide);
        let from = size(y / 4).wrapping_mul(wide).wrapping_add(size(x / 4));
        let [left, above] = &self.edges;
        if x / 4 >= self.wide {
            return [0; 4];
        }
        if is_down {
            let inside = wide.wrapping_sub(size(x / 4));
            if inside >= 4
                && let Some(own) = above.get(from..).and_then(|own| own.first_chunk::<4>())
            {
                return *own;
            }
            let mut to = [0; 4];
            let own = above.get(from..from.wrapping_add(inside)).unwrap_or_default();
            to.iter_mut().zip(own).for_each(|(to, own)| *to = *own);
            return to;
        }
        let mut own = left.get(from..).unwrap_or_default().iter().step_by(wide.max(1));
        [0; 4].map(|_: u8| own.next().copied().unwrap_or(0))
    }

    /// Notes how strong the edge at the left of so many cells is that are one below the other, or above some in a row (§8.7.2.4): `whole` is
    /// one between blocks that are transformed, and `differ` says of two that are made of others whether they are made of so different ones that
    /// there is an edge.
    pub(crate) fn mark(
        &mut self,
        (x, y): (u32, u32),
        (count, is_down): (u32, bool),
        whole: bool,
        differ: impl Fn(&[Turns], Motion, Motion) -> bool,
    ) {
        let wide = size(self.wide);
        let first = size(y / 4).wrapping_mul(wide).wrapping_add(size(x / 4));
        let (along, across) = if is_down { (1, wide) } else { (wide, 1) };
        let [left, above] = &mut self.edges;
        let edges = if is_down { above } else { left };
        // (Mostly many cells beside each other are made of the same.)
        let (mut last, mut strongest) = (None, 0);
        for i in 0..size(count) {
            let own = first.wrapping_add(along.wrapping_mul(i));
            let other = own.wrapping_sub(across);
            let (a, b) = (at(&self.cells, own), at(&self.cells, other));
            let strength = if a.kind == Kind::Own || b.kind == Kind::Own {
                2
            } else if whole && (a.coded || b.coded) {
                1
            } else {
                let both = (at(&self.motion, own), at(&self.motion, other));
                match last {
                    Some((then, strength)) if then == both => strength,
                    _ => {
                        let strength = u8::from(differ(&self.lists, both.0, both.1));
                        last = Some((both, strength));
                        strength
                    }
                }
            };
            strongest = strength.max(strongest);
            if let Some(slot) = edges.get_mut(own) {
                *slot = strength.max(*slot);
            }
        }
        let square = self.square_of(x, y);
        if let Some(own) = self.squares.get_mut(size(square)) {
            let [left, above] = &mut own.strongest;
            let slot = if is_down { above } else { left };
            *slot = strongest.max(*slot);
        }
    }

    /// Which of [`Self::lists`] the slice of a square has.
    pub(crate) fn lists_of(&self, square: u32) -> Option<usize> {
        self.slice(square).map(|own| own.lists)
    }

    /// A slice that is made of other pictures begins: its number among them.
    pub(crate) fn begin_lists(&mut self, own: Turns) -> Result<usize, Error> {
        if self.motion.is_empty() {
            renew(&mut self.motion, self.cells.len(), Motion::default())?;
        }
        self.lists.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.lists.push(own);
        Ok(self.lists.len().saturating_sub(1))
    }

    /// The pictures of the slice that a sample of light is in.
    pub(crate) fn turns(&self, (x, y): (u32, u32)) -> Option<&Turns> {
        self.lists.get(self.slice(self.square_of(x, y))?.lists)
    }

    /// What the cell of a sample of light is made of.
    #[inline]
    pub(crate) fn motion(&self, x: u32, y: u32) -> Motion {
        at(&self.motion, size((y / 4).wrapping_mul(self.wide).wrapping_add(x / 4)))
    }

    pub(crate) fn set_motion(&mut self, own: Area, motion: Motion) {
        for row in own.y / 4..own.y.wrapping_add(own.high) / 4 {
            let from = size(row.wrapping_mul(self.wide).wrapping_add(own.x / 4));
            let to = from.saturating_add(size(own.wide / 4));
            self.motion.get_mut(from..to).unwrap_or_default().fill(motion);
        }
    }

    /// Changes the cells of a square of so many samples.
    pub(crate) fn change(
        &mut self,
        (x, y): (u32, u32),
        side: u32,
        mut change: impl FnMut(&mut Cell),
    ) {
        for row in y / 4..(y / 4).saturating_add(side / 4).min(self.high) {
            let from = size(row.wrapping_mul(self.wide).wrapping_add(x / 4));
            let to = from.saturating_add(size(side / 4));
            self.cells.get_mut(from..to).unwrap_or_default().iter_mut().for_each(&mut change);
        }
    }

    /// The square a sample of light is in.
    pub(crate) fn square_of(&self, x: u32, y: u32) -> u32 {
        let side = self.grid.side;
        y.wrapping_shr(side).wrapping_mul(self.grid.across).wrapping_add(x.wrapping_shr(side))
    }

    /// A slice begins, or a part of one: its number.
    pub(crate) fn begin_slice(&mut self, own: Slice) -> Result<NonZeroU32, Error> {
        self.slices.try_reserve(1).map_err(|_e| Error::OutOfMemory)?;
        self.slices.push(own);
        let count = u32::try_from(self.slices.len()).ok().and_then(NonZeroU32::new);
        count.ok_or(Error::OutOfMemory)
    }

    /// Says of which slice a square is.
    pub(crate) fn begin_square(&mut self, which: u32, slice: NonZeroU32, begins: u32, from: Mark) {
        if let Some(own) = self.squares.get_mut(size(which)) {
            (own.slice, own.begins, own.from, own.to) = (Some(slice), begins, from, from);
        }
    }

    /// A square is read: its row, if that is the last of it.
    pub(crate) fn end_square(&mut self, which: u32, to: Mark) -> Option<u32> {
        self.squares.get_mut(size(which))?.to = to;
        let row = which.checked_div(self.grid.across)?;
        let left = self.left.get_mut(size(row))?;
        *left = left.saturating_sub(1);
        (*left == 0).then_some(row)
    }

    /// The slice of a square, once it is there.
    pub(crate) fn slice(&self, which: u32) -> Option<&Slice> {
        self.squares.get(size(which)).and_then(|own| self.slice_of(own))
    }

    pub(crate) fn slice_of(&self, own: &Square) -> Option<&Slice> {
        self.slices.get(size(own.slice?.get()).wrapping_sub(1))
    }

    /// A map of a row of the largest squares alone, from a column on, with a place for the one above it: that row is its second. (After it there is a third of
    /// which nothing is known, as a slice may go on there.)
    pub(crate) fn strip(&self, row: u32, col: u32, spare: Option<Self>) -> Result<Self, Error> {
        let (across, side) = (self.grid.across, self.grid.side);
        let cells = 1u32.wrapping_shl(side) / 4;
        let high = self.high.saturating_sub(row.saturating_mul(cells)).min(cells);
        let high = high.saturating_add(cells);
        let (mut order, mut places) = (Vec::new(), Vec::new());
        let mut own = Self {
            wide: self.wide,
            high,
            grid: Grid { across, down: 3, side, order: Vec::new(), places: Vec::new() },
            some_kept: false,
            across_tiles: self.across_tiles,
            cells: Vec::new(),
            edges: [Vec::new(), Vec::new()],
            squares: Vec::new(),
            slices: Vec::new(),
            left: Vec::new(),
            motion: Vec::new(),
            lists: Vec::new(),
        };
        if let Some(Self { cells, edges, squares, slices, left, grid, .. }) = spare {
            (order, places) = (grid.order, grid.places);
            own = Self { cells, edges, squares, slices, left, ..own };
        }
        let count = across.saturating_mul(3);
        renew(&mut order, size(count), 0)?;
        renew(&mut places, size(count), (0, 0, 0))?;
        for ((to, place), which) in order.iter_mut().zip(&mut places).zip(0..count) {
            (*to, *place) = (which, (which, 0, 0));
        }
        (own.grid.order, own.grid.places) = (order, places);
        let count = size(self.wide).saturating_mul(size(high));
        renew(&mut own.cells, count, Cell::default())?;
        for own in &mut own.edges {
            renew(own, count, 0)?;
        }
        renew(&mut own.squares, size(across).saturating_mul(3), Square::default())?;
        renew(&mut own.left, 3, across)?;
        if let Some(left) = own.left.get_mut(1) {
            *left = left.saturating_sub(col);
        }
        own.slices.clear();
        own.slices.try_reserve(self.slices.len()).map_err(|_e| Error::OutOfMemory)?;
        own.slices.extend_from_slice(&self.slices);
        Ok(own)
    }

    /// What a row has to know of the one above it: nothing, if it is the first.
    pub(crate) fn above(&self, row: u32) -> Result<Above, Error> {
        let mut own = Above {
            cells: many(size(self.wide), Cell::default())?,
            squares: many(size(self.grid.across), Square::default())?,
        };
        if let Some(before) = row.checked_sub(1) {
            let first = size(before.saturating_mul(self.grid.across));
            let from = self.squares.get(first..).unwrap_or_default();
            own.squares.iter_mut().zip(from).for_each(|(to, from)| *to = *from);
            let line = row.saturating_mul(1u32.wrapping_shl(self.grid.side) / 4).wrapping_sub(1);
            let from = self.cells.get(size(line.saturating_mul(self.wide))..).unwrap_or_default();
            own.cells.iter_mut().zip(from).for_each(|(to, from)| *to = *from);
        }
        Ok(own)
    }

    /// The cells of some columns of squares in a row of cells.
    fn of_columns(&self, line: u32, columns: &Range<u32>) -> Range<usize> {
        let cells = 1u32.wrapping_shl(self.grid.side) / 4;
        let first = line.saturating_mul(self.wide);
        let place = |col: u32| size(first.saturating_add(col.saturating_mul(cells).min(self.wide)));
        place(columns.start)..place(columns.end)
    }

    /// Of a map of a row: what is known of some squares above it.
    pub(crate) fn put_above(&mut self, own: &Above, columns: Range<u32>) {
        let inside = self.of_columns(0, &columns);
        let line = (1u32.wrapping_shl(self.grid.side) / 4).wrapping_sub(1);
        let to = self.of_columns(line, &columns);
        let to = self.cells.get_mut(to).unwrap_or_default();
        let from = own.cells.get(inside).unwrap_or_default();
        to.iter_mut().zip(from).for_each(|(to, from)| *to = *from);
        let squares = size(columns.start)..size(columns.end);
        let to = self.squares.get_mut(squares.clone()).unwrap_or_default();
        let from = own.squares.get(squares).unwrap_or_default();
        to.iter_mut().zip(from).for_each(|(to, from)| *to = *from);
    }

    /// Of a map of a row: writes down what the next has to know of a square. (It has a next one only if it has all its lines.)
    pub(crate) fn take_above(&self, own: &mut Above, col: u32) {
        let columns = col..col.saturating_add(1);
        let to = own.cells.get_mut(self.of_columns(0, &columns)).unwrap_or_default();
        let line = (2u32.wrapping_shl(self.grid.side) / 4).wrapping_sub(1);
        let from = self.cells.get(self.of_columns(line, &columns)).unwrap_or_default();
        to.iter_mut().zip(from).for_each(|(to, from)| *to = *from);
        let from = self.squares.get(size(self.grid.across.saturating_add(col)));
        if let (Some(to), Some(from)) = (own.squares.get_mut(size(col)), from) {
            *to = *from;
        }
    }

    /// Of a map of a row: how many squares are there from a column on.
    pub(crate) fn count_own(&self, col: u32) -> u32 {
        let across = self.grid.across;
        let row = self.squares.get(size(across)..size(across).saturating_mul(2));
        let row = row.and_then(|own| own.get(size(col)..)).unwrap_or_default();
        row.iter().take_while(|own| own.is_there()).fold(0, |count, _| count.saturating_add(1))
    }

    /// Whether any of some squares of a row is there already.
    pub(crate) fn has_any(&self, row: u32, columns: Range<u32>) -> bool {
        let first = size(row.saturating_mul(self.grid.across));
        let all = self
            .squares
            .get(first..)
            .and_then(|own| own.get(size(columns.start)..size(columns.end)));
        all.is_none_or(|own| own.iter().any(Square::is_there))
    }

    /// So many squares more of a row are there: whether these are the last.
    pub(crate) fn take_left(&mut self, row: u32, count: u32) -> bool {
        let Some(left) = self.left.get_mut(size(row)) else { return false };
        *left = left.saturating_sub(count);
        *left == 0
    }

    /// Takes over squares from the map of their row, for which there was so much to do before.
    pub(crate) fn join(&mut self, own: &Self, row: u32, columns: Range<u32>, before: Mark) {
        self.some_kept |= own.some_kept;
        let first = row.saturating_mul(self.grid.across);
        for col in columns.clone() {
            let from = own.squares.get(size(own.grid.across.saturating_add(col)));
            let to = self.squares.get_mut(size(first.saturating_add(col)));
            if let (Some(to), Some(from)) = (to, from) {
                *to = Square { from: from.from.after(before), to: from.to.after(before), ..*from };
            }
        }
        let cells = 1u32.wrapping_shl(self.grid.side) / 4;
        let top = row.saturating_mul(cells);
        for line in 0..own.high.saturating_sub(cells) {
            let to = self.of_columns(top.saturating_add(line), &columns);
            let from = own.of_columns(cells.saturating_add(line), &columns);
            copy(&mut self.cells, to.clone(), &own.cells, from.clone());
            for (edges, own) in self.edges.iter_mut().zip(&own.edges) {
                copy(edges, to.clone(), own, from.clone());
            }
        }
    }

    /// Whether two squares are of the same slice, or both of none.
    pub(crate) fn is_same_slice(&self, one: u32, other: u32) -> bool {
        let of = |which: u32| {
            let own = self.squares.get(size(which));
            own.map(|own| (own.slice.is_some(), own.begins))
        };
        of(one) == of(other)
    }

    /// §6.4.1: whether what is at `other` was there before what is at `own`, in the same slice and tile.
    pub(crate) fn is_there(&self, own: (u32, u32), other: (u32, u32)) -> bool {
        if other.0 / 4 >= self.wide || other.1 / 4 >= self.high {
            // (One that is before the first is far after the last, as numbers here have no sign.)
            return false;
        }
        let (now, then) = (self.square_of(own.0, own.1), self.square_of(other.0, other.1));
        if now == then {
            return zigzag(other) <= zigzag(own);
        }
        let (now_at, now_tile, _) = self.grid.place(now);
        let (then_at, then_tile, _) = self.grid.place(then);
        then_at < now_at && then_tile == now_tile && self.is_same_slice(then, now)
    }
}

/// The order of cells in a square (§6.5.2): the bits of both numbers, one after the other.
fn zigzag((x, y): (u32, u32)) -> u32 {
    let spread = |v: u32| {
        let v = (v / 4) & 15;
        let v = (v | v.wrapping_shl(2)) & 0x33;
        (v | v.wrapping_shl(1)) & 0x55
    };
    spread(x) | spread(y).wrapping_shl(1)
}

#[cfg(test)]
mod tests {
    use super::bounds;

    #[test]
    fn tiles_have_something_in_them_and_are_in_the_picture() {
        assert_eq!(bounds(3, None, 10).unwrap(), [0, 3, 6, 10]);
        assert_eq!(bounds(3, Some(&[2, 7]), 10).unwrap(), [0, 2, 9, 10]);
        // (What the last would be is not said.)
        for sizes in [[2, 8], [2, 9], [11, 1], [0, 3], [3, 0], [u32::MAX, 5]] {
            assert!(bounds(3, Some(&sizes), 10).is_err(), "{sizes:?}");
        }
        assert!(bounds(11, None, 10).is_err());
    }
}
