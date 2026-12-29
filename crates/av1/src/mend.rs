//! Frames stretched to their full width (§7.16), and mended (§7.17).

use crate::frame::Frame;
use crate::inter::packed;
use crate::predict::Plane;
use crate::tables::{SGR_PARAMS, UPSCALE_FILTER};
use crate::tile::{Map, Mend, at, size};
use crate::{Error, many};

/// Rows of a plane as they were before the filter along lines: two before and two after each place where one strip
/// of 64 ends and the next begins.
pub(crate) struct Kept {
    rows: Vec<u16>,
    wide: usize,
}

/// How far strips begin before every 64th row.
pub(crate) const EARLY: usize = 8;
/// The most rows and columns that are mended at once, and those around them that are looked at.
pub(crate) const HIGH: usize = 64;
const WIDE: usize = 64;
const AROUND: usize = 3;

impl Kept {
    /// `high` is how many rows are in the picture, and `halved` whether they are half of those of light.
    pub(crate) fn new(
        plane: &Plane,
        (wide, high): (usize, usize),
        halved: u32,
    ) -> Result<Self, Error> {
        let step = HIGH.wrapping_shr(halved);
        let count = high.div_ceil(step).saturating_add(1);
        let mut rows = many(count.saturating_mul(4).saturating_mul(wide), 0)?;
        for (i, row) in (0..usize::MAX).zip(rows.chunks_exact_mut(wide.max(1))) {
            // Of each four: two before the end of strip `i / 4`, and two after it.
            let end =
                (i / 4).wrapping_add(1).wrapping_mul(step).wrapping_sub(EARLY.wrapping_shr(halved));
            let y = end.wrapping_add(i % 4).wrapping_sub(2).min(high.wrapping_sub(1));
            let from = y.wrapping_mul(plane.stride);
            let own = plane.samples.get(from..from.wrapping_add(wide)).unwrap_or_default();
            row.iter_mut().zip(own).for_each(|(slot, &v)| *slot = v);
        }
        Ok(Self { rows, wide })
    }

    fn row(&self, which: usize) -> &[u16] {
        let from = which.wrapping_mul(self.wide);
        self.rows.get(from..from.wrapping_add(self.wide)).unwrap_or_default()
    }

    pub(crate) fn stretch(
        &mut self,
        (from, last): (usize, usize),
        to: usize,
        depth: u8,
    ) -> Result<(), Error> {
        let count = self.rows.len().checked_div(self.wide).unwrap_or(0);
        self.rows = stretched((&self.rows, self.wide), count, (from, last, to), depth)?;
        self.wide = to;
        Ok(())
    }
}

/// Rows `stride` apart, `from` samples wide, made `to` wide; `last` is the last sample there is in each.
pub(crate) fn stretched(
    (rows, stride): (&[u16], usize),
    count: usize,
    (from, last, to): (usize, usize, usize),
    depth: u8,
) -> Result<Vec<u16>, Error> {
    let long = |v: usize| i64::try_from(v).unwrap_or(0);
    let (small, large) = (long(from), long(to).max(1));
    // In parts of a sample, 2^14 each.
    let unit = 1i64 << 14;
    let step = small.wrapping_mul(unit).wrapping_add(large / 2).checked_div(large).unwrap_or(0);
    let error = large.wrapping_mul(step).wrapping_sub(small.wrapping_mul(unit));
    let begin =
        large.wrapping_sub(small).wrapping_mul(unit / 2).wrapping_neg().wrapping_add(large / 2);
    let begin = begin.checked_div(large).unwrap_or(0).wrapping_add(128).wrapping_sub(error / 2)
        & (unit - 1);
    let white = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
    let mut out = many(to.saturating_mul(count), 0u16)?;
    for (row, own) in out.chunks_exact_mut(to.max(1)).zip(rows.chunks(stride.max(1))) {
        for (x, slot) in (0i64..i64::MAX).zip(row) {
            let place = begin.wrapping_sub(unit).wrapping_add(x.wrapping_mul(step));
            let (whole, part) = (place.wrapping_shr(14), (place & (unit - 1)).wrapping_shr(8));
            let taps = usize::try_from(part).ok().and_then(|part| UPSCALE_FILTER.get(part));
            let sum = taps.unwrap_or(&[0; 8]).iter().zip(-3i64..).fold(0i32, |sum, (&much, k)| {
                let place = usize::try_from(whole.wrapping_add(k).max(0)).unwrap_or(0).min(last);
                sum.wrapping_add(i32::from(much).wrapping_mul(at::<u16>(own, place).into()))
            });
            *slot =
                u16::try_from(sum.wrapping_add(64).wrapping_shr(7).max(0).min(white)).unwrap_or(0);
        }
    }
    Ok(out)
}

/// How many columns are averaged: those of a part and one at each side.
const AVERAGED: usize = WIDE + 2;

/// A part of a strip with three samples around it, and what is needed on the way.
pub(crate) struct Part {
    /// (Samples have 12 bits at most.)
    all: [[i16; WIDE + AROUND * 2]; HIGH + AROUND * 2],
    wide: usize,
    high: usize,
    /// Where the part before this one began, if it was mended: its last samples are taken from here, as they were.
    last: Option<usize>,
    /// Rows that are filtered across; or sums of a few samples next to each other, and of their squares.
    rows: Vec<[i16; WIDE]>,
    sums: Vec<[[u32; AVERAGED]; 2]>,
    /// How flat it is around each sample, of 256, and that much of the average.
    flat: Vec<[[i32; AVERAGED]; 2]>,
    /// How flat it is, of 256, by how much there is around.
    flat_of: [u16; 256],
    /// What the two averages make of each.
    made: [Vec<[i32; WIDE]>; 2],
}

impl Part {
    pub(crate) fn new() -> Result<Self, Error> {
        // A share of that and one, but for the first and the last.
        let mut flat_of = [1u16; 256];
        for (much, slot) in (0u32..256).zip(&mut flat_of).skip(1) {
            let own =
                much.wrapping_mul(256).wrapping_add(much / 2).checked_div(much.wrapping_add(1));
            *slot = if much == 255 { 256 } else { u16::try_from(own.unwrap_or(0)).unwrap_or(0) };
        }
        Ok(Self {
            all: [[0; WIDE + AROUND * 2]; HIGH + AROUND * 2],
            wide: 0,
            high: 0,
            last: None,
            rows: many(HIGH + AROUND * 2, [0; WIDE])?,
            sums: many(HIGH + AROUND * 2, [[0; AVERAGED]; 2])?,
            flat: many(HIGH + 2, [[0; AVERAGED]; 2])?,
            flat_of,
            made: [many(HIGH, [0; WIDE])?, many(HIGH, [0; WIDE])?],
        })
    }
}

/// A plane that is to be mended.
#[derive(Clone, Copy)]
pub(crate) struct Whole<'w> {
    pub(crate) number: usize,
    /// Its rows before the filter along lines.
    pub(crate) kept: &'w Kept,
    /// How much of it is in the picture, and whether its rows are half of those of light.
    pub(crate) size: (usize, usize),
    pub(crate) halved: u32,
}

/// Which strip of a plane it is.
#[derive(Clone, Copy)]
pub(crate) struct Strip {
    pub(crate) number: usize,
    pub(crate) which: usize,
    /// How much of the plane is in the picture, and whether its rows are half of those of light.
    pub(crate) size: (usize, usize),
    pub(crate) halved: u32,
}

/// The rows of a strip, so far from each other.
pub(crate) struct Rows<'r> {
    pub(crate) samples: &'r mut [u16],
    pub(crate) stride: usize,
}

impl Rows<'_> {
    /// So many samples of each, from a column on.
    fn from(&mut self, x: usize, wide: usize) -> impl Iterator<Item = &mut [u16]> {
        let rows = self.samples.chunks_mut(self.stride.max(1));
        rows.map(move |row| row.get_mut(x..x.wrapping_add(wide)).unwrap_or_default())
    }
}

/// Mends a plane.
pub(crate) fn mend(
    what: (&Frame, &Map),
    plane: &mut Plane,
    whole: &Whole<'_>,
    (part, depth): (&mut Part, u8),
) {
    let Whole { number, kept, size, halved } = *whole;
    let (step, early) = (HIGH.wrapping_shr(halved), EARLY.wrapping_shr(halved));
    for strip in 0..size.1.wrapping_add(early).div_ceil(step.max(1)) {
        let top = strip.wrapping_mul(step).saturating_sub(early);
        let samples = plane.samples.get_mut(top.wrapping_mul(plane.stride)..).unwrap_or_default();
        let mut rows = Rows { samples, stride: plane.stride };
        // (Of each four that are kept two are before where a strip ends, and two after it.)
        let before = strip.wrapping_sub(1).wrapping_mul(4);
        let after = strip.wrapping_mul(4).wrapping_add(2);
        let around = [before, before.wrapping_add(1), after, after.wrapping_add(1)];
        let own = Strip { number, which: strip, size, halved };
        part.strip(what, &mut rows, (own, around.map(|which| kept.row(which))), depth);
    }
}

/// Seven lines, each times its tap: the first and the last have the same one, and so on, and are added before that; so four
/// multiplications are enough. From each sample `less` is taken first, which is what keeps two of them within 16 bits.
///
/// The sums have more bits than that. But the upper bits of all samples, filtered apart, are nearly all of a sum; and what they are not is
/// within 16 bits again (all bits below `BITS`, times all taps), and so is known by the lower 16 bits of the sum. `end` is given both. (The
/// taps are 263 at most, all together: that in the middle, which is the one that may be so large, is added last, and so that a sum that is
/// even more than 16 bits is the most there is. That is far beyond white, or black.)
fn seven<const BITS: u32>(
    out: &mut [i16; WIDE],
    lines: [&[i16; WIDE]; 7],
    [t0, t1, t2, t3]: [i16; 4],
    less: i16,
    end: impl Fn(i16, i16) -> i16,
) {
    let [l0, l1, l2, middle, r2, r1, r0] = lines;
    let twice = less.wrapping_mul(2);
    let both = |v: &i16, w: &i16| v.wrapping_add(*w).wrapping_sub(twice);
    let high = |v: i16, much: i16| v.wrapping_shr(BITS).wrapping_mul(much);
    let sides = l0.iter().zip(r0).zip(l1.iter().zip(r1)).zip(l2.iter().zip(r2));
    for (slot, ((((l0, r0), (l1, r1)), (l2, r2)), v3)) in out.iter_mut().zip(sides.zip(middle)) {
        let (v0, v1, v2, v3) = (both(l0, r0), both(l1, r1), both(l2, r2), v3.wrapping_sub(less));
        let low = v0.wrapping_mul(t0).wrapping_add(v1.wrapping_mul(t1));
        let low = low.wrapping_add(v2.wrapping_mul(t2)).wrapping_add(v3.wrapping_mul(t3));
        let sum = high(v0, t0).wrapping_add(high(v1, t1)).wrapping_add(high(v2, t2));
        let sum = sum.saturating_add(high(v3, t3));
        *slot = end(sum, low.wrapping_sub(sum.wrapping_shl(BITS)));
    }
}

impl Part {
    /// One strip of a plane; the first is less high. `around`: the two rows before it, and the two after it.
    pub(crate) fn strip(
        &mut self,
        (frame, map): (&Frame, &Map),
        rows: &mut Rows<'_>,
        (own, around): (Strip, [&[u16]; 4]),
        depth: u8,
    ) {
        let Strip { number, which: strip, size: (wide, high), halved } = own;
        let mends = map.mends.get(number).map_or(&[][..], |own| &own[..]);
        let across = size(at(&map.mends_across, number)).max(1);
        let down = mends.len().checked_div(across).unwrap_or(0);
        let shift = at(&frame.mending_size, number);
        let early = EARLY.wrapping_shr(halved);
        let step = HIGH.wrapping_shr(halved);
        let top = strip.wrapping_mul(step).saturating_sub(early);
        let end = strip.wrapping_add(1).wrapping_mul(step).wrapping_sub(early).min(high);
        let unit_row = top.wrapping_add(early).wrapping_shr(shift).min(down.wrapping_sub(1));
        let wide_step = WIDE.min(1usize.wrapping_shl(shift));
        self.last = None;
        for left in (0..wide).step_by(wide_step.max(1)) {
            let unit = left.wrapping_shr(shift).min(across.wrapping_sub(1));
            let own: Mend = at(mends, unit_row.wrapping_mul(across).wrapping_add(unit));
            if own == Mend::None {
                continue;
            }
            self.high = end.wrapping_sub(top);
            self.take((rows, around), (left, wide, wide_step), (strip, end < high));
            match own {
                Mend::Wiener(taps) => self.wiener(rows, left, taps, depth),
                Mend::Guided(set, much) => self.guided(rows, left, (set, much), depth),
                Mend::None => {}
            }
        }
    }

    /// §7.17.6: samples as they are to be seen by the filters. `more`: there is another strip after this one.
    fn take(
        &mut self,
        (rows, around): (&Rows<'_>, [&[u16]; 4]),
        (left, wide, step): (usize, usize, usize),
        (strip, more): (usize, bool),
    ) {
        let last = wide.wrapping_sub(1);
        let before = self.last == left.checked_sub(step) && left > 0;
        self.last = Some(left);
        self.wide = wide.wrapping_sub(left).min(step);
        for (i, row) in self.all.iter_mut().enumerate().take(self.high.wrapping_add(AROUND * 2)) {
            // Which row it is, no more than two before the strip or after it, and in the picture.
            let own = if i < AROUND {
                if strip == 0 { None } else { Some(i.saturating_sub(1)) }
            } else if i >= self.high.wrapping_add(AROUND) && more {
                let far = i.wrapping_sub(self.high).wrapping_sub(AROUND).min(1);
                Some(far.wrapping_add(2))
            } else {
                None
            };
            let from = if let Some(which) = own {
                at::<&[u16]>(&around, which)
            } else {
                let y = i.saturating_sub(AROUND).min(self.high.wrapping_sub(1));
                rows.samples.get(y.wrapping_mul(rows.stride)..).unwrap_or_default()
            };
            if before && let Some((first, rest)) = row.split_at_mut_checked(step) {
                // (Its last three are the first three of this one.)
                first.iter_mut().zip(rest).take(AROUND).for_each(|(slot, v)| *slot = *v);
            }
            let first = if before { AROUND } else { 0 };
            let all = self.wide.wrapping_add(AROUND * 2);
            for (j, slot) in (0..AROUND).zip(row.iter_mut()).skip(first) {
                *slot = at::<u16>(from, left.wrapping_add(j).saturating_sub(AROUND)).cast_signed();
            }
            // (What there is of the picture, and after its last sample that one again.)
            let own = from.get(left..=last).unwrap_or_default();
            let edge = own.last().copied().unwrap_or(0).cast_signed();
            let to = row.get_mut(AROUND..all).unwrap_or_default();
            to.iter_mut().zip(own).for_each(|(slot, v)| *slot = v.cast_signed());
            to.iter_mut().skip(own.len()).for_each(|slot| *slot = edge);
        }
    }

    /// §7.17.4.
    fn wiener(&mut self, rows: &mut Rows<'_>, x: usize, [down, across]: [[i8; 3]; 2], depth: u8) {
        let taps = |own: [i8; 3]| {
            let [a, b, c] = own.map(i16::from);
            let middle = 128i16.wrapping_sub(a.wrapping_add(b).wrapping_add(c).wrapping_mul(2));
            [a, b, c, middle]
        };
        let (down, across) = (taps(down), taps(across));
        let depth = u32::from(depth);
        // How many bits are cut off after the first time, and after the second.
        let first = if depth == 12 { 5u32 } else { 3 };
        let second = 14u32.wrapping_sub(first);
        // (All these have 16 bits.)
        let offset = 1i16.wrapping_shl(depth.wrapping_add(6).wrapping_sub(first));
        let most = 1i32
            .wrapping_shl(depth.wrapping_add(8).wrapping_sub(first))
            .wrapping_sub(1)
            .wrapping_sub(offset.into());
        let (least, most) = (offset.wrapping_neg(), packed(most));
        let white = 1i16.wrapping_shl(depth).wrapping_sub(1);
        let high = self.high.wrapping_add(AROUND * 2);
        let round = 1i16.wrapping_shl(first) / 2;
        let up = 6u32.wrapping_sub(first);
        for (line, row) in self.rows.iter_mut().zip(&self.all).take(high) {
            let from = |j: usize| row.get(j..).and_then(<[i16]>::first_chunk).unwrap_or(&[0; WIDE]);
            seven::<6>(line, [0, 1, 2, 3, 4, 5, 6].map(from), across, 0, |sum, rest| {
                let v =
                    sum.wrapping_shl(up).wrapping_add(rest.wrapping_add(round).wrapping_shr(first));
                v.max(least).min(most)
            });
        }
        // (Numbers are from less one offset to three of them: less one, two of them are within 16 bits, as an offset is 2^13 at most. All
        // taps together are 128, and so many offsets are added again: after 7 bits are cut off, one.)
        let round = 1i16.wrapping_shl(second) / 2;
        let rest_bits = second.wrapping_sub(7);
        let again = offset.wrapping_shr(rest_bits);
        for (row, own) in rows.from(x, self.wide).zip(self.rows.windows(7)).take(self.high) {
            let Some(own) = own.first_chunk::<7>() else { continue };
            let mut made = [0i16; WIDE];
            seven::<7>(&mut made, own.each_ref(), down, offset, |sum, rest| {
                let v = sum.saturating_add(rest.wrapping_add(round).wrapping_shr(7));
                v.wrapping_shr(rest_bits).wrapping_add(again).max(0).min(white)
            });
            row.iter_mut().zip(made).for_each(|(slot, v)| *slot = v.cast_unsigned());
        }
    }

    /// §7.17.2.
    fn guided(&mut self, rows: &mut Rows<'_>, x: usize, (set, much): (u8, [i8; 2]), depth: u8) {
        let [first, first_strength, second, second_strength] = at::<[u16; 4]>(&SGR_PARAMS, set);
        if first > 0 {
            self.boxes(0, (first.into(), first_strength.into(), true), depth);
        }
        if second > 0 {
            self.boxes(1, (second.into(), second_strength.into(), false), depth);
        }
        let [one, two] = &self.made;
        let [w0, w1] = much.map(i32::from);
        let w2 = 128i32.wrapping_sub(w0).wrapping_sub(w1);
        let white = packed(1i32.wrapping_shl(depth.into()).wrapping_sub(1));
        let rows = rows.from(x, self.wide).zip(one.iter().zip(two.iter()));
        for (row, (one, two)) in rows.take(self.high) {
            for ((slot, &one), &two) in row.iter_mut().zip(one).zip(two) {
                let own = i32::from(*slot).wrapping_shl(4);
                let mut v = own.wrapping_mul(w1);
                v = v.wrapping_add(w0.wrapping_mul(if first > 0 { one } else { own }));
                v = v.wrapping_add(w2.wrapping_mul(if second > 0 { two } else { own }));
                let v = v.wrapping_add(1024).wrapping_shr(11);
                *slot = packed(v).max(0).min(white).cast_unsigned();
            }
        }
    }

    /// §7.17.3: each sample by the average of a square around it, and by how much there is in that. `odd`: only every
    /// second row of those is used.
    fn boxes(&mut self, which: usize, (reach, strength, odd): (usize, i64, bool), depth: u8) {
        let side = reach.wrapping_mul(2).wrapping_add(1);
        let count = u32::try_from(side.wrapping_mul(side)).unwrap_or(9);
        let scale = i64::from(count).wrapping_mul(count.into()).wrapping_mul(strength);
        let scale = (1i64 << 20).wrapping_add(scale / 2).checked_div(scale).unwrap_or(0);
        let scale = u32::try_from(scale).unwrap_or(0);
        let one = 4096u32.wrapping_add(count / 2).checked_div(count).unwrap_or(0);
        let shift = u32::from(depth).wrapping_sub(8);
        // Sums of samples next to each other, in each row there is...
        let rows = self.high.wrapping_add(AROUND * 2);
        for ([sums, squares], row) in self.sums.iter_mut().zip(&self.all).take(rows) {
            (*sums, *squares) = ([0; AVERAGED], [0; AVERAGED]);
            let own = row.map(|v| i32::from(v).cast_unsigned());
            let square = row.map(|v| i32::from(v).wrapping_mul(v.into()).cast_unsigned());
            for j in 0..side {
                let j = j.wrapping_add(2).wrapping_sub(reach);
                for (sums, all) in [(&mut *sums, &own), (&mut *squares, &square)] {
                    if let Some(all) = all.get(j..).and_then(<[u32]>::first_chunk::<AVERAGED>) {
                        sums.iter_mut().zip(all).for_each(|(sum, &v)| *sum = sum.wrapping_add(v));
                    }
                }
            }
        }
        // ... and then of rows. (Of 25 squares of 12 bits: 29 bits.)
        for (i, [flat, average]) in (0..self.high.wrapping_add(2)).zip(&mut self.flat) {
            if odd && i & 1 == 1 {
                continue;
            }
            let (mut sums, mut squares) = ([0u32; AVERAGED], [0u32; AVERAGED]);
            for own in self.sums.iter().skip(i.wrapping_add(2).wrapping_sub(reach)).take(side) {
                let own = own[0].iter().zip(&own[1]);
                for ((sum, square), (&a, &b)) in sums.iter_mut().zip(&mut squares).zip(own) {
                    *sum = sum.wrapping_add(a);
                    *square = square.wrapping_add(b);
                }
            }
            // How much there is around it, as of 8 bits, and how flat that is.
            let half = 1u32.wrapping_shl(shift) / 2;
            let half_square = 1u32.wrapping_shl(shift.wrapping_mul(2)) / 2;
            for (square, &sum) in squares.iter_mut().zip(&sums) {
                let a = square.wrapping_add(half_square).wrapping_shr(shift.wrapping_mul(2));
                let d = sum.wrapping_add(half).wrapping_shr(shift);
                let much = a.wrapping_mul(count).saturating_sub(d.wrapping_mul(d));
                *square = much.wrapping_mul(scale).wrapping_add(1 << 19).wrapping_shr(20);
            }
            let slots = flat.iter_mut().zip(average);
            for ((flat, average), (&much, &sum)) in slots.zip(squares.iter().zip(&sums)) {
                let much = u32::from(at::<u16>(
                    &self.flat_of,
                    usize::try_from(much.min(255)).unwrap_or(0),
                ));
                *flat = much.cast_signed();
                // (No more than 32 bits, as there is at least one of the 256.)
                let own = 256u32.wrapping_sub(much).wrapping_mul(sum).wrapping_mul(one);
                *average = own.wrapping_add(2048).wrapping_shr(12).cast_signed();
            }
        }
        let Some(made) = self.made.get_mut(which) else { return };
        for (i, (line, row)) in
            (0..self.high).zip(made.iter_mut().zip(self.all.iter().skip(AROUND)))
        {
            let around = self.flat.get(i..).unwrap_or_default();
            let [first, second, third, ..] = around else { continue };
            let own = row.get(AROUND..).unwrap_or_default();
            match (odd, i & 1 == 1) {
                // (Odd rows, counted from the first of the strip, are even here.)
                (true, false) => weigh::<9>(line, own, [(first, [5, 6]), (third, [5, 6])]),
                (true, true) => weigh::<8>(line, own, [(second, [5, 6])]),
                _ => weigh::<9>(line, own, [(first, [3, 4]), (second, [4, 4]), (third, [3, 4])]),
            }
        }
    }
}

/// What samples are made with those around them: `rows` are how flat it is, and the average of that much, and what those
/// at the sides count, and the one in the middle. Of 2 to the power of `BITS`.
fn weigh<'a, const BITS: u32>(
    line: &mut [i32; WIDE],
    own: &[i16],
    rows: impl IntoIterator<Item = (&'a [[i32; AVERAGED]; 2], [i32; 2])>,
) {
    let (mut flat, mut average) = ([0i32; WIDE], [0i32; WIDE]);
    for ([one, two], [side, middle]) in rows {
        for (sums, all) in [(&mut flat, one), (&mut average, two)] {
            let places = all.iter().zip(all.iter().skip(1)).zip(all.iter().skip(2));
            for (sum, ((&a, &b), &c)) in sums.iter_mut().zip(places) {
                let sides = a.wrapping_add(c).wrapping_mul(side);
                *sum = sum.wrapping_add(sides).wrapping_add(b.wrapping_mul(middle));
            }
        }
    }
    for ((slot, &v), (flat, average)) in line.iter_mut().zip(own).zip(flat.into_iter().zip(average))
    {
        let v = flat.wrapping_mul(v.into()).wrapping_add(average);
        *slot = v.wrapping_add(1i32.wrapping_shl(BITS) / 2).wrapping_shr(BITS);
    }
}

#[cfg(test)]
mod tests {
    use super::{AROUND, HIGH, Part, Rows, WIDE};

    /// §7.17.4 as it is written, in numbers that have room for anything.
    #[expect(
        clippy::arithmetic_side_effects,
        reason = "a test: numbers of 64 bits, made of a few of 12"
    )]
    fn plain(all: &[Vec<i64>], (x, y): (usize, usize), taps: [[i8; 3]; 2], depth: u32) -> i64 {
        let whole = |taps: [i8; 3]| {
            let [first, next, last] = taps.map(i64::from);
            [first, next, last, 128 - 2 * (first + next + last), last, next, first]
        };
        let (down, across) = (whole(taps[0]), whole(taps[1]));
        let first = if depth == 12 { 5 } else { 3 };
        let second = 14 - first;
        let offset = 1i64 << (depth + 6 - first);
        let most = (1i64 << (depth + 8 - first)) - 1 - offset;
        let row = |row: &Vec<i64>| {
            let sum: i64 = across.iter().zip(&row[x..]).map(|(tap, v)| tap * v).sum();
            ((sum + (1 << first) / 2) >> first).clamp(-offset, most)
        };
        let sum: i64 = down.iter().zip(&all[y..]).map(|(tap, own)| tap * row(own)).sum();
        ((sum + (1 << second) / 2) >> second).clamp(0, (1 << depth) - 1)
    }

    /// With taps as large and as small as they can be, and samples black or white by chance, or as is worst for the taps.
    #[test]
    fn sums_that_do_not_fit_are_black_or_white_all_the_same() {
        let mut state = 7u32;
        let mut part = Part::new().unwrap();
        (part.wide, part.high) = (WIDE, HIGH);
        let ends = [[-5, -23, -17], [10, 8, 46], [-5, -23, 46], [10, 8, -17], [3, -7, 15]];
        for depth in [8u8, 10, 12] {
            let white = (1i64 << depth) - 1;
            for down in ends {
                for across in ends {
                    for kind in 0..3usize {
                        // (Where a tap is less than 0, in both ways or not.)
                        let less = |taps: [i8; 3], at: usize| {
                            [taps[0], taps[1], taps[2], 1, taps[2], taps[1], taps[0], 1][at % 8] < 0
                        };
                        let mut all = vec![vec![0i64; WIDE + AROUND * 2]; HIGH + AROUND * 2];
                        for (y, row) in all.iter_mut().enumerate() {
                            for (x, v) in row.iter_mut().enumerate() {
                                state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                                let is_white = match kind {
                                    0 => state >> 16 & 1 == 0,
                                    1 => less(down, y) == less(across, x),
                                    _ => less(down, y) != less(across, x),
                                };
                                *v = if is_white { white } else { 0 };
                            }
                        }
                        for (slots, row) in part.all.iter_mut().zip(&all) {
                            for (slot, v) in slots.iter_mut().zip(row) {
                                *slot = i16::try_from(*v).unwrap();
                            }
                        }
                        let mut samples = vec![0u16; WIDE * HIGH];
                        let mut rows = Rows { samples: &mut samples, stride: WIDE };
                        part.wiener(&mut rows, 0, [down, across], depth);
                        for (at, &own) in samples.iter().enumerate() {
                            let wanted =
                                plain(&all, (at % WIDE, at / WIDE), [down, across], depth.into());
                            assert_eq!(
                                i64::from(own),
                                wanted,
                                "{depth} {down:?} {across:?} {kind} {at}"
                            );
                        }
                    }
                }
            }
        }
    }
}
