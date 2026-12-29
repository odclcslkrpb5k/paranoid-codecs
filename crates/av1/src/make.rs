//! What makes the samples of blocks that were read: everything of a tile that touches its planes is here, and in `copy` and `inter`.

#![expect(clippy::similar_names, reason = "a place in a plane")]

use crate::frame::Frame;
use crate::inter::Room;
use crate::predict::{Around, LIGHT, Plane, Way, from_light, intra};
use crate::record::Read;
use crate::sequence::Sequence;
use crate::tile::{Block, DC_PRED, FROM_LIGHT, Map, Past, at, size, tx_fours, tx_log2};
use crate::transform::Numbers;
use crate::{Error, many};

/// A transform of a block that is predicted from the frame itself.
#[derive(Clone, Copy)]
pub(crate) struct Piece {
    pub(crate) plane: usize,
    /// Which column and row it begins with, in fours of samples of its plane.
    pub(crate) place: (u32, u32),
    pub(crate) tx: u8,
    /// Whether the samples past its corners are there already.
    pub(crate) above_right: bool,
    pub(crate) below_left: bool,
}

/// Memory that samples are made with, which can be used again for another frame.
#[derive(Default)]
pub(crate) struct Hands {
    room: Option<Room>,
    numbers: Option<Numbers>,
    light: Vec<u16>,
}

/// By what samples are made, and room for them on the way.
pub(crate) struct Maker<'t> {
    pub(crate) frame: &'t Frame,
    pub(crate) sequence: &'t Sequence,
    pub(crate) past: &'t Past<'t>,
    pub(crate) room: Option<Room>,
    /// A transform's numbers: all are 0 between two.
    numbers: Numbers,
    /// Room for the light that colours follow: [`LIGHT`].
    light: Vec<u16>,
    /// Where light that is there ends, in a block whose colours are from it.
    ends: (usize, usize),
}

impl<'t> Maker<'t> {
    pub(crate) fn new(
        (frame, sequence): (&'t Frame, &'t Sequence),
        past: &'t Past<'t>,
        hands: Hands,
    ) -> Result<Self, Error> {
        let room = match hands.room {
            None if frame.uses.is_some() => Some(Room::new()?),
            own => own,
        };
        let numbers = hands.numbers.map_or_else(Numbers::new, Ok)?;
        let light = if hands.light.is_empty() { many(LIGHT, 0)? } else { hands.light };
        Ok(Self { frame, sequence, past, room, numbers, light, ends: (0, 0) })
    }

    /// Its memory, for another.
    pub(crate) fn hands(self) -> Hands {
        Hands { room: self.room, numbers: Some(self.numbers), light: self.light }
    }

    /// Whether a plane has half the columns, and half the rows, as numbers to shift by.
    pub(crate) fn halved(&self, plane: usize) -> (u32, u32) {
        self.sequence.halved(plane)
    }

    /// Makes the blocks that were read, in their order. `map` is of all that were read until now, or of more.
    pub(crate) fn make(&mut self, (map, planes): (&Map, &mut [Plane; 3]), read: Read<'_>) {
        read.each(|own, mut parts| {
            if own.copied {
                if self.frame.uses.is_none() {
                    self.copy(planes, own);
                } else {
                    self.predict_between((map, planes), own);
                }
            }
            for part in parts.all {
                let piece = part.piece;
                if part.is_predicted {
                    self.predict((map, planes), own, piece, parts.indices);
                }
                if let Some(rest) = part.rest {
                    parts.numbers(rest.count, &mut self.numbers.all);
                    self.numbers.reach = (rest.reach.0.into(), rest.reach.1.into());
                    self.add(planes, (piece.plane, piece.place), (piece.tx, rest.kind, own.exact));
                }
            }
        });
    }

    /// Adds what a transform's numbers make to the samples it is of; `tx` with its kind, and whether it is exact.
    fn add(
        &mut self,
        planes: &mut [Plane; 3],
        (plane, (col, row)): (usize, (u32, u32)),
        tx: (u8, u8, bool),
    ) {
        let Some(plane) = planes.get_mut(plane) else { return };
        let stride = plane.stride;
        let out = plane.from(size(col).wrapping_mul(4), size(row).wrapping_mul(4));
        self.numbers.add(tx, out, stride, self.sequence.format.depth);
    }

    /// Predicts a transform's samples from those of the frame itself around it, or takes them from a palette.
    fn predict(
        &mut self,
        (map, planes): (&Map, &mut [Plane; 3]),
        own: &Block,
        piece: Piece,
        indices: [&[u8]; 2],
    ) {
        let Piece { plane, place: (col, row), tx, above_right, below_left } = piece;
        let (wide, high) = tx_fours(tx);
        let halved = self.halved(plane);
        let first = (own.col.wrapping_shr(halved.0), own.row.wrapping_shr(halved.1));
        let place = (size(col).wrapping_mul(4), size(row).wrapping_mul(4));
        let (wide_log2, high_log2) = tx_log2(tx);
        let sides = (wide_log2.wrapping_add(2), high_log2.wrapping_add(2));
        let depth = self.sequence.format.depth;
        let colour = plane > 0;
        if at(&own.palettes, usize::from(colour)) > 0 {
            let colours = own.colours.get(plane).copied().unwrap_or_default();
            let map = indices.get(usize::from(colour)).copied().unwrap_or_default();
            let stride = size(own.wide.wrapping_mul(4).wrapping_shr(halved.0)).max(4);
            let from = |place: u32, first: u32| size(place.wrapping_sub(first)).wrapping_mul(4);
            let (x, y) = (from(col, first.0), from(row, first.1));
            let rows = map.chunks_exact(stride).skip(y);
            let Some(plane) = planes.get_mut(plane) else { return };
            let out = plane
                .rows(place.0, place.1, size(wide).wrapping_mul(4))
                .take(size(high).wrapping_mul(4));
            for (row, own) in out.zip(rows) {
                for (slot, &which) in row.iter_mut().zip(own.get(x..).unwrap_or_default()) {
                    *slot = at(&colours, which);
                }
            }
        } else {
            let lit = colour && own.mode_colour == FROM_LIGHT;
            let (mode, angle) = match (colour, lit) {
                (false, _) => (own.mode, own.angle),
                (_, true) => (DC_PRED, 0),
                _ => (own.mode_colour, own.angle_colour),
            };
            let (left, up) =
                if colour { (own.left_colour, own.up_colour) } else { (own.left, own.up) };
            let around = Around {
                left: left || col > first.0,
                above: up || row > first.1,
                above_right,
                below_left,
            };
            let edges = self.sequence.edge_filter.then(|| self.is_smooth(map, own, colour));
            let way = Way { mode, angle, filter: own.filter.filter(|_| !colour), edges };
            if let Some(plane) = planes.get_mut(plane) {
                intra(plane, place, sides, around, way, depth);
            }
            if lit {
                let much = at(&own.from_light, plane.wrapping_sub(1));
                let [light, first, second] = planes;
                let plane = if plane == 1 { first } else { second };
                from_light(
                    (light, plane),
                    place,
                    sides,
                    (halved, self.ends),
                    (much, depth, &mut self.light),
                );
            }
        }
        if !colour {
            let end = |place: usize, fours: u32| place.wrapping_add(size(fours).wrapping_mul(4));
            self.ends = (end(place.0, wide), end(place.1, high));
        }
    }

    /// Whether a block next to this one is predicted smoothly (§7.11.2.8).
    fn is_smooth(&self, map: &Map, own: &Block, colour: bool) -> bool {
        let smooth = |row: u32, col: u32| {
            let cell = map.cell(row, col);
            (9..=11).contains(if colour { &cell.mode_colour } else { &cell.mode })
        };
        let (x, y) = self.halved(usize::from(colour));
        let (row, col) = (own.row, own.col);
        // (Of colours that have half the columns or rows: the block that has them.)
        let odd = |place: u32, halved: u32| halved == 1 && place & 1 == 1;
        let even = |place: u32, halved: u32| halved == 1 && place & 1 == 0;
        let (up, left) = if colour { (own.up_colour, own.left_colour) } else { (own.up, own.left) };
        let above = up
            && smooth(
                row.wrapping_sub(1).wrapping_sub(odd(row, y).into()),
                col.wrapping_add(even(col, x).into()),
            );
        above
            || left
                && smooth(
                    row.wrapping_add(even(row, y).into()),
                    col.wrapping_sub(1).wrapping_sub(odd(col, x).into()),
                )
    }
}
