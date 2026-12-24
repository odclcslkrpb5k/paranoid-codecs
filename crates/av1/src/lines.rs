//! The filter that goes along lines there are, and takes away what is around them (§7.15).
#![expect(clippy::similar_names, reason = "a place in a plane")]

use crate::frame::Frame;
use crate::predict::Plane;
use crate::tables::{CDEF_DIRECTIONS, CDEF_UV_DIR};
use crate::tile::{Map, at, size};
use crate::{Error, many};

/// What is outside of the frame.
const NOTHING: u16 = u16::MAX;
/// How many samples there are around those that are filtered.
const AROUND: usize = 2;

/// Eight rows of a plane (or four), with two above and below and at each side, as they were before the filter.
struct Strip {
    all: Vec<u16>,
    stride: usize,
    rows: usize,
}

impl Strip {
    fn new(plane: &Plane, rows: usize) -> Result<Self, Error> {
        let stride = plane.wide.saturating_add(AROUND * 2);
        let count = stride.saturating_mul(rows.saturating_add(AROUND * 2));
        Ok(Self { all: many(count, NOTHING)?, stride, rows })
    }

    /// Takes the rows from `y` on; those before it are kept from the last time.
    fn next(&mut self, plane: &Plane, y: usize) {
        let kept = self.stride.wrapping_mul(self.rows);
        let end = kept.wrapping_add(self.stride.wrapping_mul(AROUND * 2));
        // (The first two of these, and two rows after the strip, were read already, before they were filtered.)
        if let Some((first, last)) = self.all.split_at_mut_checked(kept) {
            first
                .iter_mut()
                .zip(last)
                .take(end.wrapping_sub(kept))
                .for_each(|(slot, v)| *slot = *v);
        }
        for (i, row) in
            (0..usize::MAX).zip(self.all.chunks_exact_mut(self.stride.max(1))).skip(AROUND)
        {
            let y = y.wrapping_add(i).wrapping_sub(AROUND);
            let to = row.get_mut(AROUND..AROUND.wrapping_add(plane.wide)).unwrap_or_default();
            if y >= plane.high {
                to.fill(NOTHING);
                continue;
            }
            let from = y.wrapping_mul(plane.stride);
            let own = plane.samples.get(from..).unwrap_or_default();
            to.iter_mut().zip(own).for_each(|(slot, &v)| *slot = v);
        }
    }
}

/// `constrain`: how much of a difference counts.
fn part(far: i32, strength: i32, shift: u32) -> i32 {
    let size = far.wrapping_abs();
    let much = strength.wrapping_sub(size.wrapping_shr(shift)).max(0).min(size);
    if far < 0 { much.wrapping_neg() } else { much }
}

/// §7.15.2: which way lines go in eight by eight samples, and how much they are that.
fn direction(plane: &Plane, (x, y): (usize, usize), depth: u8) -> (usize, i32) {
    /// What a sum of so many squares is multiplied by, to be as of eight.
    const PARTS: [i32; 9] = [0, 840, 420, 280, 210, 168, 140, 120, 105];
    let mut sums = [[0i32; 15]; 8];
    let shift = u32::from(depth).wrapping_sub(8);
    for i in 0..8usize {
        for j in 0..8usize {
            let v = plane.sample(x.wrapping_add(j), y.wrapping_add(i)).wrapping_shr(shift);
            let v = i32::from(v).wrapping_sub(128);
            let places = [
                i.wrapping_add(j),
                i.wrapping_add(j / 2),
                i,
                i.wrapping_add(3).wrapping_sub(j / 2),
                i.wrapping_add(7).wrapping_sub(j),
                j.wrapping_add(3).wrapping_sub(i / 2),
                j,
                j.wrapping_add(i / 2),
            ];
            for (own, place) in sums.iter_mut().zip(places) {
                if let Some(slot) = own.get_mut(place) {
                    *slot = slot.wrapping_add(v);
                }
            }
        }
    }
    let mut much = [0i32; 8];
    for (which, (slot, sums)) in (0..8usize).zip(much.iter_mut().zip(&sums)) {
        let square = |i: usize| at::<i32>(sums, i).wrapping_mul(at(sums, i));
        *slot = match which {
            2 | 6 => (0..8).fold(0i32, |sum, i| sum.wrapping_add(square(i))).wrapping_mul(105),
            0 | 4 => (0..7).fold(square(7).wrapping_mul(105), |sum, i| {
                let two = square(i).wrapping_add(square(14usize.wrapping_sub(i)));
                sum.wrapping_add(two.wrapping_mul(at(&PARTS, i.wrapping_add(1))))
            }),
            _ => {
                let middle =
                    (3..8).fold(0i32, |sum, i| sum.wrapping_add(square(i))).wrapping_mul(105);
                (0..3).fold(middle, |sum, i| {
                    let two = square(i).wrapping_add(square(10usize.wrapping_sub(i)));
                    sum.wrapping_add(
                        two.wrapping_mul(at(&PARTS, i.wrapping_mul(2).wrapping_add(2))),
                    )
                })
            }
        };
    }
    let mut best = 0usize;
    for (i, &own) in (0..8usize).zip(&much) {
        if own > at(&much, best) {
            best = i;
        }
    }
    let most = at::<i32>(&much, best).max(0);
    let across = at::<i32>(&much, best.wrapping_add(4) & 7);
    (best, most.wrapping_sub(across).wrapping_shr(10))
}

pub(crate) fn filter(
    frame: &Frame,
    map: &Map,
    planes: &mut [Plane; 3],
    (halved_x, halved_y): (bool, bool),
    depth: u8,
) -> Result<(), Error> {
    if map.lines.iter().all(|&which| which < 0) {
        return Ok(());
    }
    let shift = u32::from(depth).wrapping_sub(8);
    let halved = |number: usize| {
        if number > 0 { (u32::from(halved_x), u32::from(halved_y)) } else { (0, 0) }
    };
    let mut strips = Vec::new();
    strips.try_reserve_exact(3).map_err(|_e| Error::OutOfMemory)?;
    for (number, plane) in (0..3).zip(planes.iter()).filter(|(_, plane)| !plane.samples.is_empty())
    {
        strips.push(Strip::new(plane, 8usize.wrapping_shr(halved(number).1))?);
    }
    for row in (0..map.down).step_by(2) {
        for (number, (strip, plane)) in (0..3).zip(strips.iter_mut().zip(planes.iter())) {
            strip.next(plane, size(row).wrapping_mul(4).wrapping_shr(halved(number).1));
        }
        for col in (0..map.across).step_by(2) {
            let which = (row / 16).wrapping_mul(map.lines_across).wrapping_add(col / 16);
            let Ok(which) = usize::try_from(at::<i8>(&map.lines, size(which))) else { continue };
            let skip = |row: u32, col: u32| map.cell(row, col).skip;
            let (below, after) = (row.wrapping_add(1), col.wrapping_add(1));
            if skip(row, col) && skip(below, col) && skip(row, after) && skip(below, after) {
                continue;
            }
            let strengths = (at(&frame.lines.light, which), at(&frame.lines.colour, which));
            if strengths == ((0, 0), (0, 0)) {
                continue;
            }
            let place = (size(col).wrapping_mul(4), size(row).wrapping_mul(4));
            // (Light may be filtered already in this strip only before this place, not here.)
            let (way, much) = direction(&planes[0], place, depth);
            for (number, (strip, plane)) in (0..3).zip(strips.iter().zip(planes.iter_mut())) {
                let (along, across) = if number == 0 { strengths.0 } else { strengths.1 };
                let (x, y) = halved(number);
                let mut along = i32::from(along).wrapping_shl(shift);
                let across = i32::from(across).wrapping_shl(shift);
                let mut damping = u32::from(frame.lines.damping).wrapping_add(shift);
                let mut own_way = way;
                if number == 0 {
                    // Where there is hardly a line there is less to do.
                    let line =
                        much.wrapping_shr(6).checked_ilog2().unwrap_or(0).min(12).cast_signed();
                    let less =
                        along.wrapping_mul(line.wrapping_add(4)).wrapping_add(8).wrapping_shr(4);
                    own_way = if along == 0 { 0 } else { way };
                    along = if much == 0 { 0 } else { less };
                } else {
                    damping = damping.wrapping_sub(1);
                    let ways = CDEF_UV_DIR
                        .get(usize::from(halved_x))
                        .and_then(|own| own.get(usize::from(halved_y)));
                    own_way = if along == 0 {
                        0
                    } else {
                        ways.map_or(way, |ways| usize::from(at(ways, own_way)))
                    };
                }
                if along == 0 && across == 0 {
                    continue;
                }
                let from = (place.0.wrapping_shr(x), place.1.wrapping_shr(y));
                square(
                    strip,
                    plane,
                    from,
                    8usize.wrapping_shr(x),
                    (along, across, damping, own_way, shift),
                );
            }
        }
    }
    Ok(())
}

/// §7.15.3.
fn square(
    strip: &Strip,
    plane: &mut Plane,
    (x, y): (usize, usize),
    wide: usize,
    (along, across, damping, way, shift): (i32, i32, u32, usize, u32),
) {
    // What the two next samples on a line count, and the two on lines at the sides of it.
    let near = if along.wrapping_shr(shift) & 1 == 1 { [3, 3] } else { [4, 2i32] };
    let less = |strength: i32| damping.saturating_sub(strength.checked_ilog2().unwrap_or(0));
    let (along_less, across_less) = (less(along), less(across));
    let far = |way: usize, k: usize| {
        let [down, over] =
            CDEF_DIRECTIONS.get(way & 7).and_then(|own| own.get(k)).copied().unwrap_or_default();
        isize::from(down).wrapping_mul(strip.stride.cast_signed()).wrapping_add(over.into())
    };
    let steps =
        [0, 1].map(|k| (far(way, k), far(way.wrapping_add(6), k), far(way.wrapping_add(2), k)));
    for (i, row) in (0..strip.rows).zip(plane.rows(x, y, wide)) {
        let from =
            i.wrapping_add(AROUND).wrapping_mul(strip.stride).wrapping_add(x).wrapping_add(AROUND);
        for (j, slot) in (0..usize::MAX).zip(row) {
            let place = from.wrapping_add(j);
            let own = i32::from(at::<u16>(&strip.all, place));
            let (mut sum, mut least, mut most) = (0i32, own, own);
            let mut add = |far: isize, much: i32, strength: i32, less: u32| {
                for place in
                    [place.wrapping_add_signed(far), place.wrapping_add_signed(far.wrapping_neg())]
                {
                    let v: u16 = at(&strip.all, place);
                    if v != NOTHING {
                        let v = i32::from(v);
                        (least, most) = (least.min(v), most.max(v));
                        if strength > 0 {
                            sum = sum.wrapping_add(
                                part(v.wrapping_sub(own), strength, less).wrapping_mul(much),
                            );
                        }
                    }
                }
            };
            for (&(line, before, after), (much, less)) in
                steps.iter().zip(near.into_iter().zip([2, 1]))
            {
                add(line, much, along, along_less);
                add(before, less, across, across_less);
                add(after, less, across, across_less);
            }
            let v = sum.wrapping_add(8).wrapping_sub((sum < 0).into()).wrapping_shr(4);
            *slot = u16::try_from(own.wrapping_add(v).max(least).min(most)).unwrap_or(0);
        }
    }
}
