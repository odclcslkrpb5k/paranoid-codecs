//! The filter that goes along lines there are, and takes away what is around them (§7.15).

use crate::frame::Frame;
use crate::predict::Plane;
use crate::tables::{CDEF_DIRECTIONS, CDEF_UV_DIR};
use crate::tile::{Map, at, size};
use crate::{Error, many, part};

/// What is outside of the frame: far more than any sample, and so far from all that it counts nothing. (It counts something only if it is not
/// farther than a strength times 2^10; the least there is of that, by how both are made, is less than three quarters of this.)
const NOTHING: i16 = 1 << 14;
/// All bits that a sample may have; [`NOTHING`] has none of these.
const BITS: i16 = (1 << 12) - 1;
/// How many samples there are around those that are filtered.
const AROUND: usize = 2;

/// Some rows of a plane, after each other.
pub(crate) struct Band<'b> {
    pub(crate) samples: &'b mut [u16],
    pub(crate) stride: usize,
    pub(crate) wide: usize,
    /// How many rows of the plane there are from its first on; there may be more of them than are in the band.
    pub(crate) high: usize,
    /// Two rows of the plane before it and two after it, as they were before the filter, so far from each other; none where there are none.
    pub(crate) apart: usize,
    pub(crate) before: &'b [u16],
    pub(crate) after: &'b [u16],
}

/// Eight rows of a plane (or four), with two above and below and at each side, as they were before the filter.
pub(crate) struct Strip {
    all: Vec<i16>,
    stride: usize,
    rows: usize,
}

impl Strip {
    pub(crate) fn new(plane: &Plane, rows: usize) -> Result<Self, Error> {
        let stride = plane.wide.saturating_add(AROUND * 2);
        let count = stride.saturating_mul(rows.saturating_add(AROUND * 2));
        Ok(Self { all: many(count, NOTHING)?, stride, rows })
    }

    /// Puts samples in a row, or nothing if there are none.
    fn put(row: &mut [i16], wide: usize, from: &[u16]) {
        let to = row.get_mut(AROUND..AROUND.wrapping_add(wide)).unwrap_or_default();
        if from.is_empty() {
            to.fill(NOTHING);
        }
        // (Samples have 12 bits at most.)
        to.iter_mut().zip(from).for_each(|(slot, &v)| *slot = v.cast_signed());
    }

    /// Begins with a band: what is before it is put where the next rows look for it.
    fn begin(&mut self, band: &Band<'_>) {
        let rows = self.all.chunks_exact_mut(self.stride.max(1)).skip(self.rows).take(AROUND);
        for (row, i) in rows.zip(0..AROUND) {
            let from = band.before.get(i.wrapping_mul(band.apart)..).unwrap_or_default();
            Self::put(row, band.wide, from);
        }
    }

    /// Takes the rows of a band from `y` on; the two before those are kept from the last time.
    fn next(&mut self, band: &Band<'_>, y: usize) {
        let kept = self.stride.wrapping_mul(self.rows);
        if let Some((first, last)) = self.all.split_at_mut_checked(kept) {
            let before = self.stride.wrapping_mul(AROUND);
            first.iter_mut().zip(last).take(before).for_each(|(slot, v)| *slot = *v);
        }
        let own = band.samples.len().checked_div(band.stride).unwrap_or(0);
        let rows = self.all.chunks_exact_mut(self.stride.max(1)).skip(AROUND);
        for (row, y) in rows.zip(y..usize::MAX) {
            let from = if y >= band.high {
                &[]
            } else if y < own {
                band.samples.get(y.wrapping_mul(band.stride)..).unwrap_or_default()
            } else {
                let from = y.wrapping_sub(own).wrapping_mul(band.apart);
                band.after.get(from..).unwrap_or_default()
            };
            Self::put(row, band.wide, from);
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
fn direction(plane: &Band<'_>, (x, y): (usize, usize), depth: u8) -> (usize, i32) {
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

/// Whether there is anything to filter along lines.
pub(crate) fn is_any_filtered(map: &Map) -> bool {
    map.lines.iter().any(|&which| which >= 0)
}

/// Filters all of a frame.
pub(crate) fn filter(
    frame: &Frame,
    map: &Map,
    planes: &mut [Plane; 3],
    how: ((bool, bool), u8),
) -> Result<(), Error> {
    if !is_any_filtered(map) {
        return Ok(());
    }
    let mut strips = Vec::new();
    strips.try_reserve_exact(planes.len()).map_err(|_e| Error::OutOfMemory)?;
    for (number, plane) in (0..3).zip(planes.iter()) {
        if !plane.samples.is_empty() {
            strips.push(Strip::new(plane, part(2, number > 0 && how.0.1))?);
        }
    }
    let mut bands = planes.each_mut().map(|plane| {
        let Plane { samples, stride, wide, high, .. } = plane;
        let (stride, wide, high) = (*stride, *wide, *high);
        let is_there = !samples.is_empty();
        is_there.then(|| Band { samples, stride, wide, high, apart: 0, before: &[], after: &[] })
    });
    band((frame, map), &mut bands, &mut strips, (0, map.down), how);
    Ok(())
}

/// Some rows of all planes, which are counted in fours.
pub(crate) fn band(
    (frame, map): (&Frame, &Map),
    bands: &mut [Option<Band<'_>>; 3],
    strips: &mut [Strip],
    (first, last): (u32, u32),
    ((halved_x, halved_y), depth): ((bool, bool), u8),
) {
    let shift = u32::from(depth).wrapping_sub(8);
    let halved = |number: usize| {
        if number > 0 { (u32::from(halved_x), u32::from(halved_y)) } else { (0, 0) }
    };
    for (strip, band) in strips.iter_mut().zip(bands.iter().flatten()) {
        strip.begin(band);
    }
    for row in (first..last).step_by(2) {
        let top = size(row.wrapping_sub(first)).wrapping_mul(4);
        for (number, (strip, band)) in (0..3).zip(strips.iter_mut().zip(bands.iter().flatten())) {
            strip.next(band, top.wrapping_shr(halved(number).1));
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
            let place = (size(col).wrapping_mul(4), top);
            // (Light may be filtered already in this strip only before this place, not here.)
            let Some(light) = &bands[0] else { return };
            let (way, much) = direction(light, place, depth);
            let planes = strips.iter().zip(bands.iter_mut().flatten());
            for (number, (strip, plane)) in (0..3).zip(planes) {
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
    band: &mut Band<'_>,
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
    let from = y.wrapping_mul(band.stride).wrapping_add(x);
    let mut rows = band.samples.get_mut(from..).unwrap_or_default().chunks_mut(band.stride.max(1));
    let first = AROUND.wrapping_mul(strip.stride).wrapping_add(x).wrapping_add(AROUND);
    let is_bound = along > 0 && across > 0;
    // Two rows of eight at once, or four of four.
    for i in (0..strip.rows).step_by(if W == 8 { 2 } else { 4 }) {
        let place = first.wrapping_add(i.wrapping_mul(strip.stride));
        let some = Near::<W> { all: &strip.all, stride: strip.stride, place };
        let made =
            if is_bound { made::<W, true>(&some, counts) } else { made::<W, false>(&some, counts) };
        for (own, row) in made.as_chunks::<W>().0.iter().zip(rows.by_ref()) {
            if let Some(row) = row.first_chunk_mut::<W>() {
                *row = own.map(i16::cast_unsigned);
            }
        }
    }
}

/// How many samples are filtered at once: a compiler makes better vectors of so many than of the eight of a row.
const LANES: usize = 16;

/// Samples of some rows, `W` of each.
struct Near<'s, const W: usize> {
    all: &'s [i16],
    stride: usize,
    place: usize,
}

impl<const W: usize> Near<'_, W> {
    /// Those that are so far from them.
    #[inline]
    fn at(&self, far: isize) -> [i16; LANES] {
        let mut out = [NOTHING; LANES];
        let mut place = self.place.wrapping_add_signed(far);
        for slots in out.as_chunks_mut::<W>().0 {
            if let Some(own) = self.all.get(place..).and_then(<[i16]>::first_chunk::<W>) {
                *slots = *own;
            }
            place = place.wrapping_add(self.stride);
        }
        out
    }
}

/// What samples are made; `BOUND`: they are to be within the least and the most of those that are looked at.
fn made<const W: usize, const BOUND: bool>(some: &Near<'_, W>, counts: &[Count]) -> [i16; LANES] {
    let own = some.at(0);
    let (mut sums, mut least, mut most) = ([0i16; LANES], own, own);
    for count in counts {
        let Count { much, strength, less, .. } = *count;
        for line in [some.at(count.far), some.at(count.far.wrapping_neg())] {
            for ((sum, &own), &v) in sums.iter_mut().zip(&own).zip(&line) {
                let far = v.wrapping_sub(own);
                let size = far.wrapping_abs();
                let part = strength.wrapping_sub(size.wrapping_shr(less)).max(0).min(size);
                // (All bits of it are those of the sign, and so it is made less than 0 or not.)
                let sign = far.wrapping_shr(15);
                let part = (part ^ sign).wrapping_sub(sign);
                *sum = sum.wrapping_add(part.wrapping_mul(much));
            }
            if BOUND {
                least.iter_mut().zip(&line).for_each(|(least, &v)| *least = (*least).min(v));
                // (Of `NOTHING` no bit is left.)
                most.iter_mut().zip(&line).for_each(|(most, &v)| *most = (*most).max(v & BITS));
            }
        }
    }
    let mut out = own;
    for (slot, &sum) in out.iter_mut().zip(&sums) {
        // (Rounded from nothing, both ways.)
        let v = sum.wrapping_add(8).wrapping_add(sum.wrapping_shr(15)).wrapping_shr(4);
        *slot = slot.wrapping_add(v);
    }
    if BOUND {
        for (slot, (&least, &most)) in out.iter_mut().zip(least.iter().zip(&most)) {
            *slot = (*slot).max(least).min(most);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use crate::frame::tests::{read, sequence};
    use crate::refs::Known8;
    use crate::tile::Map;

    #[test]
    fn squares_are_filtered_as_each_says() {
        let mut sequence = sequence();
        (sequence.cdef, sequence.most) = (true, (64, 64));
        // Two ways: the first does nothing, and the second is strong.
        let text = "0 2:0 1 0 0 0 0 1 8:50 0 0 0 0 0 0 6:0 6:0 3:0 0 2:0 2:1 4:0 2:0 4:0 2:0 4:9 2:3 4:9 2:3 0 0";
        let (frame, _) = read(text, &sequence, &mut Known8::default()).unwrap();
        for (which, changes) in [(-1, false), (0, false), (1, true)] {
            let mut map = Map::new(&frame, &sequence, None).unwrap();
            map.lines.fill(which);
            let mut planes = crate::blank(sequence.format, &map).unwrap();
            // Flat, but for a sample here and there.
            for plane in &mut planes {
                plane.samples.iter_mut().step_by(37).for_each(|v| *v = 131);
            }
            let before = planes.each_ref().map(|own| own.samples.clone());
            super::filter(&frame, &map, &mut planes, (sequence.format.halved, 8)).unwrap();
            let after = planes.each_ref().map(|own| own.samples.clone());
            for (before, after) in before.iter().zip(&after) {
                assert_eq!(before != after, changes, "{which}");
            }
        }
    }
}
