//! The filter that goes along lines there are, and takes away what is around them (§7.15).

use crate::apart::{add, next, rooms, worth};
use crate::frame::Frame;
use crate::predict::Plane;
use crate::tables::{CDEF_DIRECTIONS, CDEF_UV_DIR};
use crate::tile::{Map, at, size};
use crate::{Error, many, part};
use std::sync::Mutex;

/// What is outside of the frame: far more than any sample, and so far from all that it counts nothing.
const NOTHING: i16 = 30_000;
/// How many samples there are around those that are filtered.
const AROUND: usize = 2;

/// So many fours of rows are one thread's turn: as many as one strength is said for.
const ROWS: u32 = 16;

/// Some rows of a plane, after each other.
struct Band<'b> {
    samples: &'b mut [u16],
    stride: usize,
    wide: usize,
    /// How many rows of the plane there are from its first on; there may be more of them than are in the band.
    high: usize,
    /// Two rows of the plane before it and two after it, as they were before the filter; none where there are none.
    before: &'b [u16],
    after: &'b [u16],
}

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
            let from = band.before.get(i.wrapping_mul(band.wide)..).unwrap_or_default();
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
                let from = y.wrapping_sub(own).wrapping_mul(band.wide);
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

/// Filters a frame, on up to so many threads: some rows need of others only what those were before.
pub(crate) fn filter(
    frame: &Frame,
    map: &Map,
    planes: &mut [Plane; 3],
    (halved, depth): ((bool, bool), u8),
    threads: usize,
) -> Result<(), Error> {
    if map.lines.iter().all(|&which| which < 0) {
        return Ok(());
    }
    let threads = worth(frame, threads);
    let down = |number: usize, fours: u32| part(fours, number > 0 && halved.1);
    let count = planes.iter().take_while(|own| !own.samples.is_empty()).count();
    let mut rooms = rooms(threads, || {
        let mut strips = Vec::new();
        for (number, plane) in (0..3).zip(planes.iter()).take(count) {
            add(&mut strips, Strip::new(plane, down(number, 2))?)?;
        }
        Ok(strips)
    })?;
    // One thread takes all rows at once, and so do more where there is no room for what is between.
    let mut each = ROWS;
    let mut kept = [const { Vec::new() }; 3];
    for (number, (slot, plane)) in (0..3).zip(kept.iter_mut().zip(planes.iter())).take(count) {
        match between(plane, down(number, ROWS)) {
            Ok(own) if rooms.len() > 1 => *slot = own,
            _ => each = map.down.max(1),
        }
    }
    let mut bands = planes.iter_mut().zip(&kept).zip(0..count).map(|((plane, kept), number)| {
        let (rows, stride, wide, high) = (down(number, each), plane.stride, plane.wide, plane.high);
        let two = wide.wrapping_mul(AROUND);
        let all = plane.samples.chunks_mut(stride.wrapping_mul(rows).max(1));
        all.zip(0..usize::MAX).map(move |(samples, i)| {
            // (Of each four that are kept two are before where a band ends, and two after it.)
            let at = |four: usize, last: usize| {
                let from = four.wrapping_mul(2).wrapping_add(last).wrapping_mul(two);
                kept.get(from..from.wrapping_add(two)).unwrap_or_default()
            };
            Band {
                samples,
                stride,
                wide,
                high: high.saturating_sub(i.wrapping_mul(rows)),
                before: i.checked_sub(1).map_or(&[][..], |i| at(i, 0)),
                after: at(i, 1),
            }
        })
    });
    let mut bands = [bands.next(), bands.next(), bands.next()];
    let bands = (0..map.down).step_by(size(each).max(1)).map(|first| {
        let own = bands.each_mut().map(|own| own.as_mut().and_then(Iterator::next));
        (first, own)
    });
    let left = Mutex::new(bands);
    let work = |strips: &mut Vec<Strip>| {
        while let Some((first, mut bands)) = next(&left) {
            let rows = (first, first.saturating_add(each).min(map.down));
            band((frame, map), &mut bands, strips, rows, (halved, depth));
        }
    };
    crate::parallel::run(&mut rooms, work);
    // (All of it, if there was no room for threads.)
    rooms.first_mut().into_iter().for_each(work);
    Ok(())
}

/// Two rows before each place where so many of a plane end, and two after it.
fn between(plane: &Plane, rows: usize) -> Result<Vec<u16>, Error> {
    let count = plane.high.div_ceil(rows.max(1));
    let mut all = many(count.saturating_mul(AROUND * 2).saturating_mul(plane.wide), 0)?;
    for (row, i) in all.chunks_exact_mut(plane.wide.max(1)).zip(0..usize::MAX) {
        let end = (i / (AROUND * 2)).wrapping_add(1).wrapping_mul(rows);
        let y = end.wrapping_add(i % (AROUND * 2)).wrapping_sub(AROUND);
        let own = plane.samples.get(y.wrapping_mul(plane.stride)..).unwrap_or_default();
        row.iter_mut().zip(own).for_each(|(slot, v)| *slot = *v);
    }
    Ok(all)
}

/// Some rows of all planes, which are counted in fours.
fn band(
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
    let rows = band.samples.get_mut(from..).unwrap_or_default().chunks_mut(band.stride.max(1));
    for (i, row) in (0..strip.rows).zip(rows) {
        let row = row.get_mut(..W).unwrap_or_default();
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
            let mut map = Map::new(&frame, &sequence).unwrap();
            map.lines.fill(which);
            let mut planes = crate::blank(sequence.format, &map).unwrap();
            // Flat, but for a sample here and there.
            for plane in &mut planes {
                plane.samples.iter_mut().step_by(37).for_each(|v| *v = 131);
            }
            let before = planes.each_ref().map(|own| own.samples.clone());
            super::filter(&frame, &map, &mut planes, (sequence.format.halved, 8), 1).unwrap();
            let after = planes.each_ref().map(|own| own.samples.clone());
            for (before, after) in before.iter().zip(&after) {
                assert_eq!(before != after, changes, "{which}");
            }
        }
    }
}
