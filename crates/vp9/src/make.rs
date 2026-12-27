//! The samples of a frame, square by square, from what was read of it.

use crate::frame::{Frame, Sample, Shape};
use crate::header::{Header, USED};
use crate::inter::{Room, Spot, View, clamp, scale};
use crate::intra::{self, Place};
use crate::map::{Block, Cell, Column, Table, Vector};
use crate::tile::{between, waves};
use crate::transform::{self, Placed};
use crate::{Error, at, header, many, size};
use std::sync::atomic::AtomicBool;

/// Lines of a plane, one after the other.
pub(crate) struct Plane<T> {
    pub(crate) samples: Vec<T>,
    pub(crate) stride: usize,
}

impl<T: Sample> Plane<T> {
    #[inline]
    pub(crate) fn row(&mut self, x: usize, y: usize, count: usize) -> &mut [T] {
        let from = y.wrapping_mul(self.stride).wrapping_add(x);
        self.samples.get_mut(from..from.saturating_add(count)).unwrap_or_default()
    }

    #[inline]
    pub(crate) fn line(&self, x: usize, y: usize, count: usize) -> &[T] {
        let from = y.wrapping_mul(self.stride).wrapping_add(x);
        self.samples.get(from..from.saturating_add(count)).unwrap_or_default()
    }
}

/// All that a frame is made from.
pub(crate) struct Whole<'a> {
    pub(crate) head: &'a Header,
    pub(crate) shape: Shape,
    pub(crate) cells: &'a Table<Cell>,
    pub(crate) columns: &'a [Column],
    /// The frames that it is made of.
    pub(crate) frames: [Option<&'a Frame>; USED],
    /// Nothing of it is missing.
    pub(crate) is_all: bool,
    pub(crate) stop: &'a AtomicBool,
}

/// So many lines of the row above are with a row: as many as the filter of the edge between them looks at.
pub(crate) const ABOVE: usize = 8;
/// The side of the squares that a frame is made in.
pub(crate) const SQUARE: u32 = 64;

/// Room for what is made.
pub(crate) struct Maker<T> {
    /// A row of squares, with some lines of the one above it.
    pub(crate) planes: [Plane<T>; 3],
    room: Room<T>,
}

/// A square of 64, and where it is in the frame, in samples of light.
#[derive(Clone, Copy)]
struct Corner {
    x: u32,
    y: u32,
    /// Where its column of tiles begins.
    from: u32,
}

impl<T: Sample> Maker<T> {
    pub(crate) fn new(shape: &Shape) -> Result<Self, Error> {
        let one = |plane: usize| {
            let (x_by, y_by) = shape.format.shifts(plane);
            let stride = size(shape.squares().0.wrapping_mul(SQUARE).wrapping_shr(x_by));
            let lines = size(SQUARE.wrapping_shr(y_by));
            let count = lines.wrapping_add(ABOVE).checked_mul(stride).ok_or(Error::OutOfMemory)?;
            Ok::<_, Error>(Plane { samples: many(count, T::default())?, stride })
        };
        Ok(Self { planes: [one(0)?, one(1)?, one(2)?], room: Room::new()? })
    }

    /// Makes a square of the frame.
    pub(crate) fn square(&mut self, whole: &Whole<'_>, col: u32, row: u32) {
        let left = col.wrapping_mul(8);
        let own = whole.columns.iter().find(|own| (own.from..own.to).contains(&left));
        let corner = |from: u32| Corner {
            x: col.wrapping_mul(SQUARE),
            y: row.wrapping_mul(SQUARE),
            from: from.wrapping_mul(8),
        };
        if !whole.is_all {
            self.missing(whole, corner(0));
        }
        let Some(own) = own else { return };
        let Some((from, to)) = between(own, col, row) else { return };
        let works = &own.works;
        let mut counts = works.counts.get(from.counts..to.counts).unwrap_or_default().iter();
        let mut numbers = works.numbers.get(from.numbers..to.numbers).unwrap_or_default();
        let mut next = || {
            let count = usize::from(*counts.next()?);
            let (own, rest) = numbers.split_at_checked(count)?;
            numbers = rest;
            Some(own)
        };
        for block in works.blocks.get(from.blocks..to.blocks).unwrap_or_default() {
            self.block(whole, corner(own.from), block, &mut next);
        }
    }

    /// Puts what another frame has in the place of a square, or the middle of all levels.
    fn missing(&mut self, whole: &Whole<'_>, corner: Corner) {
        let spare = whole.frames[0].filter(|own| own.shape.is_like(&whole.shape));
        let spare = spare.and_then(|own| T::planes(&own.planes));
        let middle = T::cut(whole.shape.most().wrapping_shr(1).wrapping_add(1));
        for (number, plane) in (0usize..).zip(&mut self.planes) {
            let (x_by, y_by) = whole.shape.format.shifts(number);
            let (wide, high) = whole.shape.plane(number);
            let (x, y) = (size(corner.x.wrapping_shr(x_by)), size(corner.y.wrapping_shr(y_by)));
            let (across, down) = (SQUARE.wrapping_shr(x_by), SQUARE.wrapping_shr(y_by));
            let from = spare.and_then(|own| own.get(number)).map_or(&[][..], Vec::as_slice);
            for line in 0..size(down) {
                let to = plane.row(x, line.wrapping_add(ABOVE), size(across));
                to.fill(middle);
                let line = y.wrapping_add(line);
                let first = line.wrapping_mul(wide).wrapping_add(x);
                let count = size(across).min(wide.saturating_sub(x));
                let own = from.get(first..first.wrapping_add(count)).filter(|_| line < high);
                to.iter_mut().zip(own.unwrap_or_default()).for_each(|(to, own)| *to = *own);
            }
        }
    }

    fn block<'n>(
        &mut self,
        whole: &Whole<'_>,
        corner: Corner,
        block: &Block,
        next: &mut impl FnMut() -> Option<&'n [Placed]>,
    ) {
        let is_other = block.from[0] > 0;
        let (wide, high) = block.size.eights();
        let (all_wide, all_high) = whole.shape.eights();
        let most = whole.shape.most();
        let middle = most.wrapping_shr(1).wrapping_add(1);
        let is_exact = whole.head.is_exact();
        for (number, plane) in (0usize..).zip(&mut self.planes) {
            let (x_by, y_by) = whole.shape.format.shifts(number);
            let part = |own: u32, by: u32| size(own.wrapping_mul(8).wrapping_shr(by));
            // Where it is in the row of squares, and how far the frame goes from there.
            let x = part(corner.x.wrapping_shr(3).wrapping_add(block.x.into()), x_by);
            let y = part(block.y.into(), y_by);
            let top = size(corner.y.wrapping_shr(y_by));
            let rest = (
                part(all_wide, x_by).saturating_sub(x),
                part(all_high, y_by).saturating_sub(top).saturating_sub(y),
            );
            if is_other {
                take(whole, (corner, block), number, (plane, &mut self.room));
                if block.skip {
                    continue;
                }
            }
            let square = if number == 0 { block.squares[0] } else { block.squares[1] };
            let log2 = u32::from(square).wrapping_add(2);
            let side = 1usize.wrapping_shl(log2);
            let (cols, rows) = (part(wide, x_by), part(high, y_by));
            let mut which = 0usize;
            for down in (0..rows).step_by(side) {
                for over in (0..cols).step_by(side) {
                    let own = which;
                    which = which.wrapping_add(1);
                    if down >= rest.1 || over >= rest.0 {
                        continue;
                    }
                    let mode = if number > 0 {
                        block.colours
                    } else if block.size.is_small() {
                        at(&block.modes, own)
                    } else {
                        block.modes[3]
                    };
                    let (x, y) = (x.wrapping_add(over), y.wrapping_add(down));
                    let line = y.wrapping_add(ABOVE);
                    if !is_other {
                        let from = size(corner.from.wrapping_shr(x_by));
                        let place = Place {
                            x,
                            y: line,
                            log2,
                            has_left: x > from,
                            has_above: y > 0 || top > 0,
                            has_more: square == 0 && over.wrapping_add(side) < cols,
                            rest: (rest.0.wrapping_sub(over), rest.1.wrapping_sub(down)),
                        };
                        intra::predict(plane, place, mode, (middle, most));
                    }
                    if block.skip {
                        continue;
                    }
                    let Some(numbers) = next().filter(|own| !own.is_empty()) else { continue };
                    if is_exact {
                        transform::add_exact(numbers, (plane, (x, line)), most);
                    } else {
                        let kind = waves(mode, number, square, is_other);
                        transform::add(numbers, log2, kind, (plane, (x, line)), most);
                    }
                }
            }
        }
    }
}

/// The vector of a part of the colours, of those of light (§8.5.2.1).
fn mean(all: &[Vector; 4], which: usize, halved: (u32, u32)) -> Vector {
    let own = |i: usize| at(all, i);
    let next = which.wrapping_add(1);
    let list = match halved {
        (0, 0) => return own(which),
        (0, _) => [own(which), own(which.wrapping_add(2)), Vector::default(), Vector::default()],
        (_, 0) => [own(which), own(next), Vector::default(), Vector::default()],
        _ => *all,
    };
    let count = if halved == (1, 1) { 4i32 } else { 2 };
    let one = |part: fn(&Vector) -> i16| {
        let sum = list.iter().fold(0i32, |sum, own| sum.wrapping_add(part(own).into()));
        let half = count / 2;
        let sum = if sum < 0 { sum.wrapping_sub(half) } else { sum.wrapping_add(half) };
        i16::try_from(sum.checked_div(count).unwrap_or(0)).unwrap_or(0)
    };
    Vector { y: one(|own| own.y), x: one(|own| own.x) }
}

/// The samples of a block that is made of others.
fn take<T: Sample>(
    whole: &Whole<'_>,
    (corner, block): (Corner, &Block),
    number: usize,
    (plane, room): (&mut Plane<T>, &mut Room<T>),
) {
    let shifts = whole.shape.format.shifts(number);
    let most = whole.shape.most();
    let (wide, high) = block.size.eights();
    let at = (
        corner.x.wrapping_shr(3).wrapping_add(block.x.into()),
        corner.y.wrapping_shr(3).wrapping_add(block.y.into()),
    );
    let part = |own: u32, by: u32| own.wrapping_mul(8).wrapping_shr(by);
    let spot = Spot {
        x: part(at.0, shifts.0),
        y: part(at.1, shifts.1),
        row: size(part(block.y.into(), shifts.1)).wrapping_add(ABOVE),
        wide: size(part(wide, shifts.0)),
        high: size(part(high, shifts.1)),
    };
    for ((from, vectors), is_second) in block.from.iter().zip(&block.vectors).zip([false, true]) {
        let Some(which) = usize::from(*from).checked_sub(1) else { continue };
        let frame = whole.frames.get(which).copied().flatten();
        let frame = frame.filter(|own| header::is_scaled_well(whole.shape.size, own.shape.size));
        let samples = frame.and_then(|own| T::planes(&own.planes)?.get(number));
        let (Some(frame), Some(samples)) = (frame, samples) else { continue };
        let (all_wide, all_high) = frame.shape.plane(number);
        let view = View {
            samples: samples.as_slice(),
            wide: all_wide,
            high: all_high,
            scale: scale(whole.shape.size, frame.shape.size),
        };
        let own = (block.filter, is_second, most);
        let bounds = (at, whole.shape.eights());
        if !block.size.is_small() {
            let by = clamp(vectors[0], block.size, bounds, shifts);
            room.take(&view, (plane, spot), by, own, shifts);
            continue;
        }
        let mut which = 0usize;
        for down in (0..spot.high).step_by(4) {
            for over in (0..spot.wide).step_by(4) {
                let by = clamp(mean(vectors, which, shifts), block.size, bounds, shifts);
                which = which.wrapping_add(1);
                let more = |own: usize| u32::try_from(own).unwrap_or(0);
                let spot = Spot {
                    x: spot.x.wrapping_add(more(over)),
                    y: spot.y.wrapping_add(more(down)),
                    row: spot.row.wrapping_add(down),
                    wide: 4,
                    high: 4,
                };
                room.take(&view, (plane, spot), by, own, shifts);
            }
        }
    }
}
