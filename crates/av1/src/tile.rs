//! A tile's blocks, as they are stored (§5.11).
#![expect(clippy::similar_names, reason = "a place in a plane; the least and the last")]

use crate::between::{Mix, Way as Moving};
use crate::codes::Codes;
use crate::field::{Field, Vector};
use crate::frame::{Frame, Mending, SEGMENTS};
use crate::inter::Used;
use crate::make::{Hands, Maker, Piece};
use crate::obu::{Stop, stopped};
use crate::predict::Plane;
use crate::record::{Part, Record, Rest, placed};
use crate::sequence::Sequence;
use crate::symbols::Symbols;
use crate::tables::{
    AC_QLOOKUP, ADJUSTED_TX_SIZE, COEFF_BASE_CTX_OFFSET, COEFF_BASE_POS_CTX_OFFSET, DC_QLOOKUP,
    DEFAULT_SCAN_4X4, DEFAULT_SCAN_4X8, DEFAULT_SCAN_4X16, DEFAULT_SCAN_8X4, DEFAULT_SCAN_8X8,
    DEFAULT_SCAN_8X16, DEFAULT_SCAN_8X32, DEFAULT_SCAN_16X4, DEFAULT_SCAN_16X8, DEFAULT_SCAN_16X16,
    DEFAULT_SCAN_16X32, DEFAULT_SCAN_32X8, DEFAULT_SCAN_32X16, DEFAULT_SCAN_32X32,
    FILTER_INTRA_MODE_TO_INTRA_DIR, INTRA_MODE_CONTEXT, MAX_TX_DEPTH, MAX_TX_SIZE_RECT,
    MCOL_SCAN_4X4, MCOL_SCAN_4X8, MCOL_SCAN_4X16, MCOL_SCAN_8X4, MCOL_SCAN_8X8, MCOL_SCAN_8X16,
    MCOL_SCAN_16X4, MCOL_SCAN_16X8, MCOL_SCAN_16X16, MODE_TO_TXFM, MROW_SCAN_4X4, MROW_SCAN_4X8,
    MROW_SCAN_4X16, MROW_SCAN_8X4, MROW_SCAN_8X8, MROW_SCAN_8X16, MROW_SCAN_16X4, MROW_SCAN_16X8,
    MROW_SCAN_16X16, PALETTE_COLOR_CONTEXT, PARTITION_SUBSIZE, QM_OFFSET, SGR_PARAMS,
    SPLIT_TX_SIZE, SUBSAMPLED_SIZE, TX_SIZE_SQR, TX_SIZE_SQR_UP, TX_TYPE_IN_SET_INTER,
    TX_TYPE_IN_SET_INTRA, TX_TYPE_INTER_INV_SET1, TX_TYPE_INTER_INV_SET2, TX_TYPE_INTER_INV_SET3,
    TX_TYPE_INTRA_INV_SET1, TX_TYPE_INTRA_INV_SET2, WIENER_TAPS_K, WIENER_TAPS_MAX,
    WIENER_TAPS_MIN,
};
use crate::transform::COLUMN;
use crate::vectors::Moves;
use crate::{Error, many};

/// Sizes of blocks, transforms, predictions and kinds of transforms, by the numbers the specification has.
pub(crate) const BLOCK_8X8: u8 = 3;
pub(crate) const BLOCK_64X64: u8 = 12;
pub(crate) const BLOCK_128X128: u8 = 15;
const NONE: u8 = 22;
const TX_16X16: u8 = 2;
pub(crate) const TX_32X32: u8 = 3;
pub(crate) const DC_PRED: u8 = 0;
pub(crate) const V_PRED: u8 = 1;
pub(crate) const D67_PRED: u8 = 8;
pub(crate) const FROM_LIGHT: u8 = 13;
pub(crate) const IDENTITY: u8 = 9;

/// How fine each step is, for 15 levels, light and colours, made by tools/reference/av1-tables.py; after a 0, so that
/// the file is seen to be no text.
static MATRICES: &[u8] = include_bytes!("matrices.bin");

/// Of the sizes of numbers a row has room for 32, and for four more that are always 0, as there are four more rows; so
/// many are looked at from any one on. All are 0 between two transforms.
const SIZE_ROW: usize = 36;
const SIZES: usize = SIZE_ROW * SIZE_ROW;
const SIZES_AROUND: usize = 4 * SIZE_ROW + 1;

/// Columns and rows of a block, in fours of samples, as powers of two.
const BLOCK_SIDES: [(u8, u8); 22] = [
    (0, 0),
    (0, 1),
    (1, 0),
    (1, 1),
    (1, 2),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 2),
    (3, 3),
    (3, 4),
    (4, 3),
    (4, 4),
    (4, 5),
    (5, 4),
    (5, 5),
    (0, 2),
    (2, 0),
    (1, 3),
    (3, 1),
    (2, 4),
    (4, 2),
];
/// The same of a transform.
const TX_SIDES: [(u8, u8); 19] = [
    (0, 0),
    (1, 1),
    (2, 2),
    (3, 3),
    (4, 4),
    (0, 1),
    (1, 0),
    (1, 2),
    (2, 1),
    (2, 3),
    (3, 2),
    (3, 4),
    (4, 3),
    (0, 2),
    (2, 0),
    (1, 3),
    (3, 1),
    (2, 4),
    (4, 2),
];

/// One of a table, or nothing after its end.
pub(crate) fn at<T: Copy + Default>(all: &[T], which: impl Into<usize>) -> T {
    all.get(which.into()).copied().unwrap_or_default()
}

pub(crate) fn size(v: u32) -> usize {
    usize::try_from(v).unwrap_or(usize::MAX)
}

/// Fours of samples across and down.
pub(crate) fn block_fours(block: u8) -> (u32, u32) {
    let (wide, high) = at(&BLOCK_SIDES, block);
    (1u32.wrapping_shl(wide.into()), 1u32.wrapping_shl(high.into()))
}

pub(crate) fn tx_log2(tx: u8) -> (u32, u32) {
    let (wide, high) = at(&TX_SIDES, tx);
    (u32::from(wide), u32::from(high))
}

pub(crate) fn tx_fours(tx: u8) -> (u32, u32) {
    let (wide, high) = tx_log2(tx);
    (1u32.wrapping_shl(wide), 1u32.wrapping_shl(high))
}

/// What is kept of each four by four samples.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Cell {
    pub(crate) block: u8,
    pub(crate) mode: u8,
    pub(crate) mode_colour: u8,
    pub(crate) skip: bool,
    pub(crate) copied: bool,
    /// It was read already.
    pub(crate) there: bool,
    /// The kind of transform of light, in a copied block.
    pub(crate) kind: u8,
    pub(crate) segment: u8,
    /// The transform of light there, and of colours.
    pub(crate) tx: u8,
    pub(crate) tx_colour: u8,
    /// How many colours its palettes have.
    pub(crate) palettes: [u8; 2],
    /// How much the levels of the filter along edges were changed.
    pub(crate) levels: [i8; 4],
}

/// How a square of a plane is mended (§5.11.58).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Mend {
    #[default]
    None,
    /// Three numbers of a filter down, and three of one across.
    Wiener([[i8; 3]; 2]),
    Guided(u8, [i8; 2]),
}

/// All that is said of a frame block by block.
#[derive(Default)]
pub(crate) struct Map {
    /// How many fours of samples there are across and down in the frame.
    pub(crate) across: u32,
    pub(crate) down: u32,
    /// Which part of the frame is here: its first row and column, and how many columns.
    pub(crate) part: (u32, u32, u32),
    pub(crate) cells: Vec<Cell>,
    /// Where from copied blocks are, if there are any.
    vectors: Vec<(i16, i16)>,
    /// The same of blocks from other frames, if there are any.
    pub(crate) moves: Vec<Moves>,
    /// For each square of 64 which strengths the filter along lines has; none: -1.
    pub(crate) lines: Vec<i8>,
    pub(crate) lines_across: u32,
    pub(crate) mends: [Vec<Mend>; 3],
    pub(crate) mends_across: [u32; 3],
}

/// How many squares that are mended there are along a side (§5.11.57).
pub(crate) fn units(square: u32, side: u32) -> u32 {
    side.saturating_add(square / 2).checked_div(square).unwrap_or(0).max(1)
}

/// So many of one value, in the memory of others.
pub(crate) fn again<T: Clone>(mut own: Vec<T>, len: usize, one: T) -> Result<Vec<T>, Error> {
    own.clear();
    own.try_reserve_exact(len).map_err(|_e| Error::OutOfMemory)?;
    own.resize(len, one);
    Ok(own)
}

impl Map {
    pub(crate) fn new(
        frame: &Frame,
        sequence: &Sequence,
        gone: Option<Self>,
    ) -> Result<Self, Error> {
        let last = |all: &[u32]| all.last().copied().unwrap_or(0);
        Self::of(frame, sequence, (0, last(&frame.rows)), (0, last(&frame.columns)), gone)
    }

    /// Of a part of the frame: from a row and a column, which are where a tile begins, up to others.
    pub(crate) fn of(
        frame: &Frame,
        sequence: &Sequence,
        (top, bottom): (u32, u32),
        (left, right): (u32, u32),
        gone: Option<Self>,
    ) -> Result<Self, Error> {
        let across = frame.columns.last().copied().unwrap_or(0);
        let down = frame.rows.last().copied().unwrap_or(0);
        let wide = right.saturating_sub(left);
        let high = bottom.saturating_sub(top);
        let count = size(wide.saturating_mul(high));
        let lines_across = wide.div_ceil(16);
        let gone = gone.unwrap_or_default();
        let (mut mends, mut mends_across) = (gone.mends, [0; 3]);
        for (plane, (own, count)) in (0..3).zip(mends.iter_mut().zip(&mut mends_across)) {
            if at_mending(frame, plane) == Mending::None {
                own.clear();
                continue;
            }
            let square = 1u32.wrapping_shl(at(&frame.mending_size, plane));
            let (x, y) = if plane > 0 { sequence.format.halved } else { (false, false) };
            let half =
                |v: u32, halved: bool| v.wrapping_add(halved.into()).wrapping_shr(halved.into());
            *count = units(square, half(frame.full_width, x));
            let rows = units(square, half(frame.size.1, y));
            *own = again(std::mem::take(own), size(count.saturating_mul(rows)), Mend::None)?;
        }
        Ok(Self {
            across,
            down,
            part: (top, left, wide),
            cells: again(gone.cells, count, Cell::default())?,
            vectors: again(gone.vectors, if frame.copies { count } else { 0 }, (0, 0))?,
            moves: again(
                gone.moves,
                if frame.uses.is_some() { count } else { 0 },
                Moves::default(),
            )?,
            lines: again(gone.lines, size(lines_across.saturating_mul(high.div_ceil(16))), -1)?,
            lines_across,
            mends,
            mends_across,
        })
    }

    /// How many rows are here.
    pub(crate) fn high(&self) -> u32 {
        let count = u32::try_from(self.cells.len()).unwrap_or(0);
        count.checked_div(self.part.2).unwrap_or(0)
    }

    /// Takes what is said of a part of the frame.
    pub(crate) fn take(&mut self, part: &Self) {
        let (top, left, wide) = part.part;
        let from = self.place(top, left);
        let across = (size(self.part.2), size(wide));
        put((&mut self.cells, from), &part.cells, across);
        put((&mut self.vectors, from), &part.vectors, across);
        put((&mut self.moves, from), &part.moves, across);
        let from = size((top / 16).saturating_mul(self.lines_across).saturating_add(left / 16));
        let across = (size(self.lines_across), size(part.lines_across));
        put((&mut self.lines, from), &part.lines, across);
        // (Of these a part has all there are, and those of other tiles are as nothing.)
        for (to, from) in self.mends.iter_mut().flatten().zip(part.mends.iter().flatten()) {
            if *from != Mend::None {
                *to = *from;
            }
        }
    }

    /// Where a cell is, by its place in the frame.
    pub(crate) fn place(&self, row: u32, col: u32) -> usize {
        let (top, left, wide) = self.part;
        size(row.wrapping_sub(top).saturating_mul(wide).saturating_add(col.wrapping_sub(left)))
    }

    pub(crate) fn cell(&self, row: u32, col: u32) -> Cell {
        at(&self.cells, self.place(row, col))
    }

    pub(crate) fn moves(&self, row: u32, col: u32) -> Moves {
        at(&self.moves, self.place(row, col))
    }

    pub(crate) fn vector(&self, row: u32, col: u32) -> (i32, i32) {
        let own: (i16, i16) = at(&self.vectors, self.place(row, col));
        (own.0.into(), own.1.into())
    }

    /// Changes all cells of a block that are in the frame.
    fn each(&mut self, (row, col): (u32, u32), (wide, high): (u32, u32), act: impl Fn(&mut Cell)) {
        let wide = size(wide.min(self.across.saturating_sub(col)));
        for y in row..row.saturating_add(high).min(self.down) {
            let from = self.place(y, col);
            let cells = self.cells.get_mut(from..from.saturating_add(wide)).unwrap_or_default();
            cells.iter_mut().for_each(&act);
        }
    }
}

/// Puts rows of one length in rows of another, from a place on.
pub(crate) fn put<T: Copy>(
    (to, place): (&mut [T], usize),
    from: &[T],
    (across, wide): (usize, usize),
) {
    let rows = to.get_mut(place..).unwrap_or_default().chunks_mut(across.max(1));
    for (row, own) in rows.zip(from.chunks_exact(wide.max(1))) {
        row.iter_mut().zip(own).for_each(|(slot, v)| *slot = *v);
    }
}

/// Where a tile begins and ends: rows, and columns.
pub(crate) fn place_of(frame: &Frame, number: usize) -> ((u32, u32), (u32, u32)) {
    let across = frame.columns.len().saturating_sub(1).max(1);
    let (col, row) =
        (number.checked_rem(across).unwrap_or(0), number.checked_div(across).unwrap_or(0));
    let two = |all: &[u32], which: usize| (at(all, which), at(all, which.saturating_add(1)));
    (two(&frame.rows, row), two(&frame.columns, col))
}

fn at_mending(frame: &Frame, plane: usize) -> Mending {
    frame.mending.get(plane).copied().unwrap_or_default()
}

/// A block, while it is read.
#[derive(Debug, Clone, Default)]
#[expect(
    clippy::struct_excessive_bools,
    clippy::struct_field_names,
    reason = "what is said of a block, and its size"
)]
pub(crate) struct Block {
    pub(crate) row: u32,
    pub(crate) col: u32,
    pub(crate) block: u8,
    pub(crate) wide: u32,
    pub(crate) high: u32,
    /// It has colours, and not only light.
    pub(crate) coloured: bool,
    /// Whether there is any of the tile above and before it; and the same for colours.
    pub(crate) up: bool,
    pub(crate) left: bool,
    pub(crate) up_colour: bool,
    pub(crate) left_colour: bool,
    pub(crate) skip: bool,
    /// It is copied from the frame itself, from so far down and across.
    pub(crate) copied: bool,
    pub(crate) vector: (i32, i32),
    pub(crate) segment: u8,
    pub(crate) exact: bool,
    pub(crate) mode: u8,
    pub(crate) mode_colour: u8,
    pub(crate) angle: i8,
    pub(crate) angle_colour: i8,
    pub(crate) from_light: [i8; 2],
    pub(crate) palettes: [u8; 2],
    pub(crate) colours: [[u16; 8]; 3],
    pub(crate) filter: Option<u8>,
    pub(crate) tx: u8,
    /// From which frames it is, as [`Moves`] has them, and how far.
    pub(crate) from: [i8; 2],
    pub(crate) vectors: [Vector; 2],
    pub(crate) filters: [u8; 2],
    pub(crate) simple: bool,
    pub(crate) masked: bool,
    pub(crate) plain: bool,
    pub(crate) mix: Mix,
    pub(crate) way: Moving,
    /// It is mixed with what is predicted from the frame itself, so.
    pub(crate) with_intra: Option<u8>,
}

/// What a frame has of those before it.
pub(crate) struct Past<'t> {
    pub(crate) codes: &'t Codes,
    pub(crate) field: &'t Field,
    /// How many frames each it uses is before it, or less than 0 if it is after.
    pub(crate) frames: [i32; 8],
    /// Those that are of another size.
    pub(crate) scaled: [bool; 8],
    /// Of which part each four samples were.
    pub(crate) segments: &'t [u8],
    /// The frames themselves.
    pub(crate) used: [Option<Used<'t>>; 8],
    /// Says that the frame is wanted no more.
    pub(crate) stop: Stop<'t>,
}

/// Of a transform above or before: how much was in it, and the sign of its first number.
#[derive(Debug, Clone, Copy, Default)]
struct Trace {
    much: u8,
    sign: u8,
}

/// Of a transform that breaks off: nothing is made of it.
const NO_NUMBERS: (Trace, (u8, u8), u16) = (Trace { much: 0, sign: 0 }, (0, 0), 0);

pub(crate) struct Tile<'t> {
    pub(crate) frame: &'t Frame,
    pub(crate) sequence: &'t Sequence,
    pub(crate) map: &'t mut Map,
    pub(crate) planes: &'t mut [Plane; 3],
    pub(crate) symbols: Symbols<'t>,
    pub(crate) codes: Codes,
    /// Where it begins and ends.
    pub(crate) rows: (u32, u32),
    pub(crate) cols: (u32, u32),
    above: [Vec<Trace>; 3],
    before: [[Trace; 32]; 3],
    /// The palettes above and before, for each four samples.
    palettes_above: Vec<[[u16; 8]; 2]>,
    palettes_before: [[[u16; 8]; 2]; 32],
    pub(crate) step: u8,
    changes: bool,
    levels: [i8; 4],
    wiener: [[[i8; 3]; 2]; 3],
    guided: [[i8; 2]; 3],
    /// For each pixel of a block which colour of its palette it has: of light, and of colours.
    pub(crate) indices: [Vec<u8>; 2],
    /// How large each of a transform's numbers is, without its sign, as others are told by it, with some room.
    sizes: Vec<u8>,
    /// Those that are not 0, the last first: where each is, and how large, as far as that is told at first.
    some: Vec<(u16, u8)>,
    /// Which fours of samples of a square of 128 and around it are there, a bit for each, the row and the column before
    /// the first being there too.
    done: [[u64; 34]; 3],
    pub(crate) broken: bool,
    pub(crate) past: &'t Past<'t>,
    /// Makes the samples of what is read.
    maker: Option<Maker<'t>>,
    /// The next row that is read.
    row: u32,
    /// What was read and is still to be made: a block, which is made at once. Or else, if there is a number of bytes that this may still
    /// have, nothing is made here: then it is a row of squares, and those before it are in `records`.
    record: Record,
    pub(crate) records: Vec<Record>,
    /// Memory for more of them.
    pub(crate) spare: Vec<Record>,
    most: Option<usize>,
    /// There was no memory for that, or it would be more than it may.
    pub(crate) is_short: bool,
    /// Whether parts were as before, above and before.
    pub(crate) kept: AsBefore,
}

/// Whether the segments of parts were said to be as before: of those above, by column of the tile, and of those before, by row
/// of the square of 128.
#[derive(Debug)]
pub(crate) struct AsBefore {
    above: Vec<bool>,
    before: [bool; 32],
}

impl AsBefore {
    fn new(wide: usize) -> Result<Self, Error> {
        Ok(Self { above: many(wide, false)?, before: [false; 32] })
    }

    /// Of the one above and the one before how many were.
    pub(crate) fn near(&self, (row, col): (u32, u32)) -> usize {
        usize::from(at::<bool>(&self.above, size(col)))
            .wrapping_add(at::<bool>(&self.before, size(row & 31)).into())
    }

    pub(crate) fn mark(&mut self, (row, col): (u32, u32), (high, wide): (u32, u32), kept: bool) {
        let above = self.above.get_mut(size(col)..).unwrap_or_default();
        above.iter_mut().take(size(wide)).for_each(|slot| *slot = kept);
        let before = self.before.get_mut(size(row & 31)..).unwrap_or_default();
        before.iter_mut().take(size(high)).for_each(|slot| *slot = kept);
    }
}

/// Puts a few things in order; of two that are the same the first stays first.
pub(crate) fn sort<T>(all: &mut [T], is_before: impl Fn(&T, &T) -> bool) {
    for end in 1..all.len() {
        for i in (1..=end).rev() {
            match all.get_mut(i.wrapping_sub(1)..i.wrapping_add(1)) {
                Some([a, b]) if is_before(b, a) => std::mem::swap(a, b),
                _ => break,
            }
        }
    }
}

/// How fine the steps of a transform's numbers are.
#[derive(Clone, Copy)]
struct Steps {
    first: u32,
    others: u32,
    /// How much finer or not each is, of 32.
    matrix: Option<&'static [u8]>,
    /// Bits that are cut off.
    shift: u32,
    /// The least a number may be, without its sign, and one more than the most.
    most: i32,
}

impl Steps {
    /// The number at a place, from how many steps it is, and whether it is less than nothing.
    fn number(self, much: u32, less: bool, place: usize) -> i32 {
        let mut step = if place == 0 { self.first } else { self.others };
        if let Some(matrix) = self.matrix {
            let own: u8 = at(matrix, place);
            step = step.wrapping_mul(own.into()).wrapping_add(16).wrapping_shr(5);
        }
        // (Only the lowest 24 bits count, so it does not matter that it goes round.)
        let v = (much.wrapping_mul(step) & 0xFF_FFFF).wrapping_shr(self.shift).cast_signed();
        if less {
            v.wrapping_neg().max(self.most.wrapping_neg())
        } else {
            v.min(self.most.wrapping_sub(1))
        }
    }
}

/// What a tile has of its own while it is read: so that it can be left, and gone on with later. (As the fields of [`Tile`].)
pub(crate) struct Own {
    symbols: Symbols<'static>,
    codes: Codes,
    rows: (u32, u32),
    cols: (u32, u32),
    above: [Vec<Trace>; 3],
    before: [[Trace; 32]; 3],
    palettes_above: Vec<[[u16; 8]; 2]>,
    palettes_before: [[[u16; 8]; 2]; 32],
    step: u8,
    levels: [i8; 4],
    wiener: [[[i8; 3]; 2]; 3],
    guided: [[i8; 2]; 3],
    indices: [Vec<u8>; 2],
    sizes: Vec<u8>,
    some: Vec<(u16, u8)>,
    row: u32,
    records: Vec<Record>,
    spare: Vec<Record>,
    most: Option<usize>,
    kept: AsBefore,
}

impl Own {
    pub(crate) fn new(
        frame: &Frame,
        (data, number): (&[u8], usize),
        codes: Codes,
        spare: Vec<Record>,
    ) -> Result<Self, Error> {
        /// The most bytes of records for each four by four samples: four times as many as a frame of 4:2:0 has. Films have far less.
        const MOST: usize = 192;
        let (rows, cols) = place_of(frame, number);
        let (across, down) =
            (size(cols.1.saturating_sub(cols.0)), size(rows.1.saturating_sub(rows.0)));
        let wide = across.saturating_add(32);
        let above = [
            many(wide, Trace::default())?,
            many(wide, Trace::default())?,
            many(wide, Trace::default())?,
        ];
        Ok(Self {
            symbols: Symbols::new(data, frame.still_codes).left(),
            codes,
            rows,
            cols,
            above,
            before: [[Trace::default(); 32]; 3],
            palettes_above: many(if frame.screen { wide } else { 0 }, [[0; 8]; 2])?,
            palettes_before: [[[0; 8]; 2]; 32],
            step: frame.step,
            levels: [0; 4],
            wiener: [[[3, -7, 15]; 2]; 3],
            guided: [[-32, 31]; 3],
            indices: [many(64 * 64, 0)?, many(64 * 64, 0)?],
            sizes: many(SIZES, 0)?,
            some: many(COLUMN * COLUMN + 1, (0, 0))?,
            row: rows.0,
            records: Vec::new(),
            spare,
            most: Some(across.saturating_mul(down).saturating_mul(MOST)),
            kept: AsBefore::new(if frame.segments_as_before { wide } else { 0 })?,
        })
    }
}

impl<'t> Tile<'t> {
    /// Each block is made as it is read.
    pub(crate) fn new(
        (frame, sequence): (&'t Frame, &'t Sequence),
        (map, planes): (&'t mut Map, &'t mut [Plane; 3]),
        (data, number): (&'t [u8], usize),
        past: &'t Past<'t>,
    ) -> Result<Self, Error> {
        let own = Own::new(frame, (data, number), past.codes.clone(), Vec::new())?;
        let mut tile = Self::on((frame, sequence), (map, planes), data, past, own);
        tile.maker = Some(Maker::new((frame, sequence), past, Hands::default())?);
        tile.most = None;
        Ok(tile)
    }

    /// Only reads, and makes nothing: what was read is then in `records`. It goes on where it was left.
    pub(crate) fn on(
        (frame, sequence): (&'t Frame, &'t Sequence),
        (map, planes): (&'t mut Map, &'t mut [Plane; 3]),
        data: &'t [u8],
        past: &'t Past<'t>,
        own: Own,
    ) -> Self {
        Self {
            frame,
            sequence,
            map,
            planes,
            symbols: own.symbols.on(data),
            codes: own.codes,
            rows: own.rows,
            cols: own.cols,
            above: own.above,
            before: own.before,
            palettes_above: own.palettes_above,
            palettes_before: own.palettes_before,
            step: own.step,
            changes: false,
            levels: own.levels,
            wiener: own.wiener,
            guided: own.guided,
            indices: own.indices,
            sizes: own.sizes,
            some: own.some,
            done: [[0; 34]; 3],
            broken: false,
            past,
            maker: None,
            row: own.row,
            record: Record::default(),
            records: own.records,
            spare: own.spare,
            most: own.most,
            is_short: false,
            kept: own.kept,
        }
    }

    /// Leaves it after a row of squares.
    pub(crate) fn left(self) -> Own {
        Own {
            symbols: self.symbols.left(),
            codes: self.codes,
            rows: self.rows,
            cols: self.cols,
            above: self.above,
            before: self.before,
            palettes_above: self.palettes_above,
            palettes_before: self.palettes_before,
            step: self.step,
            levels: self.levels,
            wiener: self.wiener,
            guided: self.guided,
            indices: self.indices,
            sizes: self.sizes,
            some: self.some,
            row: self.row,
            records: self.records,
            spare: self.spare,
            most: self.most,
            kept: self.kept,
        }
    }

    fn count(&self) -> usize {
        if self.sequence.format.grey { 1 } else { 3 }
    }

    /// Whether a plane has half the columns, and half the rows, as numbers to shift by.
    pub(crate) fn halved(&self, plane: usize) -> (u32, u32) {
        self.sequence.halved(plane)
    }

    /// `decode_tile` (§5.11.2); whether all of it was there. What was not is as it was before.
    pub(crate) fn decode(&mut self) -> bool {
        let stop = self.past.stop;
        self.read(&|| stopped(stop)).unwrap_or(false)
    }

    /// The same, a row of squares after the other until `is_over`: then there is nothing said yet.
    pub(crate) fn read(&mut self, is_over: &dyn Fn() -> bool) -> Option<bool> {
        let block = if self.sequence.large { BLOCK_128X128 } else { BLOCK_64X64 };
        let side = block_fours(block).0;
        while self.row < self.rows.1 {
            if is_over() {
                return None;
            }
            if !self.read_row(self.row, block) {
                return Some(false);
            }
            self.row = self.row.saturating_add(side);
        }
        Some(self.symbols.ended())
    }

    /// Whether there may be more.
    fn read_row(&mut self, row: u32, block: u8) -> bool {
        let side = size(block_fours(block).0);
        self.before = [[Trace::default(); 32]; 3];
        self.kept.before = [false; 32];
        if self.most.is_some() {
            self.record = self.spare.pop().unwrap_or_default();
            self.record.clear();
        }
        for col in (self.cols.0..self.cols.1).step_by(side) {
            self.changes = self.frame.step_changes.is_some();
            self.begin(row, col, side);
            self.mends(row, col, block);
            self.split(row, col, block);
            if self.most.is_some() {
                self.record.end_square();
            }
            if self.broken || self.symbols.is_over() {
                self.end_row();
                return false;
            }
        }
        self.end_row()
    }

    /// Keeps what was read of a row of squares, if there is room.
    fn end_row(&mut self) -> bool {
        let own = std::mem::take(&mut self.record);
        self.is_short |= own.is_short;
        if let Some(most) = &mut self.most {
            self.is_short |= own.bytes() > *most || self.records.try_reserve(1).is_err();
            *most = most.saturating_sub(own.bytes());
            if !self.is_short {
                self.records.push(own);
            }
        }
        !self.is_short
    }

    /// `clear_block_decoded_flags` (§5.11.3).
    fn begin(&mut self, row: u32, col: u32, side: usize) {
        for plane in 0..self.count() {
            let (x, y) = self.halved(plane);
            let left = |end: u32, from: u32, shift: u32| {
                size(end.saturating_sub(from).wrapping_shr(shift))
            };
            let (wide, high) = (left(self.cols.1, col, x), left(self.rows.1, row, y));
            let (across, down) = (side.wrapping_shr(x), side.wrapping_shr(y));
            let Some(done) = self.done.get_mut(plane) else { continue };
            // Bit 0 is the column before the first.
            let count = wide.min(across.wrapping_add(1)).wrapping_add(1);
            let above = 1u64.wrapping_shl(u32::try_from(count).unwrap_or(0)).wrapping_sub(1);
            for (i, slot) in done.iter_mut().enumerate() {
                *slot = match i {
                    0 => above,
                    _ => u64::from(i.wrapping_sub(1) < high && i.wrapping_sub(1) != down),
                };
            }
        }
    }

    /// Whether what is at a place of a square of 128 is there; both begin with -1.
    fn is_done(&self, plane: usize, row: u32, col: u32) -> bool {
        let line = self.done.get(plane).and_then(|own| own.get(size(row))).copied().unwrap_or(0);
        line.wrapping_shr(col) & 1 == 1
    }

    /// `decode_partition` (§5.11.4).
    fn split(&mut self, row: u32, col: u32, block: u8) {
        if row >= self.map.down || col >= self.map.across || self.broken {
            return;
        }
        let half = block_fours(block).0 / 2;
        let quarter = half / 2;
        let (rows, cols) =
            (row.wrapping_add(half) < self.map.down, col.wrapping_add(half) < self.map.across);
        let way = if block < BLOCK_8X8 { 0 } else { self.split_way(row, col, block, (rows, cols)) };
        let own = at(at_row(&PARTITION_SUBSIZE, way), block);
        let small = at(at_row(&PARTITION_SUBSIZE, 3u8), block);
        let (below, after) = (row.wrapping_add(half), col.wrapping_add(half));
        match way {
            0 => self.block(row, col, own),
            1 => {
                self.block(row, col, own);
                if rows {
                    self.block(below, col, own);
                }
            }
            2 => {
                self.block(row, col, own);
                if cols {
                    self.block(row, after, own);
                }
            }
            3 => {
                self.split(row, col, own);
                self.split(row, after, own);
                self.split(below, col, own);
                self.split(below, after, own);
            }
            4 => {
                self.block(row, col, small);
                self.block(row, after, small);
                self.block(below, col, own);
            }
            5 => {
                self.block(row, col, own);
                self.block(below, col, small);
                self.block(below, after, small);
            }
            6 => {
                self.block(row, col, small);
                self.block(below, col, small);
                self.block(row, after, own);
            }
            7 => {
                self.block(row, col, own);
                self.block(row, after, small);
                self.block(below, after, small);
            }
            _ => {
                for i in 0..4 {
                    let more = quarter.wrapping_mul(i);
                    let (y, x) = if way == 8 {
                        (row.wrapping_add(more), col)
                    } else {
                        (row, col.wrapping_add(more))
                    };
                    if y < self.map.down && x < self.map.across {
                        self.block(y, x, own);
                    }
                }
            }
        }
    }

    /// How a square is split; at the frame's edges some of it is known.
    fn split_way(&mut self, row: u32, col: u32, block: u8, (rows, cols): (bool, bool)) -> u8 {
        if !rows && !cols {
            return 3;
        }
        let sides = |cell: Cell| at(&BLOCK_SIDES, cell.block);
        let (side, _) = at(&BLOCK_SIDES, block);
        let above = row > self.rows.0 && sides(self.map.cell(row.wrapping_sub(1), col)).0 < side;
        let left = col > self.cols.0 && sides(self.map.cell(row, col.wrapping_sub(1))).1 < side;
        let which = usize::from(left).wrapping_mul(2).wrapping_add(above.into());
        let codes = &mut self.codes;
        let code: Option<&mut [u16]> = match side {
            1 => codes.split8.get_mut(which).map(|own| &mut own[..]),
            2 => codes.split16.get_mut(which).map(|own| &mut own[..]),
            3 => codes.split32.get_mut(which).map(|own| &mut own[..]),
            4 => codes.split64.get_mut(which).map(|own| &mut own[..]),
            _ => codes.split128.get_mut(which).map(|own| &mut own[..]),
        };
        let code = code.unwrap_or_default();
        if rows && cols {
            return self.symbols.read_some(code);
        }
        // All ways that split it along the edge there is, together.
        let alone = |which: usize| {
            let before = which.checked_sub(1).map_or(0, |before| at(code, before));
            at(code, which).wrapping_sub(before)
        };
        let ways: [usize; 6] = if cols { [2, 3, 4, 6, 7, 9] } else { [1, 3, 4, 5, 6, 8] };
        // (Of 128 there are eight ways. Of 8, of which there are four, none goes past an edge: frames end with one.)
        let count = if side == 5 { 8 } else { 10 };
        let sum = ways
            .iter()
            .filter(|&&way| way < count)
            .fold(0u16, |sum, &way| sum.wrapping_add(alone(way)));
        let whole = self.symbols.either(32_768u16.wrapping_sub(sum));
        if whole {
            3
        } else if cols {
            1
        } else {
            2
        }
    }

    /// `decode_block` (§5.11.5).
    fn block(&mut self, row: u32, col: u32, block: u8) {
        if block >= NONE {
            self.broken = true;
        }
        if self.broken {
            return;
        }
        let (wide, high) = block_fours(block);
        let (x, y) = self.halved(1);
        let up = row > self.rows.0;
        let left = col > self.cols.0;
        let lone = |side: u32, halved: u32, place: u32| side == 1 && halved == 1 && place & 1 == 0;
        let coloured = self.count() > 1 && !lone(high, y, row) && !lone(wide, x, col);
        let inside = |place: u32, first: u32, side: u32, halved: u32| {
            let far = if side == 1 && halved == 1 { 2 } else { 1 };
            place >= first.wrapping_add(far)
        };
        let mut own = Block {
            row,
            col,
            block,
            wide,
            high,
            coloured,
            up,
            left,
            up_colour: coloured && inside(row, self.rows.0, high, y),
            left_colour: coloured && inside(col, self.cols.0, wide, x),
            from: [0, -1],
            plain: true,
            ..Block::default()
        };
        self.modes(&mut own);
        self.palette_indices(&own);
        self.transform_size(&mut own);
        if own.skip {
            self.forget(&own);
        }
        let (mode, colour) = (own.mode, own.coloured.then_some(own.mode_colour));
        self.map.each((row, col), (wide, high), |cell| {
            cell.mode = mode;
            cell.mode_colour = colour.unwrap_or(cell.mode_colour);
        });
        if !self.map.moves.is_empty() {
            let short = |v: i32| i16::try_from(v).unwrap_or(0);
            let moves = Moves {
                from: own.from,
                vectors: own.vectors.map(|own| (short(own.0), short(own.1))),
                filters: own.filters,
                simple: own.simple,
                masked: own.masked,
                plain: own.plain,
            };
            let across = self.map.across;
            let wide = size(wide.min(across.saturating_sub(col)));
            for row in row..row.saturating_add(high).min(self.map.down) {
                let from = self.map.place(row, col);
                let to = from.saturating_add(wide);
                self.map.moves.get_mut(from..to).unwrap_or_default().fill(moves);
            }
        }
        if self.broken {
            return;
        }
        self.residual(&own);
        let levels = self.levels;
        let last = &own;
        self.map.each((row, col), (wide, high), |cell| {
            cell.block = last.block;
            cell.skip = last.skip;
            cell.copied = last.copied;
            cell.there = true;
            cell.segment = last.segment;
            cell.palettes = last.palettes;
            cell.levels = levels;
        });
        self.record.block(own);
        if let Some(maker) = &mut self.maker {
            maker.make((self.map, self.planes), self.record.whole());
            self.record.clear();
        }
        self.broken |= self.record.is_short;
    }

    pub(crate) fn cell_above(&self, own: &Block) -> Option<Cell> {
        own.up.then(|| self.map.cell(own.row.wrapping_sub(1), own.col))
    }

    pub(crate) fn cell_before(&self, own: &Block) -> Option<Cell> {
        own.left.then(|| self.map.cell(own.row, own.col.wrapping_sub(1)))
    }

    /// `intra_frame_mode_info` (§5.11.7).
    fn modes(&mut self, own: &mut Block) {
        let (above, before) = (self.cell_above(own), self.cell_before(own));
        if self.frame.uses.is_some() {
            return self.modes_between(own, (above, before));
        }
        if self.frame.segment_first {
            self.segment(own);
        }
        own.skip = self.is_skipped(own, (above, before));
        if !self.frame.segment_first {
            self.segment(own);
        }
        self.read_steps(own);
        if self.frame.copies && self.symbols.yes(&mut self.codes.copied) {
            own.copied = true;
            if !self.vector(own) {
                self.broken = true;
            }
            let v = (
                i16::try_from(own.vector.0).unwrap_or(0),
                i16::try_from(own.vector.1).unwrap_or(0),
            );
            let map = &mut *self.map;
            let wide = size(own.wide.min(map.across.saturating_sub(own.col)));
            for row in own.row..own.row.saturating_add(own.high).min(map.down) {
                let from = map.place(row, own.col);
                map.vectors.get_mut(from..from.saturating_add(wide)).unwrap_or_default().fill(v);
            }
            return;
        }
        let context = |cell: Option<Cell>| {
            usize::from(at(&INTRA_MODE_CONTEXT, cell.map_or(DC_PRED, |cell| cell.mode)))
        };
        let code =
            self.codes.y_mode.get_mut(context(above)).and_then(|own| own.get_mut(context(before)));
        own.mode = code.map_or(0, |code| self.symbols.read(code));
        self.intra_modes(own, (above, before));
    }

    /// Whether nothing is left after prediction.
    pub(crate) fn is_skipped(
        &mut self,
        own: &Block,
        (above, before): (Option<Cell>, Option<Cell>),
    ) -> bool {
        let segments = self.frame.segments.as_ref();
        // (Where any segment says so, which one it is was read before.)
        let skipped = segments
            .and_then(|all| all.get(usize::from(own.segment)))
            .is_some_and(|own| own[6].is_some());
        if skipped {
            return true;
        }
        let yes = |cell: Option<Cell>| usize::from(cell.is_some_and(|cell| cell.skip));
        let which = yes(above).wrapping_add(yes(before));
        self.codes.skip.get_mut(which).is_some_and(|code| self.symbols.yes(code))
    }

    /// How fine its steps are, and how strong the filters.
    pub(crate) fn read_steps(&mut self, own: &mut Block) {
        own.exact = at(&self.frame.exact, own.segment);
        self.read_lines(own);
        self.read_changes(own);
        self.changes = false;
    }

    /// `intra_block_mode_info` (§5.11.22), after the first.
    pub(crate) fn intra_modes(
        &mut self,
        own: &mut Block,
        (above, before): (Option<Cell>, Option<Cell>),
    ) {
        own.angle = self.angle(own.block, own.mode);
        if own.coloured {
            self.colour_mode(own);
        }
        let (wide, high) = (own.wide, own.high);
        if own.block >= BLOCK_8X8 && wide <= 16 && high <= 16 && self.frame.screen {
            self.palettes(own, (above, before));
        }
        if self.sequence.filter_intra
            && own.mode == DC_PRED
            && own.palettes[0] == 0
            && wide.max(high) <= 8
            && self
                .codes
                .filtered
                .get_mut(usize::from(own.block))
                .is_some_and(|code| self.symbols.yes(code))
        {
            own.filter = Some(self.symbols.read(&mut self.codes.filter_mode));
        }
    }

    fn colour_mode(&mut self, own: &mut Block) {
        let (x, y) = self.sequence.format.halved;
        let small = at(at_row(at_row(&SUBSAMPLED_SIZE, own.block), u8::from(x)), u8::from(y));
        let allowed = if own.exact { small == 0 } else { own.wide.max(own.high) <= 8 };
        let mode = usize::from(own.mode);
        own.mode_colour = if allowed {
            self.codes.uv_mode.get_mut(mode).map_or(0, |code| self.symbols.read(code))
        } else {
            self.codes.uv_mode_plain.get_mut(mode).map_or(0, |code| self.symbols.read(code))
        };
        if own.mode_colour == FROM_LIGHT {
            // Signs of both: none, less, more.
            let signs = self.symbols.read(&mut self.codes.cfl_sign).wrapping_add(1);
            let (first, second) = (signs / 3, signs % 3);
            for (slot, (sign, other)) in
                own.from_light.iter_mut().zip([(first, second), (second, first)])
            {
                if sign == 0 {
                    continue;
                }
                let which = usize::from(sign.wrapping_sub(1).wrapping_mul(3).wrapping_add(other));
                let much =
                    self.codes.cfl_alpha.get_mut(which).map_or(0, |code| self.symbols.read(code));
                let much = much.wrapping_add(1).cast_signed();
                *slot = if sign == 1 { much.wrapping_neg() } else { much };
            }
        }
        own.angle_colour = self.angle(own.block, own.mode_colour);
    }

    fn angle(&mut self, block: u8, mode: u8) -> i8 {
        if block < BLOCK_8X8 || !(V_PRED..=D67_PRED).contains(&mode) {
            return 0;
        }
        let code = self.codes.angle.get_mut(usize::from(mode.wrapping_sub(V_PRED)));
        code.map_or(0, |code| self.symbols.read(code)).cast_signed().wrapping_sub(3)
    }

    /// `intra_segment_id` (§5.11.8, §5.11.9).
    pub(crate) fn segment(&mut self, own: &mut Block) {
        if self.frame.segments.is_none() {
            return;
        }
        let above = self.cell_above(own).map(|cell| cell.segment);
        let before = self.cell_before(own).map(|cell| cell.segment);
        let both = (own.up && own.left)
            .then(|| self.map.cell(own.row.wrapping_sub(1), own.col.wrapping_sub(1)).segment);
        let likely = match (above, before) {
            (None, None) => 0,
            (None, Some(v)) | (Some(v), None) => v,
            (Some(above), Some(before)) => {
                if both == Some(above) {
                    above
                } else {
                    before
                }
            }
        };
        if own.skip {
            own.segment = likely;
            return;
        }
        let which = match both {
            Some(_) if both == above && both == before => 2,
            Some(_) if both == above || both == before || above == before => 1,
            _ => 0,
        };
        let far = self.codes.segment.get_mut(which).map_or(0, |code| self.symbols.read(code));
        let most = self.frame.last_segment.wrapping_add(1);
        let v = nearby(far.into(), likely.into(), most.into());
        own.segment = u8::try_from(v.clamp(0, 7)).unwrap_or(0).min(self.frame.last_segment);
    }

    /// `read_cdef` (§5.11.56).
    fn read_lines(&mut self, own: &Block) {
        if own.skip || self.frame.all_exact || !self.sequence.cdef || self.frame.copies {
            return;
        }
        // (A tile begins where such a square does.)
        let (top, left, _) = self.map.part;
        let (row, col) = (own.row.wrapping_sub(top) / 16, own.col.wrapping_sub(left) / 16);
        let place =
            |row: u32, col: u32, across: u32| size(row.wrapping_mul(across).wrapping_add(col));
        let across = self.map.lines_across;
        if self.map.lines.get(place(row, col, across)) != Some(&-1) {
            return;
        }
        let v = i8::try_from(self.symbols.bits(self.frame.lines.bits.into())).unwrap_or(0);
        for y in row..row.wrapping_add(own.high.div_ceil(16)) {
            for x in col..col.wrapping_add(own.wide.div_ceil(16)).min(across) {
                if let Some(slot) = self.map.lines.get_mut(place(y, x, across)) {
                    *slot = v;
                }
            }
        }
    }

    /// A change as it is stored: up to 2, or how many bits it has, and they.
    fn change(symbols: &mut Symbols<'_>, code: &mut [u16]) -> i32 {
        let mut much = u32::from(symbols.read_some(code));
        if much == 3 {
            let bits = symbols.bits(3).wrapping_add(1);
            much = symbols.bits(bits).wrapping_add(1u32.wrapping_shl(bits)).wrapping_add(1);
        }
        let much = much.cast_signed();
        if much > 0 && symbols.bit() { much.wrapping_neg() } else { much }
    }

    /// `read_delta_qindex`, `read_delta_lf` (§5.11.12, §5.11.13).
    fn read_changes(&mut self, own: &Block) {
        let whole = if self.sequence.large { BLOCK_128X128 } else { BLOCK_64X64 };
        let Some(shift) =
            self.frame.step_changes.filter(|_| self.changes && !(own.block == whole && own.skip))
        else {
            return;
        };
        let much = Self::change(&mut self.symbols, &mut self.codes.delta_q);
        if much != 0 {
            let v = i32::from(self.step).wrapping_add(much.wrapping_shl(shift.into()));
            self.step = u8::try_from(v.clamp(1, 255)).unwrap_or(1);
        }
        let Some((shift, each)) = self.frame.level_changes else { return };
        let count = match (each, self.count()) {
            (false, _) => 1,
            (true, 1) => 2,
            (true, _) => 4,
        };
        for (level, code) in self.levels.iter_mut().zip(&mut self.codes.delta_lf_each).take(count) {
            let code = if each { code } else { &mut self.codes.delta_lf };
            let much = Self::change(&mut self.symbols, code);
            let v = i32::from(*level).wrapping_add(much.wrapping_shl(shift.into()));
            *level = i8::try_from(v.clamp(-63, 63)).unwrap_or(0);
        }
    }

    /// `palette_mode_info` (§5.11.46).
    fn palettes(&mut self, own: &mut Block, (above, before): (Option<Cell>, Option<Cell>)) {
        let sides: (u8, u8) = at(&BLOCK_SIDES, own.block);
        let which = usize::from(sides.0.wrapping_add(sides.1).wrapping_sub(2));
        let depth = u32::from(self.sequence.format.depth);
        if own.mode == DC_PRED {
            let some =
                |cell: Option<Cell>| usize::from(cell.is_some_and(|cell| cell.palettes[0] > 0));
            let around = some(above).wrapping_add(some(before));
            let code = self.codes.palette_y_mode.get_mut(which).and_then(|own| own.get_mut(around));
            if code.is_some_and(|code| self.symbols.yes(code)) {
                let count = self
                    .codes
                    .palette_y_size
                    .get_mut(which)
                    .map_or(0, |code| self.symbols.read(code));
                own.palettes[0] = count.wrapping_add(2);
                own.colours[0] = self.palette(own, 0, (above, before));
            }
        }
        if own.coloured && own.mode_colour == DC_PRED {
            let code = self.codes.palette_uv_mode.get_mut(usize::from(own.palettes[0] > 0));
            if code.is_some_and(|code| self.symbols.yes(code)) {
                let count = self
                    .codes
                    .palette_uv_size
                    .get_mut(which)
                    .map_or(0, |code| self.symbols.read(code));
                own.palettes[1] = count.wrapping_add(2);
                own.colours[1] = self.palette(own, 1, (above, before));
                let count = usize::from(own.palettes[1]);
                let near = self.symbols.bit();
                let bits = if near {
                    depth.wrapping_sub(4).wrapping_add(self.symbols.bits(2))
                } else {
                    depth
                };
                let mask = 1i32.wrapping_shl(depth).wrapping_sub(1);
                let mut last = 0i32;
                for (i, slot) in own.colours[2].iter_mut().enumerate().take(count) {
                    if near && i > 0 {
                        let far = self.symbols.bits(bits).cast_signed();
                        let less = far > 0 && self.symbols.bit();
                        // (It goes round at the end.)
                        last =
                            last.wrapping_add(if less { far.wrapping_neg() } else { far }) & mask;
                    } else {
                        last = self.symbols.bits(depth).cast_signed();
                    }
                    *slot = u16::try_from(last).unwrap_or(0);
                }
            }
        }
        let from = size(own.col.wrapping_sub(self.cols.0));
        for (which, &count) in own.palettes.iter().enumerate() {
            if count == 0 {
                continue;
            }
            let colours = own.colours.get(which).copied().unwrap_or_default();
            for slot in self.palettes_above.iter_mut().skip(from).take(size(own.wide)) {
                if let Some(slot) = slot.get_mut(which) {
                    *slot = colours;
                }
            }
            for slot in
                self.palettes_before.iter_mut().skip(size(own.row & 31)).take(size(own.high))
            {
                if let Some(slot) = slot.get_mut(which) {
                    *slot = colours;
                }
            }
        }
    }

    /// One palette, in order: some of those around, and new ones by how far each is from the last.
    fn palette(
        &mut self,
        own: &Block,
        which: usize,
        (above, before): (Option<Cell>, Option<Cell>),
    ) -> [u16; 8] {
        let depth = u32::from(self.sequence.format.depth);
        let count = usize::from(at(&own.palettes, which));
        let many_of =
            |cell: Option<Cell>| cell.map_or(0, |cell| usize::from(at(&cell.palettes, which)));
        // (Not of what is above a square of 64.)
        let above = if own.row.is_multiple_of(16) { 0 } else { many_of(above) };
        let before = many_of(before);
        let from = size(own.col.wrapping_sub(self.cols.0));
        let first = self
            .palettes_above
            .get(from)
            .and_then(|own| own.get(which))
            .copied()
            .unwrap_or_default();
        let second = self.palettes_before.get(size(own.row & 31)).and_then(|own| own.get(which));
        let second = second.copied().unwrap_or_default();
        let mut around = [0u16; 16];
        let mut len = 0usize;
        for &v in first.iter().take(above).chain(second.iter().take(before)) {
            if let Some(slot) = around.get_mut(len) {
                *slot = v;
                len = len.wrapping_add(1);
            }
        }
        let around = around.get_mut(..len).unwrap_or_default();
        sort(around, |a, b| a < b);
        let mut out = [0u16; 8];
        let mut known = 0usize;
        let mut last = None;
        for &v in around.iter() {
            if known >= count {
                break;
            }
            if last == Some(v) {
                continue;
            }
            last = Some(v);
            if self.symbols.bit() {
                if let Some(slot) = out.get_mut(known) {
                    *slot = v;
                }
                known = known.wrapping_add(1);
            }
        }
        if known < count {
            let most = 1u32.wrapping_shl(depth);
            let mut v = self.symbols.bits(depth);
            // Two of the same are never next to each other in light.
            let least = u32::from(which == 0);
            let mut bits = 0;
            for (i, slot) in (0..count).zip(&mut out).skip(known) {
                if i == known.wrapping_add(1) {
                    bits = depth.wrapping_sub(3).wrapping_add(self.symbols.bits(2));
                }
                if i > known {
                    v = v
                        .wrapping_add(self.symbols.bits(bits))
                        .wrapping_add(least)
                        .min(most.wrapping_sub(1));
                    let left = most.wrapping_sub(v).wrapping_sub(least);
                    let need = if left < 2 {
                        0
                    } else {
                        32u32.wrapping_sub(left.wrapping_sub(1).leading_zeros())
                    };
                    bits = bits.min(need);
                }
                *slot = u16::try_from(v).unwrap_or(0);
            }
        }
        sort(out.get_mut(..count).unwrap_or_default(), |a, b| a < b);
        out
    }

    /// `palette_tokens` (§5.11.49).
    fn palette_indices(&mut self, own: &Block) {
        for which in 0..2usize {
            let count = at(&own.palettes, which);
            if count == 0 {
                continue;
            }
            let (x, y) = self.halved(which);
            let seen_wide = own
                .wide
                .min(self.map.across.saturating_sub(own.col))
                .wrapping_mul(4)
                .wrapping_shr(x);
            let seen_high =
                own.high.min(self.map.down.saturating_sub(own.row)).wrapping_mul(4).wrapping_shr(y);
            let (wide, high) = (
                own.wide.wrapping_mul(4).wrapping_shr(x),
                own.high.wrapping_mul(4).wrapping_shr(y),
            );
            // Two columns or rows of colours, of a block of 4 by 16 or 16 by 4, are kept as four.
            let least = |side: u32, seen: u32| {
                let more = if side < 4 { 2 } else { 0 };
                (size(side.wrapping_add(more)), size(seen.wrapping_add(more)))
            };
            let ((wide, seen_wide), (high, seen_high)) =
                (least(wide, seen_wide), least(high, seen_high));
            let mut map = std::mem::take(self.indices.get_mut(which).unwrap_or(&mut Vec::new()));
            let first = self.symbols.below(count.into());
            if let Some(slot) = map.first_mut() {
                *slot = u8::try_from(first).unwrap_or(0);
            }
            let codes = self.codes.palette_index.get_mut(which);
            let codes = codes.and_then(|own| own.get_mut(usize::from(count.wrapping_sub(2))));
            if let Some(codes) = codes {
                // From corner to corner.
                for i in 1..seen_high.wrapping_add(seen_wide).wrapping_sub(1) {
                    let first = i.wrapping_add(1).saturating_sub(seen_high);
                    for col in (first..=i.min(seen_wide.wrapping_sub(1))).rev() {
                        let row = i.wrapping_sub(col);
                        let (order, context) = colour_order(&map, wide, (row, col), count);
                        let len = usize::from(count).wrapping_add(1);
                        let code =
                            codes.get_mut(usize::from(context)).and_then(|own| own.get_mut(..len));
                        let v = at(&order, code.map_or(0, |code| self.symbols.read_some(code)));
                        if let Some(slot) = map.get_mut(row.wrapping_mul(wide).wrapping_add(col)) {
                            *slot = v;
                        }
                    }
                }
            }
            // What is outside of the frame is as what is next to it.
            for row in map.chunks_exact_mut(wide.max(1)).take(seen_high) {
                let last = at(row, seen_wide.wrapping_sub(1));
                row.iter_mut().skip(seen_wide).for_each(|slot| *slot = last);
            }
            let seen = map.split_at_mut_checked(seen_high.wrapping_mul(wide));
            let (seen, rest) = seen.unwrap_or_default();
            let last = seen.rchunks_exact(wide.max(1)).next().unwrap_or_default();
            for row in rest.chunks_exact_mut(wide.max(1)).take(high.saturating_sub(seen_high)) {
                row.iter_mut().zip(last).for_each(|(slot, &v)| *slot = v);
            }
            self.record.colours(which, map.get(..wide.wrapping_mul(high)).unwrap_or_default());
            if let Some(slot) = self.indices.get_mut(which) {
                *slot = map;
            }
        }
    }

    /// How wide or high what is above or before a block is (§8.3.2, `tx_depth`).
    fn side_of(cell: Option<Cell>, down: bool) -> u32 {
        let Some(cell) = cell else { return 0 };
        let (wide, high) = if cell.copied { block_fours(cell.block) } else { tx_fours(cell.tx) };
        if down { high } else { wide }
    }

    /// `read_block_tx_size` (§5.11.15, §5.11.16).
    fn transform_size(&mut self, own: &mut Block) {
        let largest: u8 = at(&MAX_TX_SIZE_RECT, own.block);
        let said = own.block > 0 && self.frame.transforms_said;
        if own.exact {
            own.tx = 0;
        } else if said && own.copied && !own.skip {
            let (wide, high) = tx_fours(largest);
            for row in (own.row..own.row.wrapping_add(own.high)).step_by(size(high)) {
                for col in (own.col..own.col.wrapping_add(own.wide)).step_by(size(wide)) {
                    self.transform_tree(own, (row, col), largest, 0);
                }
            }
            return;
        } else {
            own.tx = largest;
            if said && !own.copied {
                let (wide, high) = tx_fours(largest);
                let above = Self::side_of(self.cell_above(own), false) >= wide;
                let before = Self::side_of(self.cell_before(own), true) >= high;
                let which = usize::from(above).wrapping_add(before.into());
                let codes = &mut self.codes;
                let times = match at(&MAX_TX_DEPTH, own.block) {
                    4 => codes.depth64.get_mut(which).map(|own| &mut own[..]),
                    3 => codes.depth32.get_mut(which).map(|own| &mut own[..]),
                    2 => codes.depth16.get_mut(which).map(|own| &mut own[..]),
                    _ => codes.depth8.get_mut(which).map(|own| &mut own[..]),
                };
                for _ in 0..times.map_or(0, |code| self.symbols.read_some(code)) {
                    own.tx = at(&SPLIT_TX_SIZE, own.tx);
                }
            }
        }
        let tx = own.tx;
        self.map.each((own.row, own.col), (own.wide, own.high), |cell| cell.tx = tx);
    }

    /// `read_var_tx_size` (§5.11.17): a transform of a copied block may be split, and its parts once more.
    fn transform_tree(&mut self, own: &mut Block, (row, col): (u32, u32), tx: u8, depth: u32) {
        if row >= self.map.down || col >= self.map.across {
            return;
        }
        let (wide, high) = tx_fours(tx);
        let mut split = false;
        if tx > 0 && depth < 2 {
            let side = |cell: Cell, edge: bool, down: bool| {
                let whole = edge && cell.skip && cell.copied;
                let (wide, high) = if whole { block_fours(cell.block) } else { tx_fours(cell.tx) };
                if down { high } else { wide }
            };
            let above = if row == own.row && !own.up {
                16
            } else {
                side(self.map.cell(row.wrapping_sub(1), col), row == own.row, false)
            };
            let before = if col == own.col && !own.left {
                16
            } else {
                side(self.map.cell(row, col.wrapping_sub(1)), col == own.col, true)
            };
            // The largest square a transform may have here, of 8 to 64.
            let most = own.wide.max(own.high).min(16).checked_ilog2().unwrap_or(0);
            let up: u8 = at(&TX_SIZE_SQR_UP, tx);
            let which = if u32::from(up) == most { 0usize } else { 3 };
            let which = which.wrapping_add(size(4u32.wrapping_sub(most)).wrapping_mul(6));
            let which = which
                .wrapping_add(usize::from(above < wide))
                .wrapping_add(usize::from(before < high));
            split = self
                .codes
                .transform_split
                .get_mut(which)
                .is_some_and(|code| self.symbols.yes(code));
        }
        if split {
            let part = at(&SPLIT_TX_SIZE, tx);
            let (step_x, step_y) = tx_fours(part);
            for down in (0..high).step_by(size(step_y)) {
                for over in (0..wide).step_by(size(step_x)) {
                    let place = (row.wrapping_add(down), col.wrapping_add(over));
                    self.transform_tree(own, place, part, depth.wrapping_add(1));
                }
            }
        } else {
            own.tx = tx;
            self.map.each((row, col), (wide, high), |cell| cell.tx = tx);
        }
    }

    /// `transform_tree` (§5.11.36): the transforms of light in a square of a copied block, as they were split.
    fn residual_tree(&mut self, own: &Block, (row, col): (u32, u32), (wide, high): (u32, u32)) {
        if row >= self.map.down || col >= self.map.across {
            return;
        }
        let (tx_wide, tx_high) = tx_fours(self.map.cell(row, col).tx);
        if wide <= tx_wide && high <= tx_high {
            let sides = (wide, high);
            let tx = (0..19u8).find(|&tx| tx_fours(tx) == sides).unwrap_or(0);
            return self.transform(own, 0, (col, row), tx);
        }
        let (part_wide, part_high) = match wide.cmp(&high) {
            std::cmp::Ordering::Greater => (wide / 2, high),
            std::cmp::Ordering::Less => (wide, high / 2),
            std::cmp::Ordering::Equal => (wide / 2, high / 2),
        };
        for down in (0..high).step_by(size(part_high.max(1))) {
            for over in (0..wide).step_by(size(part_wide.max(1))) {
                let place = (row.wrapping_add(down), col.wrapping_add(over));
                self.residual_tree(own, place, (part_wide, part_high));
            }
        }
    }

    /// `reset_block_context`: a block with nothing left leaves no trace.
    fn forget(&mut self, own: &Block) {
        for plane in 0..if own.coloured { 3 } else { 1 } {
            let (x, y) = self.halved(plane);
            let col = own.col.wrapping_sub(self.cols.0);
            let shifted = |from: u32, len: u32, shift: u32| {
                (
                    size(from.wrapping_shr(shift)),
                    size(from.wrapping_add(len).wrapping_add(shift).wrapping_shr(shift)),
                )
            };
            let (from, to) = shifted(col, own.wide, x);
            let above = self.above.get_mut(plane).and_then(|own| own.get_mut(from..to));
            above.unwrap_or_default().fill(Trace::default());
            let (from, to) = shifted(own.row & 31, own.high, y);
            let before = self.before.get_mut(plane).and_then(|own| own.get_mut(from..to.min(32)));
            before.unwrap_or_default().fill(Trace::default());
        }
    }

    /// `residual` (§5.11.34).
    fn residual(&mut self, own: &Block) {
        let chunk = if own.wide > 16 || own.high > 16 { BLOCK_64X64 } else { own.block };
        let (halved_x, halved_y) = self.sequence.format.halved;
        for chunk_y in (0..own.high).step_by(16) {
            for chunk_x in (0..own.wide).step_by(16) {
                for plane in 0..if own.coloured { 3 } else { 1 } {
                    let (x, y) = self.halved(plane);
                    let smaller = |block: u8| match plane {
                        0 => block,
                        _ => at(
                            at_row(at_row(&SUBSAMPLED_SIZE, block), u8::from(halved_x)),
                            u8::from(halved_y),
                        ),
                    };
                    let tx = match (plane, own.exact) {
                        (_, true) => 0,
                        (0, _) => own.tx,
                        // No side of a colour's is more than 32.
                        _ => match at(&MAX_TX_SIZE_RECT, smaller(own.block)) {
                            4 | 11 | 12 => TX_32X32,
                            17 => 9,
                            18 => 10,
                            tx => tx,
                        },
                    };
                    let (step_x, step_y) = tx_fours(tx);
                    let (wide, high) = block_fours(smaller(chunk));
                    if own.copied && !own.exact && plane == 0 {
                        let place = (own.row.wrapping_add(chunk_y), own.col.wrapping_add(chunk_x));
                        self.residual_tree(own, place, (wide, high));
                        continue;
                    }
                    let base = (own.col.wrapping_shr(x), own.row.wrapping_shr(y));
                    for down in (0..high).step_by(size(step_y)) {
                        for across in (0..wide).step_by(size(step_x)) {
                            let col =
                                base.0.wrapping_add(across).wrapping_add(chunk_x.wrapping_shr(x));
                            let row =
                                base.1.wrapping_add(down).wrapping_add(chunk_y.wrapping_shr(y));
                            self.transform(own, plane, (col, row), tx);
                        }
                    }
                }
            }
        }
    }

    /// `transform_block` (§5.11.35): where it is is in fours of samples of its plane.
    fn transform(&mut self, own: &Block, plane: usize, (col, row): (u32, u32), tx: u8) {
        let (x, y) = self.halved(plane);
        if col >= self.map.across.wrapping_shr(x)
            || row >= self.map.down.wrapping_shr(y)
            || self.broken
        {
            return;
        }
        let (wide, high) = tx_fours(tx);
        let mask = if self.sequence.large { 31u32 } else { 15 };
        // (One more, as the row and the column before the first are there too.)
        let within = |place: u32, shift: u32| {
            (place.wrapping_shl(shift) & mask).wrapping_shr(shift).wrapping_add(1)
        };
        let (own_row, own_col) = (within(row, y), within(col, x));
        let is_predicted = !own.copied;
        let is_there = |row, col| is_predicted && self.is_done(plane, row, col);
        let piece = Piece {
            plane,
            place: (col, row),
            tx,
            above_right: is_there(own_row.wrapping_sub(1), own_col.wrapping_add(wide)),
            below_left: is_there(own_row.wrapping_add(high), own_col.wrapping_sub(1)),
        };
        let rest = if own.skip { None } else { self.coefficients(own, plane, (col, row), tx) };
        if is_predicted || rest.is_some() {
            self.record.part(Part { piece, is_predicted, rest });
        }
        let bits = 1u64.wrapping_shl(wide).wrapping_sub(1).wrapping_shl(own_col);
        let done = self.done.get_mut(plane).and_then(|own| own.get_mut(size(own_row)..));
        done.unwrap_or_default().iter_mut().take(size(high)).for_each(|line| *line |= bits);
        if plane > 0 {
            let place = (row.wrapping_shl(y), col.wrapping_shl(x));
            self.map.each(place, (wide.wrapping_shl(x), high.wrapping_shl(y)), |cell| {
                cell.tx_colour = tx;
            });
        }
    }

    /// §7.12.3: how fine the steps of a transform are.
    fn steps(&self, own: &Block, plane: usize, (tx, kind): (u8, u8)) -> Steps {
        let depth = self.sequence.format.depth;
        let frame = self.frame;
        let step = if frame.step_changes.is_some() { self.step } else { frame.step };
        let more = frame.segments.as_ref().and_then(|all| all.get(usize::from(own.segment)));
        let step =
            i32::from(step).wrapping_add(more.and_then(|own| own[0]).unwrap_or(0)).clamp(0, 255);
        let steps = frame.steps.get(plane).copied().unwrap_or_default();
        let look = |all: &[[u16; 256]; 3], more: i32| {
            let which = usize::try_from(step.wrapping_add(more).clamp(0, 255)).unwrap_or(0);
            u32::from(at(at_row(all, usize::from(depth.wrapping_sub(8) / 2)), which))
        };
        let level = frame.matrices.map_or(15, |own| at(&own, plane));
        let matrix = (level < 15 && kind < IDENTITY && !own.exact).then(|| {
            let which = usize::from(level).wrapping_mul(2).wrapping_add(usize::from(plane > 0));
            let from =
                which.wrapping_mul(3344).wrapping_add(usize::from(at::<u16>(&QM_OFFSET, tx)));
            MATRICES.get(from.wrapping_add(1)..).unwrap_or_default()
        });
        Steps {
            first: look(&DC_QLOOKUP, steps.first),
            others: look(&AC_QLOOKUP, steps.others),
            matrix,
            shift: match tx {
                3 | 9 | 10 | 17 | 18 => 1,
                4 | 11 | 12 => 2,
                _ => 0,
            },
            most: 1i32.wrapping_shl(u32::from(depth).wrapping_add(7)),
        }
    }

    /// `get_tx_set` and what follows from it (§5.11.40, §5.11.47, §5.11.48).
    fn kind(&mut self, own: &Block, plane: usize, (col, row): (u32, u32), tx: u8) -> u8 {
        let up: u8 = at(&TX_SIZE_SQR_UP, tx);
        let square: u8 = at(&TX_SIZE_SQR, tx);
        if own.exact || up > TX_32X32 {
            return 0;
        }
        if own.copied {
            let set = if self.frame.fewer_transforms || up == TX_32X32 {
                3u8
            } else if square == TX_16X16 {
                2
            } else {
                1
            };
            if plane > 0 {
                // Colours have the transform of light where they begin, if they may.
                let (x, y) = self.halved(1);
                let (row, col) =
                    (row.wrapping_shl(y).max(own.row), col.wrapping_shl(x).max(own.col));
                let kind = self.map.cell(row, col).kind;
                return if at(at_row(&TX_TYPE_IN_SET_INTER, set), kind) == 1 { kind } else { 0 };
            }
            if self.step_of(own) <= 0 {
                return 0;
            }
            let square = usize::from(square);
            let codes = &mut self.codes;
            let kind = match set {
                1 => {
                    let code = codes.copied_set1.get_mut(square);
                    at(&TX_TYPE_INTER_INV_SET1, code.map_or(0, |code| self.symbols.read(code)))
                }
                2 => at(&TX_TYPE_INTER_INV_SET2, self.symbols.read(&mut codes.copied_set2)),
                _ => {
                    let code = codes.copied_set3.get_mut(square);
                    at(&TX_TYPE_INTER_INV_SET3, code.map_or(0, |code| self.symbols.read(code)))
                }
            };
            return kind;
        }
        let set = if up == TX_32X32 {
            0u8
        } else if self.frame.fewer_transforms || square == TX_16X16 {
            2
        } else {
            1
        };
        if plane > 0 {
            let kind: u8 = at(&MODE_TO_TXFM, own.mode_colour);
            return if at(at_row(&TX_TYPE_IN_SET_INTRA, set), kind) == 1 { kind } else { 0 };
        }
        if set == 0 || self.step_of(own) <= 0 {
            return 0;
        }
        let mode =
            own.filter.map_or(own.mode, |filter| at(&FILTER_INTRA_MODE_TO_INTRA_DIR, filter));
        let (square, mode) = (usize::from(square), usize::from(mode));
        if set == 1 {
            let code = self.codes.kind_set1.get_mut(square).and_then(|own| own.get_mut(mode));
            at(&TX_TYPE_INTRA_INV_SET1, code.map_or(0, |code| self.symbols.read(code)))
        } else {
            let code = self.codes.kind_set2.get_mut(square).and_then(|own| own.get_mut(mode));
            at(&TX_TYPE_INTRA_INV_SET2, code.map_or(0, |code| self.symbols.read(code)))
        }
    }

    /// How fine the steps of a block are, without changes on the way.
    fn step_of(&self, own: &Block) -> i32 {
        let more = self.frame.segments.as_ref().and_then(|all| all.get(usize::from(own.segment)));
        i32::from(self.frame.step).wrapping_add(more.and_then(|own| own[0]).unwrap_or(0))
    }

    /// `coeffs` (§5.11.39): takes a transform's numbers; and its kind, if there are any.
    fn coefficients(
        &mut self,
        own: &Block,
        plane: usize,
        (col, row): (u32, u32),
        tx: u8,
    ) -> Option<Rest> {
        let (wide, high) = tx_fours(tx);
        let (x, y) = self.halved(plane);
        let across = size(self.map.across.wrapping_shr(x).saturating_sub(col).min(wide));
        let down = size(self.map.down.wrapping_shr(y).saturating_sub(row).min(high));
        let place = (col, row);
        let col = size(col.wrapping_sub(self.cols.0.wrapping_shr(x)));
        let row = size(row & 31u32.wrapping_shr(y));
        let colour = usize::from(plane > 0);
        let squares = at::<u8>(&TX_SIZE_SQR, tx).wrapping_add(at(&TX_SIZE_SQR_UP, tx));
        let group = usize::from(squares.wrapping_add(1) / 2);
        let above = self.above.get(plane).and_then(|own| own.get(col..)).unwrap_or_default();
        let before = self.before.get(plane).and_then(|own| own.get(row..)).unwrap_or_default();
        let around =
            (above.get(..across).unwrap_or_default(), before.get(..down).unwrap_or_default());
        let nothing = self.nothing(own, plane, tx, around);
        let sign = around.0.iter().chain(around.1).fold(0i32, |sum, own| match own.sign {
            1 => sum.wrapping_sub(1),
            2 => sum.wrapping_add(1),
            _ => sum,
        });
        let sign = match sign {
            0 => 0,
            1.. => 2,
            _ => 1usize,
        };
        let code = self.codes.all_zero.get_mut(group).and_then(|own| own.get_mut(nothing));
        let mut trace = Trace::default();
        let mut found = None;
        if !code.is_some_and(|code| self.symbols.yes(code)) {
            let kind = self.kind(own, plane, place, tx);
            let steps = self.steps(own, plane, (tx, kind));
            let (reach, count);
            (trace, reach, count) = self.numbers((tx, kind), (group, colour), sign, steps);
            found = (!self.broken).then_some(Rest { kind, reach, count });
        }
        if own.copied && plane == 0 {
            self.map.each((place.1, place.0), (wide, high), |cell| {
                cell.kind = found.map_or(0, |own| own.kind);
            });
        }
        let fill = |all: Option<&mut [Trace]>, count: u32| {
            all.unwrap_or_default().iter_mut().take(size(count)).for_each(|slot| *slot = trace);
        };
        fill(self.above.get_mut(plane).and_then(|own| own.get_mut(col..)), wide);
        fill(self.before.get_mut(plane).and_then(|own| own.get_mut(row..)), high);
        found
    }

    /// How likely it is that a transform has nothing in it, by those around it (§8.3.2, `all_zero`).
    fn nothing(
        &self,
        own: &Block,
        plane: usize,
        tx: u8,
        (above, before): (&[Trace], &[Trace]),
    ) -> usize {
        let (wide, high) = tx_fours(tx);
        if plane == 0 {
            if (own.wide, own.high) == (wide, high) {
                return 0;
            }
            let most = |all: &[Trace]| all.iter().map(|own| own.much).max().unwrap_or(0);
            let (top, left) = (most(above), most(before));
            let (most, least) = (top.max(left), top.min(left));
            return match (most, least) {
                (0, _) => 1,
                (_, 0) => {
                    if most > 3 {
                        3
                    } else {
                        2
                    }
                }
                (..=3, _) => 4,
                (_, ..=3) => 5,
                _ => 6,
            };
        }
        let some = |all: &[Trace]| usize::from(all.iter().any(|own| own.much > 0 || own.sign > 0));
        let (x, y) = self.sequence.format.halved;
        let block = at(at_row(at_row(&SUBSAMPLED_SIZE, own.block), u8::from(x)), u8::from(y));
        let (block_wide, block_high) = block_fours(block);
        let parts = block_wide.wrapping_mul(block_high) > wide.wrapping_mul(high);
        some(above).wrapping_add(some(before)).wrapping_add(if parts { 10 } else { 7 })
    }

    #[expect(clippy::too_many_lines, reason = "one loop back and one forth, with all they need")]
    fn numbers(
        &mut self,
        (tx, kind): (u8, u8),
        (group, colour): (usize, usize),
        sign: usize,
        steps: Steps,
    ) -> (Trace, (u8, u8), u16) {
        // Which way numbers follow each other: both, across, or down.
        let class = match kind {
            10 | 12 | 14 => 2usize,
            11 | 13 | 15 => 1,
            _ => 0,
        };
        let stored: u8 = at(&ADJUSTED_TX_SIZE, tx);
        let (wide_log2, high_log2) = tx_log2(stored);
        let (shift, high) = (wide_log2.wrapping_add(2), 4usize.wrapping_shl(high_log2));
        let wide = 1usize.wrapping_shl(shift);
        let scan = scan(stored, class);
        let (symbols, codes) = (&mut self.symbols, &mut self.codes);
        let flat = usize::from(class > 0);
        macro_rules! end {
            ($code:expr) => {
                $code
                    .get_mut(colour)
                    .and_then(|own| own.get_mut(flat))
                    .map_or(0, |code| symbols.read(code))
            };
        }
        let part = match wide_log2.wrapping_add(high_log2) {
            0 => end!(codes.end16),
            1 => end!(codes.end32),
            2 => end!(codes.end64),
            3 => end!(codes.end128),
            4 => end!(codes.end256),
            5 => codes.end512.get_mut(colour).map_or(0, |code| symbols.read(code)),
            _ => codes.end1024.get_mut(colour).map_or(0, |code| symbols.read(code)),
        };
        // The first, the second, two more, four more...
        let mut end = usize::from(part).wrapping_add(1);
        if part >= 2 {
            let bits = u32::from(part).wrapping_sub(1);
            let code = codes.end_more.get_mut(group).and_then(|own| own.get_mut(colour));
            let code = code.and_then(|own| own.get_mut(usize::from(part).wrapping_sub(2)));
            let high = u32::from(code.is_some_and(|code| symbols.yes(code)));
            let low = symbols.bits(bits.wrapping_sub(1));
            let more = high.wrapping_shl(bits.wrapping_sub(1)) | low;
            end = size(1u32.wrapping_shl(bits).wrapping_add(more).wrapping_add(1));
        }
        let end = end.min(scan.len());
        let places = COEFF_BASE_CTX_OFFSET.get(usize::from(tx)).copied().unwrap_or_default();
        let (Some(last), Some(base), Some(more)) = (
            codes.base_end.get_mut(group).and_then(|own| own.get_mut(colour)),
            codes.base.get_mut(group).and_then(|own| own.get_mut(colour)),
            codes.more.get_mut(group.min(3)).and_then(|own| own.get_mut(colour)),
        ) else {
            return NO_NUMBERS;
        };
        let order = scan.get(..end).unwrap_or_default();
        let mut count = 0usize;
        for (i, &pos) in (0..end).zip(order).rev() {
            let pos = usize::from(pos);
            let (row, col) = (pos.wrapping_shr(shift), pos & wide.wrapping_sub(1));
            let own_place = row.wrapping_mul(SIZE_ROW).wrapping_add(col);
            // (What is outside of the transform has none, and there is always so much after a place.)
            let Some(around) = self.sizes.get_mut(own_place..).and_then(<[u8]>::first_chunk_mut)
            else {
                break;
            };
            let (near, nearer) = around_sizes(around, class);
            let mut level;
            if i.wrapping_add(1) == end {
                let all = high.wrapping_shl(shift);
                let which = match i {
                    0 => 0,
                    _ if i <= all / 8 => 1,
                    _ if i <= all / 4 => 2,
                    _ => 3usize,
                };
                level = last.get_mut(which).map_or(0, |code| symbols.read(code)).wrapping_add(1);
            } else {
                let own = usize::from(near.wrapping_add(1) / 2).min(4);
                let which = if class > 0 {
                    let line = if class == 2 { row } else { col };
                    own.wrapping_add(usize::from(at::<u8>(&COEFF_BASE_POS_CTX_OFFSET, line.min(2))))
                } else if pos == 0 {
                    0
                } else {
                    own.wrapping_add(usize::from(at(at_row(&places, row.min(4)), col.min(4))))
                };
                level = base.get_mut(which).map_or(0, |code| symbols.read(code));
            }
            if level > 2 {
                let own = usize::from(nearer.wrapping_add(1) / 2).min(6);
                let first = match class {
                    0 => row < 2 && col < 2,
                    1 => col == 0,
                    _ => row == 0,
                };
                let which = own.wrapping_add(match (pos, first) {
                    (0, _) => 0,
                    (_, true) => 7,
                    _ => 14,
                });
                if let Some(code) = more.get_mut(which) {
                    for _ in 0..4 {
                        let more = symbols.read(code);
                        level = level.wrapping_add(more);
                        if more < 3 {
                            break;
                        }
                    }
                }
            }
            around[0] = level;
            if let Some(slot) = self.some.get_mut(count) {
                *slot = (u16::try_from(pos).unwrap_or(0), level);
            }
            // (The next takes the place of one that is 0.)
            count = count.wrapping_add(usize::from(level > 0));
        }
        let mut trace = Trace::default();
        let (mut much, mut reach) = (0u32, (0usize, 0usize));
        let some = self.some.get(..count).unwrap_or_default();
        let to = self.record.numbers(some.len()).iter_mut();
        for (&(pos, level), slot) in some.iter().rev().zip(to) {
            let pos = usize::from(pos);
            let (row, col) = (pos.wrapping_shr(shift), pos & wide.wrapping_sub(1));
            // (All ways through the numbers begin with the first.)
            let less = if pos == 0 {
                let code = codes.first_sign.get_mut(colour).and_then(|own| own.get_mut(sign));
                code.is_some_and(|code| symbols.yes(code))
            } else {
                symbols.bit()
            };
            let mut v = u32::from(level);
            if v > 14 {
                // As many bits as there are zeros before them, and one.
                let Some(bits) = zeros(|| symbols.bit()) else {
                    self.broken = true;
                    self.record.no_numbers(some.len());
                    return NO_NUMBERS;
                };
                v = 1u32.wrapping_shl(bits).wrapping_add(symbols.bits(bits)).wrapping_add(14);
            }
            if pos == 0 {
                trace.sign = if less { 1 } else { 2 };
            }
            let v = v & 0xF_FFFF;
            much = much.saturating_add(v);
            reach = (reach.0.max(row), reach.1.max(col));
            let which = col.wrapping_mul(COLUMN).wrapping_add(row);
            *slot = placed(which, steps.number(v, less, pos));
        }
        let used = reach.0.wrapping_add(1).wrapping_mul(SIZE_ROW);
        self.sizes.get_mut(..used).unwrap_or_default().fill(0);
        trace.much = u8::try_from(much.min(63)).unwrap_or(63);
        let lines = |last: usize| u8::try_from(last.wrapping_add(1)).unwrap_or(0);
        (trace, (lines(reach.0), lines(reach.1)), u16::try_from(count).unwrap_or(0))
    }

    /// `read_lr` (§5.11.57): the squares whose beginning is in this one.
    fn mends(&mut self, row: u32, col: u32, block: u8) {
        if self.frame.copies {
            return;
        }
        let side = block_fours(block).0;
        for plane in 0..self.count() {
            let mending = at_mending(self.frame, plane);
            if mending == Mending::None {
                continue;
            }
            let (x, y) = self.halved(plane);
            let square = 1u32.wrapping_shl(at(&self.frame.mending_size, plane));
            let across = at(&self.map.mends_across, plane);
            let all = self.map.mends.get(plane).map_or(0, Vec::len);
            let down = u32::try_from(all).unwrap_or(0).checked_div(across).unwrap_or(0);
            let rows = |row: u32| row.wrapping_mul(4u32.wrapping_shr(y)).div_ceil(square).min(down);
            // (What is stored may be less wide than what it is stretched to.)
            let (much, of) = match self.frame.stretch {
                8 => (4u32.wrapping_shr(x), square),
                stretch => (4u32.wrapping_shr(x).wrapping_mul(stretch), square.wrapping_mul(8)),
            };
            let cols = |col: u32| {
                col.wrapping_mul(much)
                    .checked_add(of.wrapping_sub(1))
                    .unwrap_or(0)
                    .checked_div(of)
                    .unwrap_or(0)
                    .min(across)
            };
            for unit_row in rows(row)..rows(row.wrapping_add(side)) {
                for unit_col in cols(col)..cols(col.wrapping_add(side)) {
                    let mend = self.mend(plane, mending);
                    let which = size(unit_row.wrapping_mul(across).wrapping_add(unit_col));
                    if let Some(slot) =
                        self.map.mends.get_mut(plane).and_then(|own| own.get_mut(which))
                    {
                        *slot = mend;
                    }
                }
            }
        }
    }

    /// `read_lr_unit` (§5.11.58).
    fn mend(&mut self, plane: usize, mending: Mending) -> Mend {
        let (symbols, codes) = (&mut self.symbols, &mut self.codes);
        let which = match mending {
            Mending::None => 0,
            Mending::Switched => symbols.read(&mut codes.mending),
            Mending::Wiener => symbols.read(&mut codes.wiener),
            Mending::Guided => symbols.read(&mut codes.guided).wrapping_mul(2),
        };
        match which {
            1 => {
                let Some(own) = self.wiener.get_mut(plane) else { return Mend::None };
                for pass in own.iter_mut() {
                    // (The first number is only of light.)
                    let limits = WIENER_TAPS_MIN.iter().zip(&WIENER_TAPS_MAX).zip(&WIENER_TAPS_K);
                    for (slot, ((&min, &max), &bits)) in
                        pass.iter_mut().zip(limits).skip(usize::from(plane > 0))
                    {
                        *slot = near(symbols, (min, max), bits.into(), *slot);
                    }
                }
                let mut own = *own;
                if plane > 0 {
                    [own[0][0], own[1][0]] = [0, 0];
                }
                Mend::Wiener(own)
            }
            2 => {
                let Some(own) = self.guided.get_mut(plane) else { return Mend::None };
                let set = u8::try_from(symbols.bits(4)).unwrap_or(0);
                let [first, _, second, _] =
                    SGR_PARAMS.get(usize::from(set)).copied().unwrap_or_default();
                own[0] = if first > 0 { near(symbols, (-96, 31), 4, own[0]) } else { 0 };
                own[1] = if second > 0 {
                    near(symbols, (-32, 95), 4, own[1])
                } else {
                    i8::try_from(128i32.wrapping_sub(own[0].into()).clamp(-32, 95)).unwrap_or(0)
                };
                Mend::Guided(set, *own)
            }
            _ => Mend::None,
        }
    }
}

/// A row of a table, or nothing after its end. (Where it is, as some are long and one number of them is wanted.)
pub(crate) fn at_row<T, const N: usize>(all: &[[T; N]], which: impl Into<usize>) -> &[T] {
    all.get(which.into()).map(|own| &own[..]).unwrap_or_default()
}

/// The same, a row that is wanted whole.
pub(crate) fn whole_row<T: Copy + Default, const N: usize>(
    all: &[[T; N]],
    which: impl Into<usize>,
) -> [T; N] {
    all.get(which.into()).copied().unwrap_or([T::default(); N])
}

/// `neg_deinterleave` (§5.11.9): what is near another is stored as less.
fn nearby(far: i32, from: i32, most: i32) -> i32 {
    if from == 0 {
        return far;
    }
    if from >= most.wrapping_sub(1) {
        return most.wrapping_sub(far).wrapping_sub(1);
    }
    let either = |far: i32| {
        if far & 1 == 1 {
            from.wrapping_add(far.wrapping_add(1) / 2)
        } else {
            from.wrapping_sub(far / 2)
        }
    };
    if from.wrapping_mul(2) < most {
        if far <= from.wrapping_mul(2) { either(far) } else { far }
    } else if far <= most.wrapping_sub(from).wrapping_sub(1).wrapping_mul(2) {
        either(far)
    } else {
        most.wrapping_sub(far).wrapping_sub(1)
    }
}

/// `decode_signed_subexp_with_ref_bool` (§5.11.58): a number that is likely near the last one.
fn near(symbols: &mut Symbols<'_>, (min, max): (i8, i8), bits: u32, last: i8) -> i8 {
    let count = i32::from(max).wrapping_sub(min.into()).wrapping_add(1);
    let from = i32::from(last).wrapping_sub(min.into());
    let mut start = 0i32;
    let mut i = 0u32;
    let far = loop {
        let own = if i > 0 { bits.wrapping_add(i).wrapping_sub(1) } else { bits };
        let step = 1i32.wrapping_shl(own);
        if count <= start.wrapping_add(step.wrapping_mul(3)) {
            let left = count.wrapping_sub(start).cast_unsigned();
            break symbols.below(left).cast_signed().wrapping_add(start);
        }
        if symbols.bits(1) == 0 {
            break symbols.bits(own).cast_signed().wrapping_add(start);
        }
        i = i.wrapping_add(1);
        start = start.wrapping_add(step);
    };
    let around = |from: i32, far: i32| {
        if far > from.wrapping_mul(2) {
            far
        } else if far & 1 == 1 {
            from.wrapping_sub(far.wrapping_add(1) / 2)
        } else {
            from.wrapping_add(far / 2)
        }
    };
    let last = count.wrapping_sub(1);
    let v = if from.wrapping_mul(2) <= count {
        around(from, far)
    } else {
        last.wrapping_sub(around(last.wrapping_sub(from), far))
    };
    i8::try_from(v.wrapping_add(min.into())).unwrap_or(0)
}

/// `get_palette_color_context` (§5.11.50): colours in the order they are likely here, and how likely.
fn colour_order(map: &[u8], wide: usize, (row, col): (usize, usize), count: u8) -> ([u8; 8], u8) {
    let mut order = [0, 1, 2, 3, 4, 5, 6, 7u8];
    let mut scores = [0u8; 8];
    let place = row.wrapping_mul(wide).wrapping_add(col);
    let mut add = |there: bool, back: usize, much: u8| {
        if there && let Some(slot) = scores.get_mut(usize::from(at(map, place.wrapping_sub(back))))
        {
            *slot = slot.wrapping_add(much);
        }
    };
    add(col > 0, 1, 2);
    add(row > 0 && col > 0, wide.wrapping_add(1), 1);
    add(row > 0, wide, 2);
    for i in 0..3usize {
        let mut best = i;
        for j in i.wrapping_add(1)..usize::from(count) {
            if at(&scores, j) > at(&scores, best) {
                best = j;
            }
        }
        if best > i {
            if let Some(own) = scores.get_mut(i..=best) {
                own.rotate_right(1);
            }
            if let Some(own) = order.get_mut(i..=best) {
                own.rotate_right(1);
            }
        }
    }
    let [a, b, c, ..] = scores;
    let hash = a.wrapping_add(b.wrapping_mul(2)).wrapping_add(c.wrapping_mul(2));
    (order, at::<i8>(&PALETTE_COLOR_CONTEXT, hash).cast_unsigned())
}

/// Sums of the sizes around one that tell how likely its own is, and how likely it is that there is more of it (§8.3.2,
/// `coeff_base` and `coeff_br`): `class` is which way numbers follow each other.
fn around_sizes(all: &[u8; SIZES_AROUND], class: usize) -> (u8, u8) {
    const DOWN: usize = SIZE_ROW;
    let little = |v: u8| v.min(3);
    let (right, below) = (all[1], all[DOWN]);
    let both = little(right).wrapping_add(little(below));
    let (three, one) = match class {
        0 => ([all[DOWN + 1], all[2], all[2 * DOWN]], all[DOWN + 1]),
        1 => ([all[2], all[3], all[4]], all[2]),
        _ => ([all[2 * DOWN], all[3 * DOWN], all[4 * DOWN]], all[2 * DOWN]),
    };
    let near = three.iter().fold(both, |sum, &v| sum.wrapping_add(little(v)));
    (near, right.wrapping_add(below).wrapping_add(one))
}

/// In what order the numbers of a transform are stored (§5.11.41).
fn scan(tx: u8, class: usize) -> &'static [u16] {
    match (tx, class) {
        (0, 0) => &DEFAULT_SCAN_4X4,
        (0, 1) => &MCOL_SCAN_4X4,
        (0, _) => &MROW_SCAN_4X4,
        (1, 0) => &DEFAULT_SCAN_8X8,
        (1, 1) => &MCOL_SCAN_8X8,
        (1, _) => &MROW_SCAN_8X8,
        (2, 0) => &DEFAULT_SCAN_16X16,
        (2, 1) => &MCOL_SCAN_16X16,
        (2, _) => &MROW_SCAN_16X16,
        (5, 0) => &DEFAULT_SCAN_4X8,
        (5, 1) => &MCOL_SCAN_4X8,
        (5, _) => &MROW_SCAN_4X8,
        (6, 0) => &DEFAULT_SCAN_8X4,
        (6, 1) => &MCOL_SCAN_8X4,
        (6, _) => &MROW_SCAN_8X4,
        (7, 0) => &DEFAULT_SCAN_8X16,
        (7, 1) => &MCOL_SCAN_8X16,
        (7, _) => &MROW_SCAN_8X16,
        (8, 0) => &DEFAULT_SCAN_16X8,
        (8, 1) => &MCOL_SCAN_16X8,
        (8, _) => &MROW_SCAN_16X8,
        (13, 0) => &DEFAULT_SCAN_4X16,
        (13, 1) => &MCOL_SCAN_4X16,
        (13, _) => &MROW_SCAN_4X16,
        (14, 0) => &DEFAULT_SCAN_16X4,
        (14, 1) => &MCOL_SCAN_16X4,
        (14, _) => &MROW_SCAN_16X4,
        (9, _) => &DEFAULT_SCAN_16X32,
        (10, _) => &DEFAULT_SCAN_32X16,
        (15, _) => &DEFAULT_SCAN_8X32,
        (16, _) => &DEFAULT_SCAN_32X8,
        _ => &DEFAULT_SCAN_32X32,
    }
}

/// How many segments there may be is how many have a way of their own.
const _: () = assert!(SEGMENTS == 8);

/// The most zeros before a long number: "If length is equal to 20, it is a requirement of bitstream conformance that
/// `golomb_length_bit` is equal to 1" (semantics of coefficients), and that one is counted too.
const ZEROS: u32 = 19;

/// How many zeros there are before a one, if not too many.
fn zeros(mut bit: impl FnMut() -> bool) -> Option<u32> {
    let mut count = 0u32;
    while count <= ZEROS && !bit() {
        count = count.wrapping_add(1);
    }
    (count <= ZEROS).then_some(count)
}

#[cfg(test)]
mod tests {
    use super::{AsBefore, nearby};

    /// No film shows it: `aomenc` has yet to say of a segment that it is as before.
    #[test]
    fn a_long_number_has_19_zeros_at_most() {
        for (count, wanted) in [(0, Some(0)), (1, Some(1)), (19, Some(19)), (20, None), (21, None)]
        {
            let mut bits = (0..=count).map(|i| i == count);
            assert_eq!(super::zeros(|| bits.next() == Some(true)), wanted, "{count}");
        }
    }

    #[test]
    fn what_was_as_before_is_known_of_both_sides() {
        let mut own = AsBefore::new(8).unwrap();
        // Two rows from the third of the second square of 128, and three columns from the second.
        own.mark((34, 1), (2, 3), true);
        let near = |own: &AsBefore, row| (0..8).map(|col| own.near((row, col))).collect::<Vec<_>>();
        for (row, wanted) in [
            (33, [0, 1, 1, 1, 0, 0, 0, 0]),
            (34, [1, 2, 2, 2, 1, 1, 1, 1]),
            (35, [1, 2, 2, 2, 1, 1, 1, 1]),
            (36, [0, 1, 1, 1, 0, 0, 0, 0]),
            // (The row before is of the same places in the square below.)
            (67, [1, 2, 2, 2, 1, 1, 1, 1]),
        ] {
            assert_eq!(near(&own, row), wanted, "{row}");
        }
        own.mark((35, 2), (1, 1), false);
        assert_eq!(near(&own, 35), [0, 1, 0, 1, 0, 0, 0, 0]);
        assert_eq!(near(&own, 34), [1, 2, 1, 2, 1, 1, 1, 1]);
    }

    /// Those next to the likely one come first, one more and one less in turn, and then the others in order.
    #[test]
    fn what_is_near_another_is_stored_as_less() {
        for most in 1..=8 {
            for from in 0..most {
                let mut all: Vec<i32> = (0..most).collect();
                all.sort_by_key(|&v| {
                    let far = v.abs_diff(from);
                    let both = far <= from.min(most - 1 - from).unsigned_abs();
                    (!both, if both { far } else { 0 }, if both { v < from } else { false }, v)
                });
                if from * 2 >= most {
                    // (What is left is all less: it is told from the largest on.)
                    let near = usize::try_from((most - 1 - from) * 2 + 1).unwrap();
                    all[near..].reverse();
                }
                let own: Vec<i32> = (0..most).map(|far| nearby(far, from, most)).collect();
                assert_eq!(own, all, "from {from} of {most}");
            }
        }
    }
}
