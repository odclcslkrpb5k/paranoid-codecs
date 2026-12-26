//! The filter along the edges of transforms (§7.14).

use crate::apart::{add, next, worth};
use crate::frame::{Edges, Frame};
use crate::predict::Plane;
use crate::refs::Deltas;
use crate::tile::{Cell, Map, at, block_fours, size, tx_log2};
use crate::vectors::{GLOBAL, GLOBAL_GLOBAL};
use crate::{Error, many, part};
use std::sync::Mutex;

/// How far samples may be from each other to be filtered.
#[derive(Clone, Copy)]
struct Limits {
    inner: i32,
    across: i32,
    /// More than this is a line of the picture's own.
    line: i32,
    /// As good as the same.
    flat: i32,
    white: i32,
}

/// What is added to a level for the frame a block is `from` (0 if it is this one) and its mode.
fn by_use(edges: &Edges, deltas: &Deltas, (from, mode): (i8, u8)) -> i32 {
    match usize::try_from(from) {
        Ok(from @ 1..) if edges.by_use => {
            let moved = !matches!(mode, GLOBAL | GLOBAL_GLOBAL);
            let by_mode: i8 = at(&deltas.modes, usize::from(moved));
            i32::from(at(&deltas.refs, from)).wrapping_add(by_mode.into())
        }
        _ => edges.more,
    }
}

/// Only edges of the block itself are filtered: it is of another frame, and nothing was added to that.
fn as_one(cell: Cell, from: i8) -> bool {
    from > 0 && cell.skip
}

/// §7.14.5: how strong the filter is at a cell; `which` is of the four levels.
fn level<const OTHERS: bool>(frame: &Frame, (cell, from): (Cell, i8), which: usize) -> i32 {
    let each = frame.level_changes.is_some_and(|(_, each)| each);
    let change: i8 = at(&cell.levels, if each { which } else { 0 });
    let base = i32::from(at(&frame.edges.levels, which)).wrapping_add(change.into()).clamp(0, 63);
    let own = frame.segments.as_ref().and_then(|all| all.get(usize::from(cell.segment)));
    let own = own.and_then(|own| own.get(which.wrapping_add(1)).copied().flatten());
    let level = base.wrapping_add(own.unwrap_or(0)).clamp(0, 63);
    let more = if OTHERS {
        by_use(&frame.edges, &frame.deltas, (from, cell.mode))
    } else {
        frame.edges.more
    };
    let more = more.wrapping_shl(level.wrapping_shr(5).cast_unsigned());
    level.wrapping_add(more).clamp(0, 63)
}

/// So many fours of rows are one thread's turn at the edges up and down: enough turns for all threads to end at about the
/// same time. A multiple of 2, as two rows of light are one of colours.
const ROWS: u32 = 32;
/// So many fours of columns are one thread's turn at the edges from side to side, which are 256 samples of light: a strip
/// is copied to be filtered, and narrower ones share lines of the processor's memory. A multiple of 2, as above.
const COLS: u32 = 64;

/// What of a plane is filtered: the edges up and down, or (`down`) those from side to side, in some rows and columns, which
/// are counted in fours of samples of light.
#[derive(Clone, Copy)]
struct Part {
    number: usize,
    down: bool,
    rows: (u32, u32),
    cols: (u32, u32),
}

/// Samples of a plane: rows so far from each other; and how many samples of the plane would be before the first.
struct Samples<'s>(&'s mut [u16], usize, usize);

/// What it is all for.
#[derive(Clone, Copy)]
struct Whole<'w> {
    frame: &'w Frame,
    map: &'w Map,
    halved: (bool, bool),
    depth: u8,
}

pub(crate) fn filter(
    frame: &Frame,
    map: &Map,
    planes: &mut [Plane; 3],
    (halved, depth): ((bool, bool), u8),
    threads: usize,
) {
    if frame.edges.levels[0] == 0 && frame.edges.levels[1] == 0 {
        return;
    }
    let whole = Whole { frame, map, halved, depth };
    let threads = worth(frame, threads);
    if threads > 1 {
        across(whole, planes, threads);
        let done = downwards(whole, planes, threads).unwrap_or_default();
        // What there was no room for is done where it is.
        let mut done = done.into_iter();
        for number in 0..3 {
            for cols in whole.parts(false) {
                if !done.next().unwrap_or(false) {
                    whole.plane(planes, Part { number, down: true, rows: whole.all().0, cols });
                }
            }
        }
        return;
    }
    for number in 0..3 {
        for down in [false, true] {
            let (rows, cols) = whole.all();
            whole.plane(planes, Part { number, down, rows, cols });
        }
    }
}

/// Edges up and down: no row has to do with another.
fn across(whole: Whole<'_>, planes: &mut [Plane; 3], threads: usize) {
    let all = (0..3).zip(planes.iter_mut()).flat_map(|(number, plane)| {
        let high = part(ROWS, number > 0 && whole.halved.1);
        let len = plane.stride.saturating_mul(high).max(1);
        let (stride, all) = (plane.stride, plane.samples.chunks_mut(len));
        let strips = whole.parts(true).zip((0..usize::MAX).step_by(len));
        strips
            .zip(all)
            .map(move |((rows, before), own)| (number, rows, Samples(own, stride, before)))
    });
    let left = Mutex::new(all);
    let work = |(): &mut ()| {
        while let Some((number, rows, samples)) = next(&left) {
            whole.one(samples, Part { number, down: false, rows, cols: whole.all().1 });
        }
    };
    if let Ok(mut jobs) = many(threads, ()) {
        crate::parallel::run(&mut jobs, work);
    }
    // (All of it, if there was no room for threads.)
    work(&mut ());
}

/// Edges from side to side: no column has to do with another. Some at once are filtered in a place of their own. Of those of
/// each plane, which were.
fn downwards(
    whole: Whole<'_>,
    planes: &mut [Plane; 3],
    threads: usize,
) -> Result<Vec<bool>, Error> {
    let each = whole.parts(false).count();
    let mut done = many(each.saturating_mul(3), false)?;
    let mut jobs = many(threads, ())?;
    let planes_high = planes.iter().map(|own| own.high).max().unwrap_or(0);
    let mut all = Vec::new();
    all.try_reserve_exact(done.len()).map_err(|_e| Error::OutOfMemory)?;
    for number in 0..3 {
        for cols in whole.parts(false) {
            add(&mut all, (number, cols, Vec::new()))?;
        }
    }
    for (plane, all) in planes.iter_mut().zip(all.chunks_exact_mut(each.max(1))) {
        for (_, _, rows) in all.iter_mut() {
            rows.try_reserve_exact(plane.high).map_err(|_e| Error::OutOfMemory)?;
        }
        let wide = part(COLS, all.first().is_some_and(|own| own.0 > 0) && whole.halved.0);
        for row in plane.samples.chunks_mut(plane.stride.max(1)).take(plane.high) {
            for ((_, _, rows), own) in all.iter_mut().zip(row.chunks_mut(wide.max(1))) {
                add(rows, own)?;
            }
        }
    }
    let most = part(COLS, false).saturating_mul(planes_high);
    let left = Mutex::new(all.iter_mut().zip(&mut done));
    crate::parallel::run(&mut jobs, |()| {
        let Ok(mut room) = many(most, 0) else { return };
        while let Some(((number, cols, rows), done)) = next(&left) {
            let stride = rows.first().map_or(0, |own| own.len()).max(1);
            let len = stride.saturating_mul(rows.len());
            let Some(room) = room.get_mut(..len) else { break };
            for (to, from) in room.chunks_exact_mut(stride).zip(rows.iter()) {
                to.iter_mut().zip(from.iter()).for_each(|(slot, v)| *slot = *v);
            }
            let before = part(cols.0, *number > 0 && whole.halved.0);
            let own = Part { number: *number, down: true, rows: whole.all().0, cols: *cols };
            whole.one(Samples(room, stride, before), own);
            for (to, from) in rows.iter_mut().zip(room.chunks_exact(stride)) {
                to.iter_mut().zip(from).for_each(|(slot, v)| *slot = *v);
            }
            *done = true;
        }
    });
    Ok(done)
}

impl Whole<'_> {
    /// All rows and columns of the picture.
    fn all(&self) -> ((u32, u32), (u32, u32)) {
        ((0, self.frame.size.1.div_ceil(4)), (0, self.frame.size.0.div_ceil(4)))
    }

    /// Some rows after the other, or columns.
    fn parts(&self, rows: bool) -> impl Iterator<Item = (u32, u32)> + use<> {
        let (all, each) = if rows { (self.all().0.1, ROWS) } else { (self.all().1.1, COLS) };
        (0..all).step_by(size(each)).map(move |first| (first, first.saturating_add(each).min(all)))
    }

    /// A part of a plane, where it is.
    fn plane(&self, planes: &mut [Plane; 3], part: Part) {
        if let Some(plane) = planes.get_mut(part.number) {
            self.one(Samples(&mut plane.samples, plane.stride, 0), part);
        }
    }

    fn one(&self, samples: Samples<'_>, part: Part) {
        let number = part.number;
        if samples.0.is_empty()
            || number > 0 && at(&self.frame.edges.levels, number.wrapping_add(1)) == 0
        {
            return;
        }
        // (One of its own for frames that use no others, for which it is nearly 1% less work for the whole picture.)
        if self.frame.uses.is_some() {
            one::<true>(*self, samples, part);
        } else {
            one::<false>(*self, samples, part);
        }
    }
}

/// `OTHERS`: blocks may be from other frames.
fn one<const OTHERS: bool>(whole: Whole<'_>, samples: Samples<'_>, part: Part) {
    let Whole { frame, map, halved: (halved_x, halved_y), depth } = whole;
    let Samples(all, stride, before_all) = samples;
    let Part { number, down, rows, cols } = part;
    let (x, y) = if number > 0 { (u32::from(halved_x), u32::from(halved_y)) } else { (0, 0) };
    let which = if number == 0 { usize::from(down) } else { number.wrapping_add(1) };
    let shift = u32::from(depth).wrapping_sub(8);
    let sharp = i32::from(frame.edges.sharpness);
    let (step, along) = if down { (stride, 1) } else { (1, stride) };
    let widest = if number == 0 { 16usize } else { 8 };
    let side = |cell: Cell| {
        let (wide, high) = tx_log2(if number == 0 { cell.tx } else { cell.tx_colour });
        if down { high } else { wide }
    };
    for row in (rows.0..rows.1).step_by(size(1u32.wrapping_shl(y))) {
        for col in (cols.0..cols.1).step_by(size(1u32.wrapping_shl(x))) {
            let place = if down { row.wrapping_shr(y) } else { col.wrapping_shr(x) };
            if place == 0 {
                continue;
            }
            let (own_row, own_col) = (row | y, col | x);
            let cell = map.cell(own_row, own_col);
            let own = side(cell);
            if place & 1u32.wrapping_shl(own).wrapping_sub(1) != 0 {
                continue;
            }
            // (Where no block is from another frame that is not looked up.)
            let from_of = |row: u32, col: u32| if OTHERS { map.moves(row, col).from[0] } else { 0 };
            let from = from_of(own_row, own_col);
            if OTHERS && as_one(cell, from) {
                let (wide, high) = block_fours(cell.block);
                let side = if down { high.wrapping_shr(y) } else { wide.wrapping_shr(x) };
                if place & side.max(1).wrapping_sub(1) != 0 {
                    continue;
                }
            }
            let (row_before, col_before) = if down {
                (own_row.wrapping_sub(1u32.wrapping_shl(y)), own_col)
            } else {
                (own_row, own_col.wrapping_sub(1u32.wrapping_shl(x)))
            };
            let before = map.cell(row_before, col_before);
            let level = match level::<OTHERS>(frame, (cell, from), which) {
                0 => level::<OTHERS>(frame, (before, from_of(row_before, col_before)), which),
                level => level,
            };
            if level == 0 {
                continue;
            }
            let less = match sharp {
                0 => 0u32,
                1..=4 => 1,
                _ => 2,
            };
            let most = if sharp > 0 { 9i32.wrapping_sub(sharp) } else { 63 };
            let inner = level.wrapping_shr(less).min(most).max(1);
            let limits = Limits {
                inner: inner.wrapping_shl(shift),
                across: level
                    .wrapping_add(2)
                    .wrapping_mul(2)
                    .wrapping_add(inner)
                    .wrapping_shl(shift),
                line: level.wrapping_shr(4).wrapping_shl(shift),
                flat: 1i32.wrapping_shl(shift),
                white: 256i32.wrapping_shl(shift).wrapping_sub(1),
            };
            let taps = 4usize.wrapping_shl(own.min(side(before))).min(widest);
            let from = size(row.wrapping_shr(y)).wrapping_mul(4).wrapping_mul(stride);
            let from = from.wrapping_add(size(col.wrapping_shr(x)).wrapping_mul(4));
            let from = from.wrapping_sub(before_all);
            let place = (from, step, along);
            // As many samples as are looked at.
            match (taps, number > 0) {
                (4, _) => four::<4>(all, place, limits),
                (8, true) => four::<6>(all, place, limits),
                (8, false) => four::<8>(all, place, limits),
                _ => four::<14>(all, place, limits),
            }
        }
    }
}

/// The same sample at four places along an edge.
type Four = [i32; 4];

/// Of each of four what `make` makes of it, or of two and more.
fn each(a: Four, b: Four, make: impl Fn(i32, i32) -> i32) -> Four {
    let mut out = a;
    out.iter_mut().zip(b).for_each(|(slot, b)| *slot = make(*slot, b));
    out
}

fn far(a: Four, b: Four) -> Four {
    each(a, b, |a, b| a.wrapping_sub(b).wrapping_abs())
}

/// The most of each of some.
fn most<const N: usize>(all: [Four; N]) -> Four {
    all.into_iter().fold([0; 4], |most, own| each(most, own, i32::max))
}

/// For which of four something is so: all bits of one, or none.
fn where_so(all: Four, so: impl Fn(i32) -> bool) -> Four {
    all.map(|v| i32::from(so(v)).wrapping_neg())
}

fn both(a: Four, b: Four) -> Four {
    each(a, b, |a, b| a & b)
}

fn is_any(all: Four) -> bool {
    all.iter().fold(0, |any, v| any | v) != 0
}

/// Seven samples before an edge, the nearest at 6, and seven after it, from 7 on.
type Line = [Four; 14];

/// §7.14.6: `N` samples across an edge at four places: 4, 6 (of colours), 8 or 14.
fn four<const N: usize>(
    all: &mut [u16],
    (place, step, along): (usize, usize, usize),
    limits: Limits,
) {
    let (taps, colour) = match N {
        4 => (4, false),
        6 => (8, true),
        8 => (8, false),
        _ => (16usize, false),
    };
    let start = place.wrapping_sub(step.wrapping_mul(N / 2));
    let first = 7usize.wrapping_sub(N / 2);
    let mut line = [[0i32; 4]; 14];
    let Some(own) = line.get_mut(first..).and_then(<[Four]>::first_chunk_mut::<N>) else { return };
    if along == 1 {
        for (i, slots) in (0..N).zip(own) {
            let row = all.get(start.wrapping_add(i.wrapping_mul(step))..).unwrap_or_default();
            *slots = row.first_chunk::<4>().map_or([0; 4], |row| row.map(i32::from));
        }
    } else {
        for i in 0..4usize {
            let row = all.get(start.wrapping_add(i.wrapping_mul(along))..).unwrap_or_default();
            let row = row.first_chunk::<N>().copied().unwrap_or([0; N]);
            for (slots, v) in own.iter_mut().zip(row) {
                if let Some(slot) = slots.get_mut(i) {
                    *slot = v.into();
                }
            }
        }
    }
    let [p6, p5, p4, p3, p2, p1, p0, q0, q1, q2, q3, q4, q5, q6] = line;
    let next = most([far(p1, p0), far(q1, q0)]);
    let mut inner = next;
    if taps >= 8 {
        inner = most([inner, far(p2, p1), far(q2, q1)]);
        if !colour {
            inner = most([inner, far(p3, p2), far(q3, q2)]);
        }
    }
    let across = each(far(p0, q0), far(p1, q1), |a, b| a.wrapping_mul(2).wrapping_add(b / 2));
    let so = both(where_so(inner, |v| v <= limits.inner), where_so(across, |v| v <= limits.across));
    if !is_any(so) {
        return;
    }
    // Where all is flat near the edge, and where it is farther away too.
    let (mut near, mut wide) = ([0; 4], [0; 4]);
    if taps >= 8 {
        let mut flat = most([next, far(p2, p0), far(q2, q0)]);
        if !colour {
            flat = most([flat, far(p3, p0), far(q3, q0)]);
        }
        near = both(so, where_so(flat, |v| v <= limits.flat));
    }
    if taps >= 16 && is_any(near) {
        let ends = [far(p6, p0), far(q6, q0), far(p5, p0), far(q5, q0), far(p4, p0), far(q4, q0)];
        wide = both(near, where_so(most(ends), |v| v <= limits.flat));
    }
    let mut made = line;
    if each(so, near, |so, near| so & !near) != [0; 4] {
        narrow(&line, &mut made, next, limits);
    }
    if each(near, wide, |near, wide| near & !wide) != [0; 4] {
        // Each is the average of those around it, up to the last on each side.
        if colour {
            average::<2, 3>(&line, &mut made, near, 1);
        } else {
            average::<3, 3>(&line, &mut made, near, 0);
        }
    }
    if is_any(wide) {
        average::<6, 4>(&line, &mut made, wide, 1);
    }
    for (made, line) in made.iter_mut().zip(&line) {
        // (Where it is not to be filtered it stays as it was.)
        for ((v, old), so) in made.iter_mut().zip(line).zip(so) {
            *v = *v & so | old & !so;
        }
    }
    let made = made.get(first..).and_then(<[Four]>::first_chunk::<N>);
    let made = made.copied().unwrap_or([[0; 4]; N]);
    let sample = |v: i32| u16::try_from(v).unwrap_or(0);
    if along == 1 {
        for (i, own) in (0..N).zip(made) {
            let row = all.get_mut(start.wrapping_add(i.wrapping_mul(step))..).unwrap_or_default();
            if let Some(row) = row.first_chunk_mut::<4>() {
                *row = own.map(sample);
            }
        }
    } else {
        for i in 0..4usize {
            let row = all.get_mut(start.wrapping_add(i.wrapping_mul(along))..).unwrap_or_default();
            if let Some(row) = row.first_chunk_mut::<N>() {
                row.iter_mut().zip(made).for_each(|(slot, own)| *slot = sample(at(&own, i)));
            }
        }
    }
}

/// §7.14.6.4, `N` samples at each side; those that are not so far from the middle count twice. Of 2 to the power of
/// `BITS`.
fn average<const N: usize, const BITS: u32>(line: &Line, made: &mut Line, so: Four, twice: usize) {
    let (first, last) = (6usize.wrapping_sub(N), 7usize.wrapping_add(N));
    for i in 7usize.wrapping_sub(N)..7usize.wrapping_add(N) {
        let mut sum = [1i32.wrapping_shl(BITS) / 2; 4];
        for j in 0..=N.wrapping_mul(2) {
            let k = i.wrapping_add(j).saturating_sub(N).max(first).min(last);
            let much = u32::from(j.abs_diff(N) <= twice);
            let own = line.get(k).copied().unwrap_or_default();
            sum = each(sum, own, |sum, v| sum.wrapping_add(v.wrapping_shl(much)));
        }
        if let Some(slots) = made.get_mut(i) {
            for ((slot, sum), so) in slots.iter_mut().zip(sum).zip(so) {
                *slot = sum.wrapping_shr(BITS) & so | *slot & !so;
            }
        }
    }
}

/// §7.14.6.3: only the two samples at each side; `next` is how far they are from each other.
fn narrow(line: &Line, made: &mut Line, next: Four, limits: Limits) {
    let [_, _, _, _, _, p1, p0, q0, q1, ..] = *line;
    let is_line = where_so(next, |v| v > limits.line);
    let half = limits.white.wrapping_add(1) / 2;
    let within = |v: i32| v.max(half.wrapping_neg()).min(half.wrapping_sub(1));
    let white = |v: i32| v.max(0).min(limits.white);
    let base = both(each(p1, q1, |p, q| within(p.wrapping_sub(q))), is_line);
    let step = each(q0, p0, |q, p| q.wrapping_sub(p).wrapping_mul(3));
    let much = each(base, step, |base, step| within(base.wrapping_add(step)));
    let first = much.map(|v| within(v.wrapping_add(4)).wrapping_shr(3));
    let second = much.map(|v| within(v.wrapping_add(3)).wrapping_shr(3));
    let less = each(first, is_line, |v, line| v.wrapping_add(1).wrapping_shr(1) & !line);
    made[5] = each(p1, less, |v, much| white(v.wrapping_add(much)));
    made[6] = each(p0, second, |v, much| white(v.wrapping_add(much)));
    made[7] = each(q0, first, |v, much| white(v.wrapping_sub(much)));
    made[8] = each(q1, less, |v, much| white(v.wrapping_sub(much)));
}

#[cfg(test)]
mod tests {
    use super::{Limits, as_one, by_use, four};
    use crate::frame::Edges;
    use crate::refs::Deltas;
    use crate::tile::Cell;
    use crate::vectors::{GLOBAL, GLOBAL_GLOBAL};

    #[test]
    fn a_level_is_changed_by_the_frame_and_the_mode() {
        let deltas = Deltas { refs: [1, 2, 4, 8, 16, 32, 33, 34], modes: [5, 7] };
        let used = Edges { more: 1, by_use: true, ..Edges::default() };
        let not = Edges::default();
        // (The mode after `GLOBAL` is the last of one frame.)
        for (edges, from, mode, wanted) in [
            (used, 0, 0, 1),
            (used, 0, GLOBAL, 1),
            (used, -1, 0, 1),
            (used, 1, GLOBAL, 7),
            (used, 1, GLOBAL_GLOBAL, 7),
            (used, 1, GLOBAL + 1, 9),
            (used, 7, GLOBAL, 39),
            (not, 0, 0, 0),
            (not, 3, GLOBAL, 0),
        ] {
            assert_eq!(by_use(&edges, &deltas, (from, mode)), wanted, "{from} {mode}");
        }
    }

    #[test]
    fn only_blocks_of_other_frames_without_more_are_as_one() {
        for (from, skip, wanted) in
            [(0, true, false), (0, false, false), (1, false, false), (1, true, true)]
        {
            assert_eq!(as_one(Cell { skip, ..Cell::default() }, from), wanted, "{from} {skip}");
        }
    }

    /// Next to black, too, where samples that are not looked at must not count as black ones.
    #[test]
    fn what_is_flat_stays_as_it_is() {
        let limits = Limits { inner: 40, across: 120, line: 0, flat: 4, white: 1023 };
        for v in [0, 1, 4, 5, 1023] {
            let all = [v; 16 * 16];
            for place in [(8 * 16, 16, 1), (8, 1, 16)] {
                let mut own = all;
                four::<4>(&mut own, place, limits);
                four::<6>(&mut own, place, limits);
                four::<8>(&mut own, place, limits);
                four::<14>(&mut own, place, limits);
                assert_eq!(own, all, "{v} {place:?}");
            }
        }
    }
}
