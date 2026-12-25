//! Where a picture's squares are, in which order they are stored, and what is known of them (§6.3, §6.4, §6.5).

use crate::sets::{Sequence, Settings, Tiles};
use crate::slice::Slice;
use crate::{Error, at, many, size};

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

impl Grid {
    pub(crate) fn new(sequence: &Sequence, tiles: Option<&Tiles>) -> Result<Self, Error> {
        let side = sequence.blocks.1;
        let squares = |v: u32| v.div_ceil(1u32.wrapping_shl(side));
        let (across, down) = (squares(sequence.size.0), squares(sequence.size.1));
        let count = size(across.checked_mul(down).ok_or(Error::OutOfMemory)?);
        let counts = tiles.map_or((1, 1), |own| own.counts);
        let sizes = tiles.and_then(|own| own.sizes.as_ref());
        let cols = bounds(counts.0, sizes.map(|own| own.0.as_slice()), across)?;
        let rows = bounds(counts.1, sizes.map(|own| own.1.as_slice()), down)?;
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

/// What is known of four by four samples of light.
#[derive(Clone, Copy, Default)]
pub(crate) struct Cell {
    /// An edge that is filtered is at its left, or above it.
    pub(crate) left: bool,
    pub(crate) above: bool,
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
    /// Its slice, once it is there.
    pub(crate) slice: Option<Slice>,
    pub(crate) offsets: [Offsets; 3],
}

/// What is known of a picture beside its samples.
pub(crate) struct Map {
    pub(crate) grid: Grid,
    cells: Vec<Cell>,
    /// How many cells a row has, and how many rows there are.
    pub(crate) wide: u32,
    pub(crate) high: u32,
    pub(crate) squares: Vec<Square>,
    /// Some cells are kept as they are.
    pub(crate) some_kept: bool,
    /// Filters go on over the edges of tiles.
    pub(crate) across_tiles: bool,
}

impl Map {
    pub(crate) fn new(sequence: &Sequence, settings: &Settings) -> Result<Self, Error> {
        let grid = Grid::new(sequence, settings.tiles.as_ref())?;
        let (wide, high) = (sequence.size.0.div_ceil(4), sequence.size.1.div_ceil(4));
        let count = size(wide).checked_mul(size(high)).ok_or(Error::OutOfMemory)?;
        Ok(Self {
            cells: many(count, Cell::default())?,
            wide,
            high,
            squares: many(size(grid.count()), Square::default())?,
            grid,
            some_kept: false,
            across_tiles: settings.tiles.is_none_or(|own| own.across),
        })
    }

    /// The cell of a sample of light.
    #[inline]
    pub(crate) fn cell(&self, x: u32, y: u32) -> Cell {
        at(&self.cells, size((y / 4).wrapping_mul(self.wide).wrapping_add(x / 4)))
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

    pub(crate) fn square(&self, which: u32) -> Square {
        at(&self.squares, size(which))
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
        let from = |which: u32| self.square(which).slice.map(|own| own.from);
        let (now_at, now_tile, _) = self.grid.place(now);
        let (then_at, then_tile, _) = self.grid.place(then);
        then_at < now_at && then_tile == now_tile && from(then) == from(now)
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
