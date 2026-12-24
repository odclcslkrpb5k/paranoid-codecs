//! The filter that goes along lines there are, and takes away what is around them (§7.15).
#![expect(clippy::similar_names, reason = "a place in a plane")]

use crate::frame::Frame;
use crate::predict::Plane;
use crate::tables::{CDEF_DIRECTIONS, CDEF_UV_DIR};
use crate::tile::{Map, at, size};
use crate::{Error, many};

/// What is outside of the frame: far more than any sample, and so far from all that it counts nothing.
const NOTHING: i16 = 30_000;
/// How many samples there are around those that are filtered.
const AROUND: usize = 2;

/// Eight rows of a plane (or four), with two above and below and at each side, as they were before the filter.
struct Strip {
    all: Vec<i16>,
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
            // (Samples have 12 bits at most.)
            to.iter_mut().zip(own).for_each(|(slot, &v)| *slot = v.cast_signed());
        }
    }
}

/// Adds some numbers to those from a place on.
fn add_at<const N: usize>(sums: &mut [i16; 16], from: usize, all: [i16; N]) {
    if let Some(own) = sums.get_mut(from..).and_then(<[i16]>::first_chunk_mut::<N>) {
        own.iter_mut().zip(all).for_each(|(slot, v)| *slot = slot.wrapping_add(v));
    }
}

/// §7.15.2: which way lines go in eight by eight samples, and how much they are that.
fn direction(plane: &Plane, (x, y): (usize, usize), depth: u8) -> (usize, i32) {
    /// What a sum of so many squares is multiplied by, to be as of eight.
    const PARTS: [i32; 9] = [0, 840, 420, 280, 210, 168, 140, 120, 105];
    // Sums along each way there is a line: a row is added to all of a kind at once, each time a place or half a place on.
    let mut sums = [[0i16; 16]; 8];
    let shift = u32::from(depth).wrapping_sub(8);
    for i in 0..8usize {
        let from = y.wrapping_add(i).wrapping_mul(plane.stride).wrapping_add(x);
        let row = plane.samples.get(from..).and_then(<[u16]>::first_chunk::<8>);
        let row = row.copied().unwrap_or_default();
        let row = row.map(|v| v.wrapping_shr(shift).cast_signed().wrapping_sub(128));
        let (mut back, mut pairs) = (row, [0i16; 4]);
        back.reverse();
        for (slot, two) in pairs.iter_mut().zip(row.as_chunks::<2>().0) {
            *slot = two[0].wrapping_add(two[1]);
        }
        let mut pairs_back = pairs;
        pairs_back.reverse();
        let all = row.iter().fold(0i16, |sum, &v| sum.wrapping_add(v));
        let half = i / 2;
        add_at(&mut sums[0], i, row);
        add_at(&mut sums[1], i, pairs);
        add_at(&mut sums[2], i, [all]);
        add_at(&mut sums[3], i, pairs_back);
        add_at(&mut sums[4], i, back);
        add_at(&mut sums[5], 3usize.wrapping_sub(half), row);
        add_at(&mut sums[6], 0, row);
        add_at(&mut sums[7], half, row);
    }
    let mut much = [0i32; 8];
    for (which, (slot, sums)) in (0..8usize).zip(much.iter_mut().zip(&sums)) {
        let square = |i: usize| {
            let v = i32::from(at::<i16>(sums, i));
            v.wrapping_mul(v)
        };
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
                let how = (along, across, damping, own_way, shift);
                if x == 0 {
                    square::<8>(strip, plane, from, how);
                } else {
                    square::<4>(strip, plane, from, how);
                }
            }
        }
    }
    Ok(())
}

/// How samples at some places count.
#[derive(Clone, Copy)]
struct Count {
    /// How far from each sample they are.
    far: isize,
    much: i16,
    strength: i16,
    /// By how much less differences count, as a power of two.
    less: u32,
}

/// §7.15.3: `W` samples of each row.
fn square<const W: usize>(
    strip: &Strip,
    plane: &mut Plane,
    (x, y): (usize, usize),
    (along, across, damping, way, shift): (i32, i32, u32, usize, u32),
) {
    // What the two next samples on a line count, and the two on lines at the sides of it.
    let near = if along.wrapping_shr(shift) & 1 == 1 { [3, 3] } else { [4, 2i16] };
    let less = |strength: i32| damping.saturating_sub(strength.checked_ilog2().unwrap_or(0));
    let (along_less, across_less) = (less(along), less(across));
    let far = |way: usize, k: usize| {
        let [down, over] =
            CDEF_DIRECTIONS.get(way & 7).and_then(|own| own.get(k)).copied().unwrap_or_default();
        isize::from(down).wrapping_mul(strip.stride.cast_signed()).wrapping_add(over.into())
    };
    let small = |strength: i32| i16::try_from(strength).unwrap_or(0);
    let on_line = |k: usize, much: i16| Count {
        far: far(way, k),
        much,
        strength: small(along),
        less: along_less,
    };
    let beside = |way: usize, k: usize, much: i16| Count {
        far: far(way, k),
        much,
        strength: small(across),
        less: across_less,
    };
    let (before, after) = (way.wrapping_add(6), way.wrapping_add(2));
    let counts = [
        on_line(0, near[0]),
        on_line(1, near[1]),
        beside(before, 0, 2),
        beside(before, 1, 1),
        beside(after, 0, 2),
        beside(after, 1, 1),
    ];
    // (Where one of the two does nothing its samples need not be looked at: what is made of the others is never out of
    // their bounds.)
    let used = match (along > 0, across > 0) {
        (true, false) => 0..2,
        (false, _) => 2..6,
        _ => 0..6,
    };
    let counts = counts.get(used).unwrap_or_default();
    for (i, row) in (0..strip.rows).zip(plane.rows(x, y, W)) {
        let place =
            i.wrapping_add(AROUND).wrapping_mul(strip.stride).wrapping_add(x).wrapping_add(AROUND);
        let line = |far: isize| -> [i16; W] {
            let from = strip.all.get(place.wrapping_add_signed(far)..).unwrap_or_default();
            from.first_chunk().copied().unwrap_or([NOTHING; W])
        };
        let own = line(0);
        let (mut sums, mut least, mut most) = ([0i16; W], own, own);
        for count in counts {
            for line in [line(count.far), line(count.far.wrapping_neg())] {
                for ((sum, &own), &v) in sums.iter_mut().zip(&own).zip(&line) {
                    let far = v.wrapping_sub(own);
                    let size = far.wrapping_abs();
                    let much = count.strength.wrapping_sub(size.wrapping_shr(count.less));
                    let much = much.max(0).min(size);
                    let much = if far < 0 { much.wrapping_neg() } else { much };
                    *sum = sum.wrapping_add(much.wrapping_mul(count.much));
                }
                least.iter_mut().zip(&line).for_each(|(least, &v)| *least = (*least).min(v));
                for ((most, &own), &v) in most.iter_mut().zip(&own).zip(&line) {
                    *most = (*most).max(if v == NOTHING { own } else { v });
                }
            }
        }
        let bounds = least.iter().zip(&most);
        for (((slot, &own), &sum), (&least, &most)) in
            row.iter_mut().zip(&own).zip(&sums).zip(bounds)
        {
            // (Rounded from nothing, both ways.)
            let v = sum.wrapping_add(8).wrapping_add(sum.wrapping_shr(15)).wrapping_shr(4);
            *slot = own.wrapping_add(v).max(least).min(most).cast_unsigned();
        }
    }
}
