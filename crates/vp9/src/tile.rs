//! Reads tiles: what each block is made of, and its numbers (§6.4).

use crate::bools::{Bools, Held};
use crate::codes::{
    Axis, AxisCounts, CLASS_TREE, Counts, FILTER_TREE, JOINT_TREE, MODE_TREE, PART_TREE, Probs,
    SEGMENT_TREE, SIZE_TREE, SPLIT_TREE, Two, WAY_TREE, Ways, count, tree,
};
use crate::frame::Shape;
use crate::header::{Header, SEGMENTS, Segment};
use crate::map::{
    Block, Cell, Column, MEAN, Mark, NEAR, NEAREST, NEW, NONE, Size, Table, Vector, Works,
    colour_square, push,
};
use crate::tables;
use crate::transform::{Placed, Waves};
use crate::vectors::{Around, Edge, Old, Spot, for_part, is_short};
use crate::{Error, at, renew, size};

/// One place of a square in the order in which its numbers are stored: where it is, and the two before it that say how large it is likely to be.
#[derive(Clone, Copy, Default)]
struct Step {
    place: u16,
    near: [u16; 2],
    /// The band of its number.
    band: u16,
}

/// Which of the places next to one say how large it is likely to be: both, the one above, or the one at the left.
#[derive(Clone, Copy, PartialEq)]
enum Next {
    Both,
    Above,
    Left,
}

/// An order with what is next to each place (§9.3.2), and with the bands of numbers (`coefband_4x4`, `coefband_8x8plus`).
#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn steps<const N: usize>(order: &[u16; N], side: u16, next: Next) -> [Step; N] {
    let mut out = [Step { place: 0, near: [0; 2], band: 0 }; N];
    let mut i = 1;
    while i < N {
        let place = order[i];
        let (row, col) = (place / side, place % side);
        let above = if row > 0 { place - side } else { place - 1 };
        let left = if col > 0 { place - 1 } else { place - side };
        let near = match next {
            Next::Both => [above, left],
            Next::Above if row > 0 => [above, above],
            Next::Left if col > 0 => [left, left],
            Next::Above => [left, left],
            Next::Left => [above, above],
        };
        let band = match i {
            1..=2 => 1,
            3..=5 => 2,
            6..=9 => 3,
            10..=12 => 4,
            13..=20 if N > 16 => 4,
            _ => 5,
        };
        out[i] = Step { place, near, band };
        i += 1;
    }
    out
}

/// The orders of each size of square: for those that are waves both ways, across only, and down only.
static STEPS_4: [[Step; 16]; 3] = [
    steps(&tables::EVEN_4, 4, Next::Both),
    steps(&tables::DOWN_4, 4, Next::Above),
    steps(&tables::OVER_4, 4, Next::Left),
];
/// Of 8.
static STEPS_8: [[Step; 64]; 3] = [
    steps(&tables::EVEN_8, 8, Next::Both),
    steps(&tables::DOWN_8, 8, Next::Above),
    steps(&tables::OVER_8, 8, Next::Left),
];
/// Of 16.
static STEPS_16: [[Step; 256]; 3] = [
    steps(&tables::EVEN_16, 16, Next::Both),
    steps(&tables::DOWN_16, 16, Next::Above),
    steps(&tables::OVER_16, 16, Next::Left),
];
/// Of 32.
static STEPS_32: [Step; 1024] = steps(&tables::EVEN_32, 32, Next::Both);

/// Probabilities of numbers above one, by that of a one (`pareto`, §9.3.2).
static LARGE: [[u8; 8]; 256] = large();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn large() -> [[u8; 8]; 256] {
    let mut out = [[0; 8]; 256];
    let mut prob = 1;
    while prob < 256 {
        let x = (prob - 1) / 2;
        let mut i = 0;
        while i < 8 {
            out[prob][i] = if prob % 2 == 1 {
                tables::TAILS[x][i]
            } else {
                u8::midpoint(tables::TAILS[x][i], tables::TAILS[x + 1][i])
            };
            i += 1;
        }
        prob += 1;
    }
    out
}

/// The tree of numbers above one (`token_tree`, from its fifth entry on): 2, 3, 4, and six kinds of larger ones.
const LARGE_TREE: [i8; 16] = [2, 6, 0, 4, -1, -2, 8, 10, -3, -4, 12, 14, -5, -6, -7, -8];
/// What kinds of larger numbers begin at, and how likely each of their bits is not to be set (`cat_probs`).
static KINDS: [(u32, &[u8]); 5] = [
    (5, &[159]),
    (7, &[165, 145]),
    (11, &[173, 148, 140]),
    (19, &[176, 155, 140, 135]),
    (35, &[180, 157, 141, 134, 130]),
];
/// The largest kind: its bits are more for samples of more than 8 bits, all of which are at the beginning.
const LAST_KIND: (u32, [u8; 18]) = (
    67,
    [255, 255, 255, 255, 254, 254, 254, 252, 249, 243, 230, 196, 177, 153, 140, 133, 130, 129],
);
/// How large each kind of number is for those next to it (`energy_class`), from 2 on.
const ENERGY: [u8; 9] = [2, 3, 3, 4, 4, 5, 5, 5, 5];

/// What is the same for all tiles of a frame.
pub(crate) struct Reading<'a> {
    pub(crate) head: &'a Header,
    pub(crate) ways: Ways,
    pub(crate) probs: &'a Probs,
    pub(crate) shape: Shape,
    /// What the frame before was made of, if that is used.
    pub(crate) old: Option<&'a Table<Old>>,
    /// Which part each block was of, if any was told.
    pub(crate) parts: Option<&'a Table<u8>>,
    /// Numbers are kept, and not only read.
    pub(crate) keep: bool,
    levels: [[[u8; 2]; 4]; SEGMENTS],
    /// For each part of the frame how coarse steps are: of light and colours, the first number and others.
    steps: [[[u16; 2]; 2]; SEGMENTS],
}

impl<'a> Reading<'a> {
    pub(crate) fn new(
        (head, ways, probs): (&'a Header, Ways, &'a Probs),
        shape: Shape,
        (old, parts): (Option<&'a Table<Old>>, Option<&'a Table<u8>>),
        keep: bool,
    ) -> Self {
        let segments = head.segments.unwrap_or_default();
        let levels = segments.map(|own| levels(head, own));
        let steps = segments.map(|own| coarseness(head, own));
        Self { head, ways, probs, shape, old, parts, keep, levels, steps }
    }
}

/// How strong the filter of edges is in a part, by which frame a block is made of and whether it moves (§8.8.1).
fn levels(head: &Header, own: Segment) -> [[u8; 2]; 4] {
    let mut level = i32::from(head.level);
    if let Some(own) = own.level {
        level = if head.absolute { own.into() } else { level.wrapping_add(own.into()) };
        level = level.clamp(0, 63);
    }
    let shift = u32::from(head.level).wrapping_shr(5);
    let mut out = [[0; 2]; 4];
    let ways = head.by_way.map(i32::from);
    for (from, to) in (0usize..).zip(&mut out) {
        for (way, to) in ways.into_iter().zip(to) {
            let mut own = level;
            if let Some(by_frame) = head.by_frame {
                own = own.wrapping_add(i32::from(at(&by_frame, from)).wrapping_shl(shift));
                if from > 0 {
                    own = own.wrapping_add(way.wrapping_shl(shift));
                }
            }
            *to = u8::try_from(own.clamp(0, 63)).unwrap_or(0);
        }
    }
    out
}

/// §8.6.1.
fn coarseness(head: &Header, own: Segment) -> [[u16; 2]; 2] {
    let mut index = i32::from(head.step);
    if let Some(own) = own.step {
        index = if head.absolute { own.into() } else { index.wrapping_add(own.into()) };
        index = index.clamp(0, 255);
    }
    let depth = usize::from(head.format.depth).saturating_sub(8) / 2;
    let one = |table: &[[u16; 256]; 3], off: i8| {
        let index = index.wrapping_add(off.into()).clamp(0, 255);
        table.get(depth).map_or(0, |own| at(own, usize::try_from(index).unwrap_or(0)))
    };
    let [light, colour, others] = head.off;
    [
        [one(&tables::FIRST_STEPS, light), one(&tables::STEPS, 0)],
        [one(&tables::FIRST_STEPS, colour), one(&tables::STEPS, others)],
    ]
}

/// What was above, for each eight samples across, of this column of tiles.
#[derive(Default)]
struct Above {
    splits: Vec<u8>,
    same: Vec<u8>,
    /// Twice as many: how four samples were predicted.
    modes: Vec<u8>,
    vectors: Vec<Edge>,
    /// Whether there were numbers, for each four samples of each plane.
    numbers: [Vec<u8>; 3],
}

/// The same at the left, in the square of 64.
#[derive(Default)]
struct Left {
    splits: [u8; 8],
    same: [u8; 8],
    modes: [u8; 16],
    vectors: [Edge; 8],
    numbers: [[u8; 16]; 3],
}

impl Above {
    /// As it is before the first tile, for so many eights of samples.
    fn renew(&mut self, room: usize) -> Result<(), Error> {
        let twice = room.saturating_mul(2);
        renew(&mut self.splits, room, 0)?;
        renew(&mut self.same, room, 0)?;
        renew(&mut self.modes, twice, MEAN)?;
        renew(&mut self.vectors, room, Edge::default())?;
        self.numbers.iter_mut().try_for_each(|own| renew(own, twice, 0))
    }
}

/// A column of tiles that is being read, for one who goes on later.
#[derive(Default)]
pub(crate) struct Own {
    from: u32,
    to: u32,
    /// Which of its tiles is read, and the row of eights in that; and where in its data, once that was begun.
    row: u32,
    y: u32,
    held: Option<Held>,
    /// Something is still to be read of that tile.
    is_there: bool,
    cells: Table<Cell>,
    parts: Option<Table<u8>>,
    counts: Counts,
    above: Above,
    pub(crate) works: Works,
    pub(crate) is_whole: bool,
}

impl Own {
    /// Nothing of it is read yet. This takes memory of another.
    pub(crate) fn new(
        (head, shape): (&Header, &Shape),
        (from, to): (u32, u32),
        gone: Self,
    ) -> Result<Self, Error> {
        let wide = to.saturating_sub(from);
        let (_, high) = shape.eights();
        let Self { cells, parts, mut above, mut works, .. } = gone;
        // (Blocks go over the frame's edge, up to that of a square of 64.)
        above.renew(size(wide.div_ceil(8).saturating_mul(8)))?;
        works.clear();
        let is_told = head.segments.and(head.told).is_some();
        let parts = is_told.then(|| Table::again(wide, high, parts.unwrap_or_default()));
        Ok(Self {
            from,
            to,
            cells: Table::again(wide, high, cells)?,
            parts: parts.transpose()?,
            above,
            works,
            is_whole: true,
            ..Self::default()
        })
    }

    /// What there is to make, once all is read; and where that begins.
    pub(crate) fn column(&mut self) -> Column {
        Column { from: self.from, to: self.to, works: std::mem::take(&mut self.works) }
    }

    pub(crate) fn cells(&self) -> (&Table<Cell>, Option<&Table<u8>>, &Counts) {
        (&self.cells, self.parts.as_ref(), &self.counts)
    }

    /// Goes on with it, as far as there is time: whether all is read. What is damaged ends a tile, and [`Self::is_whole`] says so. `tile` gives the
    /// data of each tile of the column.
    pub(crate) fn read<'a>(
        &mut self,
        frame: &'a Reading<'a>,
        tile: impl Fn(u32) -> &'a [u8],
        is_over: &dyn Fn() -> bool,
    ) -> Result<bool, Error> {
        let (_, high) = frame.shape.eights();
        let first = self.row;
        for ((top, bottom), row) in bounds(high, frame.head.rows).zip(0..u32::MAX).skip(size(first))
        {
            let data = tile(row);
            self.row = row;
            let bools = if let Some(own) = self.held {
                Some(Bools::again(data, own))
            } else {
                self.y = top;
                let own = Bools::new(data);
                self.is_there = own.is_some();
                own
            };
            // (Of one that is not there nothing is read.)
            let bools = bools.or_else(|| Bools::new(&[0])).ok_or(Error::Truncated)?;
            let mut tile = Tile::on(frame, bools, std::mem::take(self));
            let is_all = tile.read(bottom, is_over);
            *self = tile.left();
            if !is_all? {
                return Ok(false);
            }
            self.held = None;
            self.is_whole &= self.is_there || top == bottom || self.from == self.to;
        }
        // (So that one who goes on finds nothing more.)
        self.row = u32::MAX;
        let mark = self.works.mark();
        push(&mut self.works.marks, mark)?;
        Ok(true)
    }
}

/// Reads a column of tiles.
pub(crate) struct Tile<'a> {
    frame: &'a Reading<'a>,
    bools: Bools<'a>,
    from: u32,
    to: u32,
    pub(crate) cells: Table<Cell>,
    /// Which part each block is of, if that is told.
    pub(crate) parts: Option<Table<u8>>,
    pub(crate) counts: Counts,
    above: Above,
    left: Left,
    works: Works,
    /// Room for [`Square::read`].
    sizes: [u8; 1024],
    /// As [`Own`] has them.
    row: u32,
    y: u32,
    is_there: bool,
    is_whole: bool,
}

/// What a block is, while it is read.
#[derive(Clone, Copy)]
struct Now {
    spot: Spot,
    /// What is above and at the left, if there is anything.
    above: Option<Cell>,
    left: Option<Cell>,
    part: u8,
    skip: bool,
    square: u8,
    from: [u8; 2],
    filter: u8,
    /// As [`Cell::mode`].
    mode: u8,
    modes: [u8; 4],
    colours: u8,
    vectors: [[Vector; 4]; 2],
}

impl<'a> Tile<'a> {
    fn on(frame: &'a Reading<'a>, bools: Bools<'a>, own: Own) -> Self {
        let Own {
            from, to, row, y, is_there, cells, parts, counts, above, works, is_whole, ..
        } = own;
        Self {
            frame,
            bools,
            from,
            to,
            cells,
            parts,
            counts,
            above,
            left: Left::default(),
            works,
            sizes: [0; 1024],
            row,
            y,
            is_there,
            is_whole,
        }
    }

    /// All that is needed to go on.
    fn left(self) -> Own {
        let held = Some(self.bools.held());
        let Self { from, to, row, y, is_there, cells, parts, counts, above, works, .. } = self;
        let is_whole = self.is_whole;
        Own { from, to, row, y, held, is_there, cells, parts, counts, above, works, is_whole }
    }

    /// Reads the tile as far as there is time, up to a row of eights: whether that is all of it.
    fn read(&mut self, bottom: u32, is_over: &dyn Fn() -> bool) -> Result<bool, Error> {
        while self.y < bottom {
            if is_over() {
                return Ok(false);
            }
            self.left = Left::default();
            for x in (self.from..self.to).step_by(8) {
                let mark = self.works.mark();
                push(&mut self.works.marks, mark)?;
                if !self.is_there {
                    continue;
                }
                match self.split(x, self.y, Size::LARGEST) {
                    Ok(()) => {}
                    Err(Error::OutOfMemory) => return Err(Error::OutOfMemory),
                    Err(_) => self.is_there = false,
                }
                self.is_there &= !self.bools.is_over();
            }
            self.y = self.y.wrapping_add(8);
        }
        Ok(true)
    }

    /// A square, in parts (§6.4.3).
    fn split(&mut self, x: u32, y: u32, size: Size) -> Result<(), Error> {
        let (_, high) = self.frame.shape.eights();
        let (wide, _) = self.frame.shape.eights();
        if x >= wide || y >= high {
            return Ok(());
        }
        let (all, _) = size.eights();
        let half = all / 2;
        let (has_rows, has_cols) = (y.wrapping_add(half) < high, x.wrapping_add(half) < wide);
        let (col, row) = (crate::size(x.wrapping_sub(self.from)), crate::size(y & 7));
        let many = crate::size(all);
        let any = |list: &[u8], from: usize| {
            let own = list.get(from..from.wrapping_add(many)).unwrap_or_default();
            own.iter().fold(0, |all, own| all | own)
        };
        let log2 = size.fours().0.wrapping_sub(1);
        let bit = |own: u8| usize::from(own.wrapping_shr(3u32.wrapping_sub(log2)) & 1);
        let above = bit(any(&self.above.splits, col));
        let left = bit(any(&self.left.splits, row));
        // (Where more is said of small blocks the numbers come first: so the table is by how large they are.)
        let context = crate::size(log2).wrapping_mul(4).wrapping_add(left.wrapping_mul(2) | above);
        let probs =
            if self.frame.head.intra { &tables::KEY_SPLITS } else { &self.frame.probs.splits };
        let probs = at(probs, context);
        let way = match (has_rows, has_cols) {
            (true, true) => tree(&mut self.bools, &SPLIT_TREE, &probs),
            (false, true) => {
                if self.bools.read(probs[1]) {
                    3
                } else {
                    1
                }
            }
            (true, false) => {
                if self.bools.read(probs[2]) {
                    3
                } else {
                    2
                }
            }
            (false, false) => 3,
        };
        if let Some(own) = self.counts.splits.get_mut(context) {
            count(own, way.into());
        }
        let part = size.split(way & 1 == 1, way & 2 == 2);
        match way {
            _ if part.is_small() => self.block(x, y, part)?,
            0 => self.block(x, y, part)?,
            1 => {
                self.block(x, y, part)?;
                if has_rows {
                    self.block(x, y.wrapping_add(half), part)?;
                }
            }
            2 => {
                self.block(x, y, part)?;
                if has_cols {
                    self.block(x.wrapping_add(half), y, part)?;
                }
            }
            _ => {
                for (x, y) in [
                    (x, y),
                    (x.wrapping_add(half), y),
                    (x, y.wrapping_add(half)),
                    (x.wrapping_add(half), y.wrapping_add(half)),
                ] {
                    self.split(x, y, part)?;
                }
            }
        }
        if size == Size::EIGHT || way != 3 {
            let (wide, high) = part.fours();
            for (list, from, log2) in
                [(&mut self.above.splits[..], col, wide), (&mut self.left.splits[..], row, high)]
            {
                let own = list.get_mut(from..from.wrapping_add(many)).unwrap_or_default();
                own.fill(15u8.wrapping_shr(log2));
            }
        }
        Ok(())
    }

    /// §6.4.4.
    fn block(&mut self, x: u32, y: u32, size: Size) -> Result<(), Error> {
        let spot = Spot { x, y, size };
        let col = x.wrapping_sub(self.from);
        let mut now = Now {
            spot,
            above: (y > 0).then(|| self.cells.get(col, y.wrapping_sub(1))),
            left: (col > 0).then(|| self.cells.get(col.wrapping_sub(1), y)),
            part: 0,
            skip: false,
            square: 0,
            from: [0; 2],
            filter: 0,
            mode: 0,
            modes: [0; 4],
            colours: 0,
            vectors: [[Vector::default(); 4]; 2],
        };
        if self.frame.head.intra {
            self.key_block(&mut now);
        } else {
            self.other_block(&mut now)?;
        }
        let shifts = self.frame.shape.format.shifts(1);
        let colours = colour_square(size, now.square, shifts);
        let wrong = Error::Corrupt("a block of colours that is too narrow");
        let squares = [now.square, colours.ok_or(wrong)?];
        if self.frame.keep {
            let own = Block {
                x: u8::try_from(x & 7).unwrap_or(0),
                y: u8::try_from(y & 7).unwrap_or(0),
                size,
                squares,
                skip: now.skip,
                from: now.from,
                filter: now.filter,
                modes: now.modes,
                colours: now.colours,
                vectors: now.vectors,
            };
            push(&mut self.works.blocks, own)?;
        }
        if now.skip {
            self.no_numbers(spot);
        } else if !self.numbers(&now, squares)? && now.from[0] > 0 && !size.is_small() {
            // (So it is for the blocks after it, and for the filter of edges.)
            now.skip = true;
        }
        self.keep(&now);
        Ok(())
    }

    /// Remembers a block for those after it.
    #[inline(never)]
    fn keep(&mut self, now: &Now) {
        let Spot { x, y, size } = now.spot;
        let col = x.wrapping_sub(self.from);
        let (wide, high) = size.eights();
        let moves = usize::from(now.mode >= NEAREST && now.mode != NONE);
        let level = at(&self.frame.levels, now.part.into());
        let level = at(&at(&level, now.from[0].into()), moves);
        let own = Cell {
            from: now.from,
            vectors: [now.vectors[0][3], now.vectors[1][3]],
            size,
            mode: now.mode,
            square: now.square,
            skip: now.skip,
            filter: now.filter,
            level,
        };
        self.cells.fill((col, y), (wide, high), own);
        if let Some(parts) = &mut self.parts {
            parts.fill((col, y), (wide, high), now.part);
        }
        let (col, row) = (crate::size(col), crate::size(y & 7));
        let (wide, high) = (crate::size(wide), crate::size(high));
        if self.frame.head.intra {
            let [_, b, c, d] = now.modes;
            let own = self.above.modes.get_mut(col.wrapping_mul(2)..).unwrap_or_default();
            for own in own.as_chunks_mut().0.iter_mut().take(wide) {
                *own = [c, d];
            }
            let own = self.left.modes.get_mut(row.wrapping_mul(2)..).unwrap_or_default();
            for own in own.as_chunks_mut().0.iter_mut().take(high) {
                *own = [b, d];
            }
        } else {
            let [one, two] = &now.vectors;
            let own = self.above.vectors.get_mut(col..).unwrap_or_default();
            for own in own.iter_mut().take(wide) {
                *own = [[one[2], one[3]], [two[2], two[3]]];
            }
            let own = self.left.vectors.get_mut(row..).unwrap_or_default();
            for own in own.iter_mut().take(high) {
                *own = [[one[1], one[3]], [two[1], two[3]]];
            }
        }
    }

    fn segment(&self, now: &Now) -> Segment {
        self.frame.head.segments.map_or(Segment::default(), |own| at(&own, now.part.into()))
    }

    fn read_part(&mut self) -> u8 {
        let probs = self.frame.head.told.map_or([255; 7], |own| own.tree);
        tree(&mut self.bools, &SEGMENT_TREE, &probs)
    }

    /// Whether a block has no numbers (§6.4.8).
    fn read_skip(&mut self, now: &Now) -> bool {
        if self.segment(now).skip {
            return true;
        }
        let own = |own: Option<Cell>| usize::from(own.is_some_and(|own| own.skip));
        let context = own(now.above).wrapping_add(own(now.left));
        let own = self.bools.read(at(&self.frame.probs.skips, context));
        if let Some(counts) = self.counts.skips.get_mut(context) {
            count(counts, own.into());
        }
        own
    }

    /// How large the squares of a block are (§6.4.10).
    fn read_square(&mut self, now: &Now, is_said: bool) -> u8 {
        let (wide, high) = now.spot.size.fours();
        let most = u8::try_from(wide.min(high).min(3)).unwrap_or(0);
        let largest = self.frame.ways.largest;
        if !largest.said || !is_said || now.spot.size.is_small() {
            return most.min(largest.square);
        }
        let own = |own: Option<Cell>| own.map(|own| if own.skip { most } else { own.square });
        let (above, left) = (own(now.above), own(now.left));
        let sum = match (above, left) {
            (Some(above), Some(left)) => above.wrapping_add(left),
            (Some(own), None) | (None, Some(own)) => own.wrapping_mul(2),
            (None, None) => most.wrapping_mul(2),
        };
        let context = usize::from(sum > most);
        let which = usize::from(most).wrapping_sub(1);
        let probs = at(&at(&self.frame.probs.sizes, which), context);
        // (A tree for smaller blocks is the beginning of the one for larger: its last pair ends.)
        let mut own = 0u8;
        for prob in probs.iter().take(most.into()) {
            if !self.bools.read(*prob) {
                break;
            }
            own = own.saturating_add(1);
        }
        debug_assert!(usize::from(own) < SIZE_TREE.len());
        if let Some(counts) = self.counts.sizes.get_mut(which) {
            count(counts.get_mut(context).map_or(&mut [][..], |own| &mut own[..]), own.into());
        }
        own
    }

    /// A block of a frame that is made of no others (§6.4.6).
    fn key_block(&mut self, now: &mut Now) {
        if self.parts.is_some() {
            now.part = self.read_part();
        }
        now.skip = self.read_skip(now);
        now.square = self.read_square(now, true);
        let col = size(now.spot.x.wrapping_sub(self.from)).wrapping_mul(2);
        let row = size(now.spot.y & 7).wrapping_mul(2);
        let mut above = [at(&self.above.modes, col), at(&self.above.modes, col.wrapping_add(1))];
        let mut left = [at(&self.left.modes, row), at(&self.left.modes, row.wrapping_add(1))];
        let one = |bools: &mut Bools<'_>, above: u8, left: u8| {
            let probs = at(&at(&tables::KEY_MODES, above.into()), left.into());
            tree(bools, &MODE_TREE, &probs)
        };
        let (wide, high) = now.spot.size.fours();
        if now.spot.size.is_small() {
            for (row, left) in (0usize..).zip(&mut left) {
                if row == 1 && high > 0 {
                    now.modes = [now.modes[0], now.modes[1], now.modes[0], now.modes[1]];
                    break;
                }
                for (col, above) in (0usize..).zip(&mut above) {
                    if col == 0 || wide == 0 {
                        *left = one(&mut self.bools, *above, *left);
                    }
                    *above = *left;
                    if let Some(own) = now.modes.get_mut(row.wrapping_mul(2).wrapping_add(col)) {
                        *own = *left;
                    }
                }
            }
        } else {
            now.modes = [one(&mut self.bools, above[0], left[0]); 4];
        }
        now.mode = now.modes[3];
        let probs = at(&tables::KEY_COLOURS, now.mode.into());
        now.colours = tree(&mut self.bools, &MODE_TREE, &probs);
    }

    /// Which part of the frame a block is of (§6.4.12).
    fn find_part(&mut self, spot: Spot) -> u8 {
        if self.frame.head.segments.is_none() {
            return 0;
        }
        let (wide, high) = spot.size.eights();
        let old = self.frame.parts.map_or(0, |own| {
            let rows = (spot.y..spot.y.wrapping_add(high).min(own.high))
                .map(|y| own.row(spot.x, y, wide).iter().fold(7, |least: u8, own| least.min(*own)));
            rows.fold(7, u8::min)
        });
        let Some(told) = self.frame.head.told else { return old };
        if !told.over_time {
            return self.read_part();
        }
        let (col, row) = (size(spot.x.wrapping_sub(self.from)), size(spot.y & 7));
        let context = at(&self.above.same, col).wrapping_add(at(&self.left.same, row));
        let is_same = self.bools.read(at(&told.same, context.into()));
        let own = if is_same { old } else { self.read_part() };
        for (list, from, many) in
            [(&mut self.above.same[..], col, wide), (&mut self.left.same[..], row, high)]
        {
            let own = list.get_mut(from..from.wrapping_add(size(many))).unwrap_or_default();
            own.fill(is_same.into());
        }
        own
    }

    /// A block of a frame that is made of others (§6.4.11).
    fn other_block(&mut self, now: &mut Now) -> Result<(), Error> {
        now.part = self.find_part(now.spot);
        now.skip = self.read_skip(now);
        let segment = self.segment(now);
        let is_other = if let Some(from) = segment.from {
            from > 0
        } else {
            let own = |own: Option<Cell>| own.map(|own| own.from[0] == 0);
            let context = match (own(now.above), own(now.left)) {
                (Some(true), Some(true)) => 3,
                (Some(above), Some(left)) => usize::from(above || left),
                (Some(own), None) | (None, Some(own)) => usize::from(own).wrapping_mul(2),
                (None, None) => 0,
            };
            let own = self.bools.read(at(&self.frame.probs.others, context));
            if let Some(counts) = self.counts.others.get_mut(context) {
                count(counts, own.into());
            }
            own
        };
        now.square = self.read_square(now, !now.skip || !is_other);
        if is_other {
            return self.moved_block(now, segment);
        }
        let size = now.spot.size;
        let (wide, high) = size.fours();
        if size.is_small() {
            for part in 0..4usize {
                let before = if part & 1 == 1 && wide > 0 {
                    Some(part.wrapping_sub(1))
                } else if part >= 2 && high > 0 {
                    Some(part.wrapping_sub(2))
                } else {
                    None
                };
                let own = match before {
                    Some(before) => at(&now.modes, before),
                    None => self.read_mode(0),
                };
                if let Some(slot) = now.modes.get_mut(part) {
                    *slot = own;
                }
            }
        } else {
            // (`size_group_lookup`.)
            let group = wide.min(high).min(3);
            now.modes = [self.read_mode(crate::size(group)); 4];
        }
        now.mode = now.modes[3];
        let which = usize::from(now.mode);
        now.colours = tree(&mut self.bools, &MODE_TREE, &at(&self.frame.probs.colours, which));
        if let Some(counts) = self.counts.colours.get_mut(which) {
            count(counts, now.colours.into());
        }
        Ok(())
    }

    fn read_mode(&mut self, group: usize) -> u8 {
        let own = tree(&mut self.bools, &MODE_TREE, &at(&self.frame.probs.modes, group));
        if let Some(counts) = self.counts.modes.get_mut(group) {
            count(counts, own.into());
        }
        own
    }

    /// A block that is made of other frames (§6.4.16).
    fn moved_block(&mut self, now: &mut Now, segment: Segment) -> Result<(), Error> {
        now.from = self.read_from(now, segment);
        let spot = now.spot;
        let (col, row) = (size(spot.x.wrapping_sub(self.from)), size(spot.y & 7));
        let edges = [at(&self.above.vectors, col), at(&self.left.vectors, row)];
        let head = self.frame.head;
        let mut likely = [[Vector::default(); 2]; 2];
        let mut context = 0;
        let count_of = if now.from[1] > 0 { 2usize } else { 1 };
        for ((likely, from), which) in likely.iter_mut().zip(now.from).zip(0..count_of) {
            let around = self.around();
            let (own, own_context) = around.likely(spot, from, None, &edges);
            *likely = around.chosen(own, spot, head.fine);
            if which == 0 {
                context = own_context;
            }
        }
        let is_small = spot.size.is_small();
        if segment.skip {
            if is_small {
                return Err(Error::Corrupt("a small block where none may be"));
            }
            now.mode = NONE;
        } else if !is_small {
            now.mode = self.read_way(context);
        }
        now.filter = match head.filter {
            Some(own) => own,
            None => self.read_filter(now),
        };
        let best = [likely[0][0], likely[1][0]];
        if !is_small {
            for ((to, likely), best) in now.vectors.iter_mut().zip(likely).zip(best).take(count_of)
            {
                *to = [self.vector(now.mode, likely, best); 4];
            }
            return Ok(());
        }
        let (wide, high) = spot.size.fours();
        for part in 0..4usize {
            let before = if part & 1 == 1 && wide > 0 {
                part.wrapping_sub(1)
            } else if part >= 2 && high > 0 {
                part.wrapping_sub(2)
            } else {
                now.mode = self.read_way(context);
                let mut near = likely;
                if matches!(now.mode, NEAREST | NEAR) {
                    let around = self.around();
                    for ((near, from), vectors) in
                        near.iter_mut().zip(now.from).zip(now.vectors).take(count_of)
                    {
                        let own = around.likely(spot, from, Some(part), &edges).0;
                        *near = for_part(part, vectors, own);
                    }
                }
                for ((to, near), best) in now.vectors.iter_mut().zip(near).zip(best).take(count_of)
                {
                    let own = self.vector(now.mode, near, best);
                    if let Some(to) = to.get_mut(part) {
                        *to = own;
                    }
                }
                continue;
            };
            for own in &mut now.vectors {
                let same = at(&own[..], before);
                if let Some(to) = own.get_mut(part) {
                    *to = same;
                }
            }
        }
        Ok(())
    }

    fn around(&self) -> Around<'_> {
        Around {
            cells: &self.cells,
            from: self.from,
            old: self.frame.old,
            later: self.frame.head.later,
            eights: self.frame.shape.eights(),
        }
    }

    fn read_way(&mut self, context: u8) -> u8 {
        let context = usize::from(context);
        let own = tree(&mut self.bools, &WAY_TREE, &at(&self.frame.probs.ways, context));
        if let Some(counts) = self.counts.ways.get_mut(context) {
            count(counts, own.into());
        }
        own.saturating_add(NEAREST)
    }

    fn read_filter(&mut self, now: &Now) -> u8 {
        let own = |own: Option<Cell>| own.filter(|own| own.from[0] > 0).map(|own| own.filter);
        let context = match (own(now.left), own(now.above)) {
            (Some(left), Some(above)) if left != above => 3,
            (Some(own), _) | (None, Some(own)) => usize::from(own),
            (None, None) => 3,
        };
        let own = tree(&mut self.bools, &FILTER_TREE, &at(&self.frame.probs.filters, context));
        if let Some(counts) = self.counts.filters.get_mut(context) {
            count(counts, own.into());
        }
        own
    }

    /// §6.4.18.
    fn vector(&mut self, mode: u8, near: [Vector; 2], best: Vector) -> Vector {
        match mode {
            NEAREST => near[0],
            NEAR => near[1],
            NEW => {
                let fine = self.frame.head.fine && is_short(best);
                let probs = self.frame.probs;
                let joint = tree(&mut self.bools, &JOINT_TREE, &probs.joints);
                count(&mut self.counts.joints, joint.into());
                let [down, across] = &probs.vectors;
                let [down_counts, across_counts] = &mut self.counts.vectors;
                let mut own = best;
                if joint & 2 == 2 {
                    own.y = own.y.wrapping_add(read_far(&mut self.bools, down, down_counts, fine));
                }
                if joint & 1 == 1 {
                    own.x =
                        own.x.wrapping_add(read_far(&mut self.bools, across, across_counts, fine));
                }
                own
            }
            _ => Vector::default(),
        }
    }

    /// Which frames a block is made of (§6.4.17).
    fn read_from(&mut self, now: &Now, segment: Segment) -> [u8; 2] {
        if let Some(from) = segment.from {
            return [from, 0];
        }
        let around =
            Neighbours { above: now.above.map(|own| own.from), left: now.left.map(|own| own.from) };
        let (ways, probs) = (self.frame.ways, self.frame.probs);
        let together = ways.together;
        let is_two = match ways.two {
            Two::Never => false,
            Two::Always => true,
            Two::Said => {
                let context = around.two(together.always);
                let own = self.bools.read(at(&probs.pairs, context));
                if let Some(counts) = self.counts.pairs.get_mut(context) {
                    count(counts, own.into());
                }
                own
            }
        };
        if is_two {
            let context = around.which_other(together);
            let own = usize::from(self.bools.read(at(&probs.pair_which, context)));
            if let Some(counts) = self.counts.pair_which.get_mut(context) {
                count(counts, own);
            }
            let other = at(&together.others, own);
            return if together.is_second {
                [other, together.always]
            } else {
                [together.always, other]
            };
        }
        let mut one = |context: usize, bit: usize| {
            let own = self.bools.read(at(&at(&probs.which, context), bit));
            let counts = self.counts.which.get_mut(context).and_then(|own| own.get_mut(bit));
            if let Some(counts) = counts {
                count(counts, own.into());
            }
            own
        };
        if !one(around.is_last(), 0) {
            return [1, 0];
        }
        [if one(around.is_golden(), 1) { 3 } else { 2 }, 0]
    }
}

/// How far a vector is from the one that was likely, down or across (§6.4.20).
fn read_far(bools: &mut Bools<'_>, probs: &Axis, counts: &mut AxisCounts, fine: bool) -> i16 {
    let sign = bools.read(probs.sign);
    count(&mut counts.sign, sign.into());
    let class = tree(bools, &CLASS_TREE, &probs.class);
    count(&mut counts.class, class.into());
    let mut own;
    if class == 0 {
        let bit = usize::from(bools.read(probs.short_bit));
        count(&mut counts.short_bit, bit);
        let part = tree(bools, &PART_TREE, &at(&probs.short_parts, bit));
        if let Some(counts) = counts.short_parts.get_mut(bit) {
            count(counts, part.into());
        }
        // (An eighth that is not told is counted as if it were.)
        let last = !fine || bools.read(probs.short_eighth);
        count(&mut counts.short_eighth, last.into());
        own = u16::from(part).wrapping_mul(2) | u16::from(last);
        own |= if bit == 1 { 8 } else { 0 };
    } else {
        own = 0u16;
        for ((i, prob), counts) in (0..u32::from(class)).zip(&probs.bits).zip(&mut counts.bits) {
            let bit = bools.read(*prob);
            count(counts, bit.into());
            own |= u16::from(bit).wrapping_shl(i);
        }
        let part = tree(bools, &PART_TREE, &probs.parts);
        count(&mut counts.parts, part.into());
        let last = !fine || bools.read(probs.eighth);
        count(&mut counts.eighth, last.into());
        own = own.wrapping_mul(8) | u16::from(part).wrapping_mul(2) | u16::from(last);
        own = own.wrapping_add(8u16.wrapping_shl(class.into()));
    }
    let own = own.wrapping_add(1).cast_signed();
    if sign { own.wrapping_neg() } else { own }
}

/// Which frames the blocks above and at the left are made of, if they are there.
struct Neighbours {
    above: Option<[u8; 2]>,
    left: Option<[u8; 2]>,
}

/// The frames by their numbers in a block (§7.4.12).
const LAST: u8 = 1;
/// `GOLDEN_FRAME`.
const GOLDEN: u8 = 2;

impl Neighbours {
    /// Whether a block is of two frames (`comp_mode`, §9.3.2; so are all that follow).
    fn two(&self, always: u8) -> usize {
        match (self.above, self.left) {
            (Some([a, 0]), Some([b, 0])) => usize::from((a == always) != (b == always)),
            (Some([one, 0]), Some(_)) | (Some(_), Some([one, 0])) => {
                usize::from(one == always || one == 0).wrapping_add(2)
            }
            (Some(_), Some(_)) => 4,
            (Some([one, 0]), None) | (None, Some([one, 0])) => usize::from(one == always),
            (Some(_), None) | (None, Some(_)) => 3,
            (None, None) => 1,
        }
    }

    /// Which frame the other one of two is (`comp_ref`).
    fn which_other(self, own: crate::codes::Together) -> usize {
        let [first, second] = own.others;
        // The one of a block's frames that is not always there.
        let other = |from: [u8; 2]| match from {
            [one, 0] => one,
            [one, two] => {
                if own.is_second {
                    one
                } else {
                    two
                }
            }
        };
        let is_one = |from: [u8; 2]| from[1] == 0;
        match (self.above, self.left) {
            (Some([0, _]) | None, Some([0, _]) | None) => 2,
            (Some([0, _]), Some(from)) | (Some(from), Some([0, _])) => {
                usize::from(other(from) != second).wrapping_mul(2).wrapping_add(1)
            }
            (Some(above), Some(left)) => {
                let (a, b) = (other(above), other(left));
                if a == b && a == second {
                    return 0;
                }
                match (is_one(above), is_one(left)) {
                    (true, true) => {
                        if a == own.always && b == first || b == own.always && a == first {
                            4
                        } else if a == b {
                            3
                        } else {
                            1
                        }
                    }
                    (false, false) => {
                        if a == b {
                            4
                        } else {
                            2
                        }
                    }
                    (above_one, _) => {
                        let (two, one) = if above_one { (b, a) } else { (a, b) };
                        if two == second && one != second {
                            1
                        } else if one == second && two != second {
                            2
                        } else {
                            4
                        }
                    }
                }
            }
            (Some(from), None) | (None, Some(from)) => {
                usize::from(other(from) != second).wrapping_mul(if is_one(from) { 3 } else { 4 })
            }
        }
    }

    /// Whether a block is made of the last frame (`single_ref_p1`).
    fn is_last(&self) -> usize {
        let has = |from: [u8; 2]| usize::from(from.contains(&LAST));
        let one = |from: [u8; 2]| {
            if from[1] == 0 { has(from).wrapping_mul(4) } else { has(from).wrapping_add(1) }
        };
        match (self.above, self.left) {
            (Some([0, _]) | None, Some([0, _]) | None) => 2,
            (Some([0, _]) | None, Some(from)) | (Some(from), Some([0, _]) | None) => one(from),
            (Some(above), Some(left)) => match (above[1] == 0, left[1] == 0) {
                (true, true) => has(above).wrapping_add(has(left)).wrapping_mul(2),
                (false, false) => (has(above) | has(left)).wrapping_add(1),
                (above_one, _) => {
                    let (one, two) = if above_one { (above, left) } else { (left, above) };
                    if one[0] == LAST { has(two).wrapping_add(3) } else { has(two) }
                }
            },
        }
    }

    /// Whether it is made of the golden one, or of the third (`single_ref_p2`).
    fn is_golden(&self) -> usize {
        let has = |from: [u8; 2]| usize::from(from.contains(&GOLDEN));
        match (self.above, self.left) {
            (Some([0, _]) | None, Some([0, _]) | None)
            | (Some([LAST, 0]), None)
            | (None, Some([LAST, 0])) => 2,
            (Some([0, _]), Some(from)) | (Some(from), Some([0, _])) => match from {
                [LAST, 0] => 3,
                [_, 0] => has(from).wrapping_mul(4),
                _ => has(from).wrapping_mul(2).wrapping_add(1),
            },
            (Some(above), Some(left)) => match (above[1] == 0, left[1] == 0) {
                (true, true) => match (above[0], left[0]) {
                    (LAST, LAST) => 3,
                    (LAST, _) => has(left).wrapping_mul(4),
                    (_, LAST) => has(above).wrapping_mul(4),
                    _ => has(above).wrapping_add(has(left)).wrapping_mul(2),
                },
                (false, false) => {
                    if above == left {
                        has(above).wrapping_mul(3)
                    } else {
                        2
                    }
                }
                (above_one, _) => {
                    let (one, two) = if above_one { (above, left) } else { (left, above) };
                    match one[0] {
                        GOLDEN => has(two).wrapping_add(3),
                        LAST => has(two).wrapping_mul(2).wrapping_add(1),
                        _ => has(two),
                    }
                }
            },
            (Some(from), None) | (None, Some(from)) => {
                has(from).wrapping_mul(if from[1] == 0 { 4 } else { 3 })
            }
        }
    }
}

/// How a square's numbers are read.
struct Square<'a> {
    probs: &'a [[[u8; 3]; 6]; 6],
    order: &'static [Step],
    /// How coarse the first number's step is, and that of others; and by how much what they give is halved.
    steps: [u16; 2],
    halved: u32,
    depth: u8,
}

/// How often numbers are read.
struct Often<'a> {
    numbers: &'a mut [[[u32; 3]; 6]; 6],
    more: &'a mut [[[u32; 2]; 6]; 6],
}

impl Often<'_> {
    fn number(&mut self, band: usize, near: usize, own: usize) {
        if let Some(counts) = self.numbers.get_mut(band).and_then(|own| own.get_mut(near)) {
            count(counts, own);
        }
    }

    fn more(&mut self, band: usize, near: usize, own: bool) {
        if let Some(counts) = self.more.get_mut(band).and_then(|own| own.get_mut(near)) {
            count(counts, own.into());
        }
    }
}

impl Tile<'_> {
    /// A block without numbers: so it is for those after it.
    fn no_numbers(&mut self, spot: Spot) {
        let (wide, high) = spot.size.eights();
        let (col, row) = (size(spot.x.wrapping_sub(self.from)), size(spot.y & 7));
        for plane in 0..3usize {
            let (x_by, y_by) = self.frame.shape.format.shifts(plane);
            let part = |own: usize, by: u32| own.wrapping_mul(2).wrapping_shr(by);
            let above = self.above.numbers.get_mut(plane).map_or(&mut [][..], |own| &mut own[..]);
            let left = self.left.numbers.get_mut(plane).map_or(&mut [][..], |own| &mut own[..]);
            for (list, from, many, by) in [(above, col, wide, x_by), (left, row, high, y_by)] {
                let from = part(from, by);
                let to = from.wrapping_add(part(size(many), by));
                list.get_mut(from..to).unwrap_or_default().fill(0);
            }
        }
    }

    /// Reads the numbers of a block (§6.4.21), and says whether there are any.
    #[inline(never)]
    fn numbers(&mut self, now: &Now, squares: [u8; 2]) -> Result<bool, Error> {
        let Spot { x, y, size: own_size } = now.spot;
        let (wide, high) = own_size.eights();
        let shape = self.frame.shape;
        let (all_wide, all_high) = shape.eights();
        let is_other = now.from[0] > 0;
        let is_exact = self.frame.head.is_exact();
        let mut any = false;
        for plane in 0..3usize {
            let (x_by, y_by) = shape.format.shifts(plane);
            let square = if plane == 0 { squares[0] } else { squares[1] };
            let step = 1usize.wrapping_shl(square.into());
            // In fours of samples of the plane: of the block, and how many there are to the frame's edge.
            let part = |own: u32, by: u32| size(own.wrapping_mul(2).wrapping_shr(by));
            let (cols, rows) = (part(wide, x_by), part(high, y_by));
            let last_col = part(all_wide, x_by).saturating_sub(part(x, x_by));
            let last_row = part(all_high, y_by).saturating_sub(part(y, y_by));
            let (col, row) = (part(x.wrapping_sub(self.from), x_by), part(y & 7, y_by));
            let steps = at(&at(&self.frame.steps, now.part.into()), usize::from(plane > 0));
            let mut which = 0usize;
            for down in (0..rows).step_by(step) {
                for over in (0..cols).step_by(step) {
                    let number = which;
                    which = which.wrapping_add(1);
                    if down >= last_row || over >= last_col {
                        continue;
                    }
                    let mode = if own_size.is_small() { at(&now.modes, number) } else { now.mode };
                    let kind = waves(mode, plane, square, is_exact || is_other && square == 0);
                    let above_from = col.wrapping_add(over);
                    let left_from = row.wrapping_add(down);
                    let has = |list: Option<&[u8]>, from: usize| {
                        let own = list.and_then(|own| own.get(from..from.wrapping_add(step)));
                        own.unwrap_or_default().iter().any(|own| *own != 0)
                    };
                    let above = has(self.above.numbers.get(plane).map(Vec::as_slice), above_from);
                    let left = has(self.left.numbers.get(plane).map(|own| &own[..]), left_from);
                    let near = usize::from(above).wrapping_add(left.into());
                    let count = self.square(near, square, (plane > 0, is_other), kind, steps)?;
                    any |= count;
                    let rest = [last_col.wrapping_sub(over), last_row.wrapping_sub(down)];
                    let above = self.above.numbers.get_mut(plane).map(|own| &mut own[..]);
                    let left = self.left.numbers.get_mut(plane).map(|own| &mut own[..]);
                    for ((list, from), rest) in
                        [(above, above_from), (left, left_from)].into_iter().zip(rest)
                    {
                        let list = list.and_then(|own| own.get_mut(from..from.wrapping_add(step)));
                        for (own, i) in list.unwrap_or_default().iter_mut().zip(0usize..) {
                            // (What is past the frame's edge has none.)
                            *own = u8::from(count && i < rest);
                        }
                    }
                }
            }
            // (Squares that are all past the edge.)
            for (list, from, many, rest) in [
                (self.above.numbers.get_mut(plane).map(|own| &mut own[..]), col, cols, last_col),
                (self.left.numbers.get_mut(plane).map(|own| &mut own[..]), row, rows, last_row),
            ] {
                if rest < many {
                    let list = list.unwrap_or_default();
                    let own = list.get_mut(from.wrapping_add(rest)..from.wrapping_add(many));
                    own.unwrap_or_default().fill(0);
                }
            }
        }
        Ok(any)
    }

    /// Reads the numbers of a square, and says whether there are any (§6.4.24).
    #[inline(never)]
    fn square(
        &mut self,
        near: usize,
        square: u8,
        (is_colour, is_other): (bool, bool),
        kind: Waves,
        steps: [u16; 2],
    ) -> Result<bool, Error> {
        let which = usize::from(square);
        let (colour, other) = (usize::from(is_colour), usize::from(is_other));
        let probs = self.frame.probs.numbers.get(which);
        let probs = probs.and_then(|own| own.get(colour)).and_then(|own| own.get(other));
        let numbers = self.counts.numbers.get_mut(which);
        let numbers =
            numbers.and_then(|own| own.get_mut(colour)).and_then(|own| own.get_mut(other));
        let more = self.counts.more.get_mut(which);
        let more = more.and_then(|own| own.get_mut(colour)).and_then(|own| own.get_mut(other));
        let (Some(probs), Some(numbers), Some(more)) = (probs, numbers, more) else {
            return Ok(false);
        };
        let order = match (kind.across, kind.down) {
            (true, false) => 1,
            (false, true) => 2,
            _ => 0usize,
        };
        let order = match square {
            0 => STEPS_4.get(order).map(|own| &own[..]),
            1 => STEPS_8.get(order).map(|own| &own[..]),
            2 => STEPS_16.get(order).map(|own| &own[..]),
            _ => Some(&STEPS_32[..]),
        };
        let own = Square {
            probs,
            order: order.unwrap_or_default(),
            steps,
            halved: u32::from(square == 3),
            depth: self.frame.shape.format.depth,
        };
        let list = &mut self.works.numbers;
        let first = list.len();
        if list.capacity().wrapping_sub(first) < own.order.len() {
            list.try_reserve(own.order.len().max(4096)).map_err(|_e| Error::OutOfMemory)?;
        }
        let is_any =
            own.read(&mut self.bools, near, &mut Often { numbers, more }, (&mut self.sizes, list));
        if self.frame.keep {
            let count = u16::try_from(list.len().wrapping_sub(first)).unwrap_or(0);
            push(&mut self.works.counts, count)?;
        } else {
            list.truncate(first);
        }
        Ok(is_any)
    }
}

/// Which waves a square is made of, by how its block is predicted (`mode2txfm_map`, §6.4.25).
pub(crate) fn waves(mode: u8, plane: usize, square: u8, is_plain: bool) -> Waves {
    if plane > 0 || square == 3 || is_plain {
        return Waves::default();
    }
    // Along the samples that it is predicted from waves begin at nothing.
    match mode {
        1 | 5 | 8 => Waves { across: false, down: true },
        2 | 6 | 7 => Waves { across: true, down: false },
        4 | 9 => Waves { across: true, down: true },
        _ => Waves::default(),
    }
}

impl Square<'_> {
    /// `sizes` has room for how large each number is, for those next to it: whatever is there, only what was written here is looked at.
    fn read(
        &self,
        outer: &mut Bools<'_>,
        near: usize,
        often: &mut Often<'_>,
        (sizes, to): (&mut [u8; 1024], &mut Vec<Placed>),
    ) -> bool {
        // (One of its own is kept in the processor's registers.)
        let mut own = outer.clone();
        let is_any = self.read_all(&mut own, near, often, (sizes, to));
        *outer = own;
        is_any
    }

    #[inline]
    fn read_all(
        &self,
        bools: &mut Bools<'_>,
        near: usize,
        often: &mut Often<'_>,
        (sizes, to): (&mut [u8; 1024], &mut Vec<Placed>),
    ) -> bool {
        let around = |own: Step, sizes: &[u8; 1024]| {
            let [a, b] = own.near.map(|own| at(sizes, usize::from(own) & 1023));
            usize::from(a.wrapping_add(b).wrapping_add(1) / 2)
        };
        let put = |own: Step, sizes: &mut [u8; 1024], size: u8| {
            if let Some(slot) = sizes.get_mut(usize::from(own.place) & 1023) {
                *slot = size;
            }
        };
        let [first, others] = self.steps;
        let mut by = u32::from(first);
        let mut steps = self.order.iter().copied();
        let mut near = near;
        let mut now = steps.next();
        while let Some(mut step) = now {
            let mut band = usize::from(step.band);
            let mut probs = self.near(band, near);
            let is_more = bools.read(probs[0]);
            often.more(band, near, is_more);
            if !is_more {
                return step.place > 0;
            }
            while !bools.read(probs[1]) {
                often.number(band, near, 0);
                put(step, sizes, 0);
                by = others.into();
                let Some(own) = steps.next() else { return true };
                step = own;
                band = step.band.into();
                near = around(step, sizes);
                probs = self.near(band, near);
            }
            let (mut size, mut number) = (1, 1);
            if bools.read(probs[2]) {
                often.number(band, near, 2);
                (number, size) = self.large(bools, at(&LARGE, probs[2].into()));
            } else {
                often.number(band, near, 1);
            }
            put(step, sizes, size);
            let own = number.wrapping_mul(by).wrapping_shr(self.halved).cast_signed();
            by = others.into();
            let own = if bools.read(128) { own.wrapping_neg() } else { own };
            // (There is room for a whole square.)
            if to.len() < to.capacity() {
                to.push((step.place, own));
            }
            now = steps.next();
            if let Some(step) = now {
                near = around(step, sizes);
            }
        }
        true
    }

    #[inline]
    fn near(&self, band: usize, near: usize) -> [u8; 3] {
        self.probs.get(band).and_then(|own| own.get(near)).copied().unwrap_or([1; 3])
    }

    /// A number above one, and how large it is for those next to it (§6.4.26).
    fn large(&self, bools: &mut Bools<'_>, probs: [u8; 8]) -> (u32, u8) {
        let kind = tree(bools, &LARGE_TREE, &probs);
        let bits = |bools: &mut Bools<'_>, first: u32, probs: &[u8]| {
            let own = probs
                .iter()
                .fold(0u32, |own, prob| own.wrapping_shl(1) | u32::from(bools.read(*prob)));
            own.wrapping_add(first)
        };
        let number = match kind {
            0..=2 => u32::from(kind).wrapping_add(2),
            8 => {
                let (first, probs) = &LAST_KIND;
                // (14 bits, and as many more as a sample has more than 8.)
                let more = 12usize.saturating_sub(self.depth.into());
                bits(bools, *first, probs.get(more..).unwrap_or_default())
            }
            _ => {
                let own = usize::from(kind).wrapping_sub(3);
                KINDS.get(own).map_or(0, |(first, probs)| bits(bools, *first, probs))
            }
        };
        (number, at(&ENERGY, kind.into()))
    }
}

/// Where the tiles of a frame begin, in eights of samples, and the last ends (§6.4.1).
pub(crate) fn bounds(eights: u32, log2: u8) -> impl Iterator<Item = (u32, u32)> {
    let squares = eights.div_ceil(8);
    let one = move |tile: u32| {
        tile.wrapping_mul(squares).wrapping_shr(log2.into()).wrapping_mul(8).min(eights)
    };
    (0..1u32.wrapping_shl(log2.into())).map(move |own| (one(own), one(own.wrapping_add(1))))
}

/// Where the tiles of a frame are in its data, row after row; the last ones are missing if they are not there (§6.4).
pub(crate) fn tiles(data: &[u8], count: usize) -> Result<Vec<(usize, usize)>, Error> {
    let mut all: Vec<(usize, usize)> = Vec::new();
    all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    let mut rest = data;
    for number in 1..=count {
        let from = data.len().saturating_sub(rest.len());
        if number == count {
            all.push((from, data.len()));
            break;
        }
        let Some((long, after)) = rest.split_first_chunk::<4>() else { break };
        let long = size(u32::from_be_bytes(*long));
        let from = data.len().saturating_sub(after.len());
        let Some((_, after)) = after.split_at_checked(long) else {
            all.push((from, data.len()));
            break;
        };
        all.push((from, data.len().saturating_sub(after.len())));
        rest = after;
    }
    Ok(all)
}

/// Marks are of squares of 64, row after row: where that of one begins and ends.
pub(crate) fn between(own: &Column, x: u32, y: u32) -> Option<(Mark, Mark)> {
    let wide = own.to.saturating_sub(own.from).div_ceil(8);
    let at = size(y.wrapping_mul(wide).wrapping_add(x.wrapping_sub(own.from / 8)));
    let marks = &own.works.marks;
    Some((*marks.get(at)?, *marks.get(at.checked_add(1)?)?))
}
