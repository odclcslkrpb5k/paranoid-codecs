//! The filter of edges between squares, and between the blocks in them (15).

use crate::at;
use crate::frame::Planes;
use crate::header::Header;
use crate::squares::{How as Made, Square};

/// How strong the filter is in a square; not at all by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Strength {
    level: u8,
    /// How much two samples beside each other may differ, and from how much on there is a corner that is to be left.
    inner: u8,
    steep: u8,
    /// The edges in it are smoothed too, and not only those round it.
    is_inside: bool,
}

/// The strongest there is.
const STRONGEST: i16 = 63;

/// (15.4 and 9.3; 9.6 for how it changes)
pub(crate) fn strength(head: &Header, own: &Square, is_inside: bool) -> Strength {
    if head.level == 0 {
        // (A frame that says so is not smoothed, whatever its parts say.)
        return Strength::default();
    }
    let hold = |own: i16| own.clamp(0, STRONGEST);
    let all = i16::from(head.level);
    let mut level = hold(head.segments.map_or(all, |segments| {
        let own = at(&segments.levels, own.part.into());
        if segments.absolute { own } else { own.wrapping_add(all) }
    }));
    if let Some(by_frame) = head.by_frame {
        let by_way = match own.how {
            Made::Whole => 0,
            Made::Small => head.by_way[0],
            Made::Still => head.by_way[1],
            Made::Moved => head.by_way[2],
            Made::Split => head.by_way[3],
        };
        level = hold(level.wrapping_add(at(&by_frame, own.which.into())).wrapping_add(by_way));
    }
    if level == 0 {
        return Strength::default();
    }
    let mut inner = level;
    if head.sharpness > 0 {
        let most = 9i16.wrapping_sub(head.sharpness.into());
        inner = inner.wrapping_shr(if head.sharpness > 4 { 2 } else { 1 }).min(most);
    }
    let steep = if head.key {
        i16::from(level >= 15).wrapping_add(i16::from(level >= 40))
    } else {
        let more = i16::from(level >= 20).wrapping_add(i16::from(level >= 40));
        i16::from(level >= 15).wrapping_add(more)
    };
    let is_inside = is_inside || matches!(own.how, Made::Small | Made::Split);
    let byte = |own: i16| u8::try_from(own).unwrap_or(0);
    Strength { level: byte(level), inner: byte(inner.max(1)), steep: byte(steep), is_inside }
}

/// Samples that are smoothed side by side, along an edge.
const ALONG: usize = 16;
/// Samples before a square that are looked at with it.
const BEFORE: usize = 8;
/// Lines across the edges of a square of light with those, and of colours.
const LIGHT: usize = 24;
const COLOUR: usize = 16;

/// A row or a column of samples.
type Line = [u8; ALONG];

/// Smooths the edge that a square begins with, if there is one, and those in it.
fn edges(lines: &mut [Line], own: Strength, is_first: bool, is_simple: bool) {
    // (A step across an edge counts twice, and at the edge of a square two more are allowed.)
    let limit = own.level.wrapping_mul(2).wrapping_add(own.inner);
    let mut from = BEFORE - 4;
    while let Some(lines) = lines.get_mut(from..).and_then(<[_]>::first_chunk_mut::<8>) {
        let is_wide = from == BEFORE - 4;
        if !is_wide && !own.is_inside {
            return;
        }
        let limit = if is_wide { limit.wrapping_add(4) } else { limit };
        match (is_wide, is_simple) {
            (true, _) if is_first => {}
            (_, true) => smoothed::<false, true>(lines, limit, own),
            (true, false) => smoothed::<true, false>(lines, limit, own),
            (false, false) => smoothed::<false, false>(lines, limit, own),
        }
        from = from.wrapping_add(4);
    }
}

/// Smooths the edges of a row of squares, all of which are made, as all above them are smoothed. `strengths` has one for each.
pub(crate) fn row(planes: &mut Planes, y: usize, strengths: &[Strength], is_simple: bool) {
    for (x, &own) in (0usize..).zip(strengths) {
        if own.level == 0 {
            continue;
        }
        light(planes, (x, y), own, is_simple);
        if !is_simple {
            colours(planes, (x, y), own);
        }
    }
}

/// `N` samples of each row of a plane from a place on.
fn rows<const N: usize>(
    plane: &mut [u8],
    stride: usize,
    (x, y): (usize, usize),
) -> impl Iterator<Item = &mut [u8; N]> {
    let from = y.wrapping_mul(stride).wrapping_add(x);
    let own = plane.get_mut(from..).unwrap_or_default();
    own.chunks_mut(stride.max(1)).map_while(<[u8]>::first_chunk_mut::<N>)
}

fn light(planes: &mut Planes, (x, y): (usize, usize), own: Strength, is_simple: bool) {
    let stride = planes.stride(0);
    let plane = planes.all[0].as_mut_slice();
    let (x, y) = (x.wrapping_mul(ALONG), y.wrapping_mul(ALONG));
    if x > 0 || own.is_inside {
        // The columns of this square, and those of the one before it, of which only the last half is asked for.
        let mut lines = [[0; ALONG]; 2 * ALONG];
        let (before, here) = lines.split_at_mut(ALONG);
        let (Some(before), Some(here)) = (before.first_chunk_mut(), here.first_chunk_mut()) else {
            return;
        };
        if x > 0 {
            load(rows(plane, stride, (x.wrapping_sub(ALONG), y)), before);
        }
        load(rows(plane, stride, (x, y)), here);
        edges(lines.get_mut(ALONG - BEFORE..).unwrap_or_default(), own, x == 0, is_simple);
        let (before, here) = lines.split_at(ALONG);
        if let (true, Some(before)) = (x > 0, before.first_chunk()) {
            store(rows(plane, stride, (x.wrapping_sub(ALONG), y)), before);
        }
        if let Some(here) = here.first_chunk() {
            store(rows(plane, stride, (x, y)), here);
        }
    }
    if y > 0 || own.is_inside {
        let mut lines = [[0; ALONG]; LIGHT];
        // (What is before the first is not there.)
        let first = if y > 0 { 0 } else { BEFORE };
        let y = y.wrapping_add(first).wrapping_sub(BEFORE);
        for (to, own) in lines.iter_mut().skip(first).zip(rows(plane, stride, (x, y))) {
            *to = *own;
        }
        edges(&mut lines, own, first > 0, is_simple);
        for (to, own) in rows(plane, stride, (x, y)).zip(lines.iter().skip(first)) {
            *to = *own;
        }
    }
}

/// Both colours at once, beside each other.
fn colours(planes: &mut Planes, (x, y): (usize, usize), own: Strength) {
    /// What a square of them has.
    const SIDE: usize = 8;
    let stride = planes.stride(1);
    let [_, one, two] = &mut planes.all;
    let (x, y) = (x.wrapping_mul(SIDE), y.wrapping_mul(SIDE));
    if x > 0 || own.is_inside {
        let mut lines = [[0; ALONG]; COLOUR];
        if x > 0 {
            let place = (x.wrapping_sub(BEFORE), y);
            load(rows(one, stride, place).take(SIDE).chain(rows(two, stride, place)), &mut lines);
            edges(&mut lines, own, false, false);
            store(rows(one, stride, place).take(SIDE).chain(rows(two, stride, place)), &lines);
        } else {
            // (There is nothing before it: the first half stays empty.)
            let mut own_rows = [[0; ALONG]; ALONG];
            let both =
                rows::<SIDE>(one, stride, (x, y)).take(SIDE).chain(rows(two, stride, (x, y)));
            for (to, own) in own_rows.iter_mut().zip(both) {
                if let Some(to) = to.last_chunk_mut::<SIDE>() {
                    *to = *own;
                }
            }
            load(own_rows.iter_mut(), &mut lines);
            edges(&mut lines, own, true, false);
            store(own_rows.iter_mut(), &lines);
            let both = rows(one, stride, (x, y)).take(SIDE).chain(rows(two, stride, (x, y)));
            for (to, own) in both.zip(&own_rows) {
                *to = own.last_chunk::<SIDE>().copied().unwrap_or_default();
            }
        }
    }
    if y > 0 || own.is_inside {
        let mut lines = [[0; ALONG]; COLOUR];
        let first = if y > 0 { 0 } else { BEFORE };
        let place = (x, y.wrapping_add(first).wrapping_sub(BEFORE));
        let both = rows(one, stride, place).zip(rows(two, stride, place));
        for (to, (one, two)) in lines.iter_mut().skip(first).zip(both) {
            *to = beside(*one, *two);
        }
        edges(&mut lines, own, first > 0, false);
        let both = rows(one, stride, place).zip(rows(two, stride, place));
        for ((one, two), own) in both.zip(lines.iter().skip(first)) {
            if let ([first, second], []) = own.as_chunks::<SIDE>() {
                (*one, *two) = (*first, *second);
            }
        }
    }
}

fn beside(one: [u8; 8], two: [u8; 8]) -> Line {
    (u128::from(u64::from_le_bytes(one)) | u128::from(u64::from_le_bytes(two)) << 64).to_le_bytes()
}

/// Sixteen rows as columns.
fn load<'a>(from: impl Iterator<Item = &'a mut Line>, to: &mut [Line; ALONG]) {
    let mut own = [[0; ALONG]; ALONG];
    for (to, from) in own.iter_mut().zip(from) {
        *to = *from;
    }
    turned(&own, to);
}

/// The same back.
fn store<'a>(to: impl Iterator<Item = &'a mut Line>, from: &[Line; ALONG]) {
    let mut own = [[0; ALONG]; ALONG];
    turned(from, &mut own);
    for (to, from) in to.zip(own) {
        *to = from;
    }
}

/// Sixteen lines as columns: four times each line of the first half and one of the other are put into each other, sample by sample.
// (Never put in the place of its call: there what is done with each sample next would be done bit by bit.)
#[inline(never)]
fn turned(own: &[Line; ALONG], to: &mut [Line; ALONG]) {
    let mut other = [[0; ALONG]; ALONG];
    mixed(own, &mut other);
    mixed(&other, to);
    mixed(to, &mut other);
    mixed(&other, to);
}

#[inline]
fn mixed(own: &[Line; ALONG], to: &mut [Line; ALONG]) {
    let (one, two) = own.split_at(ALONG / 2);
    for (to, (one, two)) in to.as_chunks_mut::<2>().0.iter_mut().zip(one.iter().zip(two)) {
        let (one, two) = (one.as_chunks::<8>().0, two.as_chunks::<8>().0);
        for (to, (one, two)) in to.iter_mut().zip(one.iter().zip(two)) {
            for (to, (one, two)) in to.as_chunks_mut::<2>().0.iter_mut().zip(one.iter().zip(two)) {
                *to = [*one, *two];
            }
        }
    }
}

/// Smooths between the fourth and the fifth of eight lines (15.2 and 15.3): `WIDE` between squares, and `SIMPLE` where only one sample on either side
/// is changed and few are looked at. Without a branch for any sample, and in bytes that hold at their ends, so that a processor does all side by side.
fn smoothed<const WIDE: bool, const SIMPLE: bool>(
    lines: &mut [Line; 8],
    limit: u8,
    strength: Strength,
) {
    let (inner, steep) = (strength.inner, strength.steep);
    let [p3, p2, p1, p0, q0, q1, q2, q3] = lines;
    let before = p3.iter().zip(p2).zip(p1.iter_mut().zip(p0));
    let after = q0.iter_mut().zip(q1).zip(q2.iter_mut().zip(q3));
    for (((p3, p2), (p1, p0)), ((q0, q1), (q2, q3))) in before.zip(after) {
        let all = |own: bool| if own { 0xFFu8 } else { 0 };
        let apart = p0.abs_diff(*q0).saturating_mul(2).saturating_add(p1.abs_diff(*q1) >> 1);
        let mut need = all(apart <= limit);
        let mut sharp = 0xFF;
        if !SIMPLE {
            let near = p1.abs_diff(*p0).max(q1.abs_diff(*q0));
            let far = p3.abs_diff(*p2).max(p2.abs_diff(*p1));
            let far = far.max(q3.abs_diff(*q2)).max(q2.abs_diff(*q1));
            need &= all(near.max(far) <= inner);
            sharp = all(near > steep);
        }
        let (need, sharp) = (need.cast_signed(), sharp.cast_signed());
        // (With a sign, as steps are: 0 is in the middle.)
        let of = |own: &u8| (own ^ 0x80).cast_signed();
        let back = |own: i8| own.cast_unsigned() ^ 0x80;
        let across = of(q0).saturating_sub(of(p0));
        let outer = of(p1).saturating_sub(of(q1)) & if WIDE { -1 } else { sharp };
        let off = outer.saturating_add(across).saturating_add(across).saturating_add(across) & need;
        // Over a corner one sample on either side is changed, by an eighth.
        let few = if WIDE { off & sharp } else { off };
        let (down, up) = (few.saturating_add(4) >> 3, few.saturating_add(3) >> 3);
        let (mut q, mut p) = (of(q0).saturating_sub(down), of(p0).saturating_add(up));
        if WIDE {
            // Else three.
            let more = i16::from(off & !sharp);
            let part = |by: i16| {
                let [low, _] = more.wrapping_mul(by).wrapping_add(63).wrapping_shr(7).to_le_bytes();
                low.cast_signed()
            };
            let (one, two, three) = (part(27), part(18), part(9));
            (q, p) = (q.saturating_sub(one), p.saturating_add(one));
            *q1 = back(of(q1).saturating_sub(two));
            *p1 = back(of(p1).saturating_add(two));
            *q2 = back(of(q2).saturating_sub(three));
            *p2 = back(of(p2).saturating_add(three));
        } else if !SIMPLE {
            let half = (down.saturating_add(1) >> 1) & !sharp;
            *q1 = back(of(q1).saturating_sub(half));
            *p1 = back(of(p1).saturating_add(half));
        }
        (*q0, *p0) = (back(q), back(p));
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::arithmetic_side_effects, reason = "a test: small numbers")]

    use super::{ALONG, Line, Strength, smoothed, turned};
    use proptest::prelude::*;

    /// One line of eight samples across an edge, as 15.2 and 15.3 have it, in whole numbers: `c`, and what the names there do.
    fn plain(
        own: [i32; 8],
        (limit, inner, steep): (i32, i32, i32),
        wide: bool,
        simple: bool,
    ) -> [i32; 8] {
        let c = |own: i32| own.clamp(-128, 127);
        let [p3, p2, p1, p0, q0, q1, q2, q3] = own.map(|own| own - 128);
        let beside = [p3 - p2, p2 - p1, p1 - p0, q1 - q0, q2 - q1, q3 - q2];
        let is_near = (p0 - q0).abs() * 2 + (p1 - q1).abs() / 2 <= limit;
        if !is_near || !simple && beside.iter().any(|own| own.abs() > inner) {
            return own;
        }
        let sharp = simple || (p1 - p0).abs() > steep || (q1 - q0).abs() > steep;
        let common = |outer: bool| {
            let a = c((if outer { c(p1 - q1) } else { 0 }) + 3 * (q0 - p0));
            (c(a + 4) >> 3, c(a + 3) >> 3)
        };
        let mut out = [p3, p2, p1, p0, q0, q1, q2, q3];
        if wide && !sharp {
            let w = c(c(p1 - q1) + 3 * (q0 - p0));
            for (by, p, q) in [(27, 3, 4), (18, 2, 5), (9, 1, 6)] {
                let a = c((by * w + 63) >> 7);
                out[p] = c(out[p] + a);
                out[q] = c(out[q] - a);
            }
        } else {
            let (down, up) = common(wide || sharp);
            out[4] = c(q0 - down);
            out[3] = c(p0 + up);
            if !wide && !sharp {
                let a = (down + 1) >> 1;
                out[5] = c(q1 - a);
                out[2] = c(p1 + a);
            }
        }
        out.map(|own| own + 128)
    }

    proptest! {
        #[test]
        fn edges_are_smoothed_as_the_specification_says(
            // (Steps are mostly small, as large ones are left as they are.)
            first in prop::array::uniform16(0u8..=255),
            steps in prop::array::uniform8(prop::array::uniform16(-20i16..=20)),
            (limit, inner, steep) in (0u8..=200, 1u8..=63, 0u8..=3),
            (wide, simple) in prop::sample::select(vec![(true, false), (false, false), (false, true)]),
        ) {
            let mut lines: [Line; 8] = [first; 8];
            let mut last = first;
            for (line, steps) in lines.iter_mut().zip(steps) {
                for ((to, last), step) in line.iter_mut().zip(&mut last).zip(steps) {
                    *last = u8::try_from((i16::from(*last) + step).clamp(0, 255)).unwrap_or(0);
                    *to = *last;
                }
            }
            let before = lines;
            let own = Strength { level: 1, inner, steep, is_inside: true };
            match (wide, simple) {
                (true, _) => smoothed::<true, false>(&mut lines, limit, own),
                (false, false) => smoothed::<false, false>(&mut lines, limit, own),
                (false, true) => smoothed::<false, true>(&mut lines, limit, own),
            }
            for i in 0..ALONG {
                let own = before.map(|line| i32::from(line[i]));
                let by = (limit.into(), inner.into(), steep.into());
                prop_assert_eq!(lines.map(|line| i32::from(line[i])), plain(own, by, wide, simple));
            }
        }

        #[test]
        fn rows_are_columns(own in prop::array::uniform16(prop::array::uniform16(0u8..=255))) {
            let mut to = [[0; ALONG]; ALONG];
            turned(&own, &mut to);
            for (i, line) in to.iter().enumerate() {
                for (own, line) in own.iter().zip(line) {
                    prop_assert_eq!(own[i], *line);
                }
            }
        }
    }
}
