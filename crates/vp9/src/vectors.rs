//! What a block's vector is likely to be: as those of blocks near it, or as what was there in the frame before (§6.5).

use crate::map::{Cell, NEW, NONE, Size, Table, Vector};
use crate::{at, size};

/// Places near a block that are looked at, down and across in eights of samples, by its size (`mv_ref_blocks`).
type Places = [(i8, i8); 8];
/// `mv_ref_blocks`.
static PLACES: [Places; 13] = [
    [(-1, 0), (0, -1), (-1, -1), (-2, 0), (0, -2), (-2, -1), (-1, -2), (-2, -2)],
    [(-1, 0), (0, -1), (-1, -1), (-2, 0), (0, -2), (-2, -1), (-1, -2), (-2, -2)],
    [(-1, 0), (0, -1), (-1, -1), (-2, 0), (0, -2), (-2, -1), (-1, -2), (-2, -2)],
    [(-1, 0), (0, -1), (-1, -1), (-2, 0), (0, -2), (-2, -1), (-1, -2), (-2, -2)],
    [(0, -1), (-1, 0), (1, -1), (-1, -1), (0, -2), (-2, 0), (-2, -1), (-1, -2)],
    [(-1, 0), (0, -1), (-1, 1), (-1, -1), (-2, 0), (0, -2), (-1, -2), (-2, -1)],
    [(-1, 0), (0, -1), (-1, 1), (1, -1), (-1, -1), (-3, 0), (0, -3), (-3, -3)],
    [(0, -1), (-1, 0), (2, -1), (-1, -1), (-1, 1), (0, -3), (-3, 0), (-3, -3)],
    [(-1, 0), (0, -1), (-1, 2), (-1, -1), (1, -1), (-3, 0), (0, -3), (-3, -3)],
    [(-1, 1), (1, -1), (-1, 2), (2, -1), (-1, -1), (-3, 0), (0, -3), (-3, -3)],
    [(0, -1), (-1, 0), (4, -1), (-1, 2), (-1, -1), (0, -3), (-3, 0), (2, -1)],
    [(-1, 0), (0, -1), (-1, 4), (2, -1), (-1, -1), (-3, 0), (0, -3), (-1, 2)],
    [(-1, 3), (3, -1), (-1, 4), (4, -1), (-1, -1), (-1, 0), (0, -1), (-1, 6)],
];

/// What the modes of the first two of these add up to (`mode_2_counter`): none 3, a new one 1, one that is near nothing, and 9 for blocks that are made
/// of no frame.
const fn weight(mode: u8) -> usize {
    match mode {
        NONE => 3,
        NEW => 1,
        0..=9 => 9,
        _ => 0,
    }
}

/// And what that says of how this block's vector is told (`counter_to_context`). (9 is for sums that there are not.)
const CONTEXTS: [u8; 19] = [2, 3, 4, 1, 3, 9, 0, 9, 9, 5, 5, 9, 5, 9, 9, 9, 9, 9, 6];

/// How far past the frame's edges a vector may lead, in eighths of a sample (`MV_BORDER`).
const BORDER: i32 = 128;
/// The same once it is chosen: 160 samples less 4 (`BORDERINPIXELS`, `INTERP_EXTEND`).
const CHOSEN_BORDER: i32 = (160 - 4) * 8;
/// Only vectors shorter than so many samples have eighths (`COMPANDED_MVREF_THRESH`).
const SHORT: u16 = 8;

/// What 8 by 8 samples of the frame before were made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Old {
    pub(crate) from: [u8; 2],
    pub(crate) vectors: [Vector; 2],
}

/// Where a block is.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    /// In eights of samples, from the frame's corner.
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) size: Size,
}

/// What is there already.
pub(crate) struct Around<'a> {
    /// The cells of this column of tiles, and where it begins.
    pub(crate) cells: &'a Table<Cell>,
    pub(crate) from: u32,
    pub(crate) old: Option<&'a Table<Old>>,
    /// Which frames are after this one.
    pub(crate) later: [bool; 3],
    /// How many eights of samples the frame has.
    pub(crate) eights: (u32, u32),
}

/// Two that are likely, the first more so.
#[derive(Default)]
struct Likely {
    all: [Vector; 2],
    count: usize,
}

impl Likely {
    fn add(&mut self, own: Vector) {
        match self.count {
            0 => (self.all[0], self.count) = (own, 1),
            1 if own != self.all[0] => (self.all[1], self.count) = (own, 2),
            _ => {}
        }
    }

    fn is_full(&self) -> bool {
        self.count >= 2
    }
}

/// The two parts next to a block, above it or at its left, of the block there: for each of its frames.
pub(crate) type Edge = [[Vector; 2]; 2];

/// Whether a vector may have eighths.
pub(crate) fn is_short(own: Vector) -> bool {
    let one = |own: i16| own.unsigned_abs().wrapping_shr(3) < SHORT;
    one(own.y) && one(own.x)
}

/// So that a block does not lead further past the frame's edges than so far.
fn clamp(own: Vector, spot: Spot, eights: (u32, u32), border: i32) -> Vector {
    let (wide, high) = spot.size.eights();
    let one = |own: i16, at: u32, size: u32, all: u32| {
        let part = |eights: u32| i32::try_from(eights).unwrap_or(0).wrapping_mul(64);
        let before = part(at).wrapping_neg().wrapping_sub(border);
        let rest = part(all).wrapping_sub(part(size)).wrapping_sub(part(at));
        let own = i32::from(own).min(rest.wrapping_add(border)).max(before);
        i16::try_from(own).unwrap_or(0)
    };
    Vector { y: one(own.y, spot.y, high, eights.1), x: one(own.x, spot.x, wide, eights.0) }
}

impl Around<'_> {
    fn is_later(&self, from: u8) -> bool {
        at(&self.later, usize::from(from).wrapping_sub(1))
    }

    fn cell(&self, spot: Spot, (down, over): (i8, i8)) -> Option<Cell> {
        let y = spot.y.checked_add_signed(down.into()).filter(|y| *y < self.cells.high)?;
        let x = spot.x.wrapping_sub(self.from).checked_add_signed(over.into())?;
        (x < self.cells.wide).then(|| self.cells.get(x, y))
    }

    /// Of a block that is made of other frames, turned round if those are on the other side in time.
    fn add_others(&self, likely: &mut Likely, which: u8, from: [u8; 2], vectors: [Vector; 2]) {
        let turned = |from: u8, own: Vector| {
            if self.is_later(from) == self.is_later(which) {
                own
            } else {
                Vector { y: own.y.wrapping_neg(), x: own.x.wrapping_neg() }
            }
        };
        if from[0] > 0 && from[0] != which {
            likely.add(turned(from[0], vectors[0]));
        }
        if from[1] > 0 && from[1] != which && vectors[1] != vectors[0] {
            likely.add(turned(from[1], vectors[1]));
        }
    }

    /// Two vectors from one of the frames that are likely for a block, or for one of its four parts, and how likely each way is of telling it
    /// (`find_mv_refs`). `edges` are the parts above and at the left.
    pub(crate) fn likely(
        &self,
        spot: Spot,
        which: u8,
        part: Option<usize>,
        edges: &[Edge; 2],
    ) -> ([Vector; 2], u8) {
        let mut likely = Likely::default();
        let places = at(&PLACES, spot.size.number());
        let cells = places.map(|own| self.cell(spot, own));
        let mut sum = 0usize;
        for (cell, place) in cells.iter().zip(places).take(2) {
            let Some(cell) = cell else { continue };
            sum = sum.wrapping_add(weight(cell.mode));
            let Some(list) = cell.from.iter().position(|own| *own == which) else { continue };
            let mut own = at(&cell.vectors, list);
            if let Some(part) = part {
                // (Above a part is the one of the same column, and at its left the one of the same row.)
                let (edge, next) = if place.1 == 0 { (0, part & 1) } else { (1, part / 2) };
                own = at(&at(&at(edges, edge), list), next);
            }
            likely.add(own);
        }
        let context = at(&CONTEXTS, sum);
        self.further(&mut likely, spot, which, &cells);
        (likely.all.map(|own| clamp(own, spot, self.eights, BORDER)), context)
    }

    /// Goes on until there are two, or nothing is left to look at.
    fn further(&self, likely: &mut Likely, spot: Spot, which: u8, cells: &[Option<Cell>; 8]) {
        for cell in cells.iter().skip(2).flatten() {
            if likely.is_full() {
                return;
            }
            if let Some(list) = cell.from.iter().position(|own| *own == which) {
                likely.add(at(&cell.vectors, list));
            }
        }
        let old = self.old.map(|own| own.get(spot.x, spot.y));
        if let Some(own) = old
            && let Some(list) = own.from.iter().position(|own| *own == which)
        {
            likely.add(at(&own.vectors, list));
        }
        for cell in cells.iter().flatten() {
            if likely.is_full() {
                return;
            }
            self.add_others(likely, which, cell.from, cell.vectors);
        }
        if let Some(own) = old {
            self.add_others(likely, which, own.from, own.vectors);
        }
    }

    /// The two as they are used (`find_best_ref_mvs`): without eighths, where there may be none.
    pub(crate) fn chosen(&self, own: [Vector; 2], spot: Spot, fine: bool) -> [Vector; 2] {
        own.map(|own| {
            let mut own = own;
            if !fine || !is_short(own) {
                for own in [&mut own.y, &mut own.x] {
                    // (An odd one goes to the even one that is nearer to nothing.)
                    *own = own.wrapping_sub(own.signum().wrapping_mul(*own & 1));
                }
            }
            clamp(own, spot, self.eights, CHOSEN_BORDER)
        })
    }
}

/// The two that are likely for a part, once those before it are there (`append_sub8x8_mvs`).
pub(crate) fn for_part(part: usize, before: [Vector; 4], likely: [Vector; 2]) -> [Vector; 2] {
    let [first, second, third, _] = before;
    let mut own = Likely::default();
    match part {
        0 => return likely,
        1 | 2 => own.add(first),
        _ => {
            own.add(third);
            own.add(second);
            own.add(first);
        }
    }
    own.add(likely[0]);
    own.add(likely[1]);
    own.all
}

/// What a frame leaves of its cells for the next.
pub(crate) fn left(cells: &Table<Cell>) -> Result<Table<Old>, crate::Error> {
    let mut own = Table::new(cells.wide, cells.high)?;
    for (to, cell) in own.all.iter_mut().zip(&cells.all) {
        *to = Old { from: cell.from, vectors: cell.vectors };
    }
    debug_assert_eq!(own.all.len(), size(cells.wide).saturating_mul(size(cells.high)));
    Ok(own)
}
