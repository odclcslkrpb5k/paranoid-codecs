//! Frames stretched to their full width (§7.16), and mended (§7.17).

use crate::apart::{next, rooms, worth};
use crate::frame::Frame;
use crate::predict::Plane;
use crate::tables::{SGR_PARAMS, UPSCALE_FILTER};
use crate::tile::{Map, Mend, at, size};
use crate::{Error, many};
use std::sync::Mutex;

/// Rows of a plane as they were before the filter along lines: two before and two after each place where one strip
/// of 64 ends and the next begins.
pub(crate) struct Kept {
    rows: Vec<u16>,
    wide: usize,
}

/// How far strips begin before every 64th row.
const EARLY: usize = 8;
/// The most rows and columns that are mended at once, and those around them that are looked at.
const HIGH: usize = 64;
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
struct Part {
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
    fn new() -> Result<Self, Error> {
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

/// The rows of a strip, so far from each other.
struct Rows<'r> {
    samples: &'r mut [u16],
    stride: usize,
}

impl Rows<'_> {
    /// So many samples of each, from a column on.
    fn from(&mut self, x: usize, wide: usize) -> impl Iterator<Item = &mut [u16]> {
        let rows = self.samples.chunks_mut(self.stride.max(1));
        rows.map(move |row| row.get_mut(x..x.wrapping_add(wide)).unwrap_or_default())
    }
}

/// Mends planes, on up to so many threads: no strip of rows has to do with another, but for the rows that were kept.
pub(crate) fn mend<'a>(
    frame: &Frame,
    map: &Map,
    planes: impl Iterator<Item = (&'a mut Plane, Whole<'a>)> + Send,
    depth: u8,
    threads: usize,
) -> Result<(), Error> {
    let strips = planes.flat_map(|(plane, whole)| {
        let step = HIGH.wrapping_shr(whole.halved);
        let early = EARLY.wrapping_shr(whole.halved);
        let stride = plane.stride;
        let first = stride.wrapping_mul(step.wrapping_sub(early)).min(plane.samples.len());
        let (first, rest) = plane.samples.split_at_mut_checked(first).unwrap_or_default();
        let all = std::iter::once(first).chain(rest.chunks_mut(stride.wrapping_mul(step).max(1)));
        let count = whole.size.1.wrapping_add(early).div_ceil(step.max(1));
        all.zip(0..count).map(move |(samples, strip)| (Rows { samples, stride }, strip, whole))
    });
    let mut rooms = rooms(worth(frame, threads), Part::new)?;
    let left = Mutex::new(strips);
    let work = |part: &mut Part| {
        while let Some((mut rows, strip, whole)) = next(&left) {
            part.strip((frame, map), &mut rows, strip, &whole, depth);
        }
    };
    crate::parallel::run(&mut rooms, work);
    // (All of it, if there was no room for threads.)
    rooms.first_mut().into_iter().for_each(work);
    Ok(())
}

/// Adds a line, so many times. (By itself, so that it is done to many at once.)
#[inline(never)]
fn add_line(sums: &mut [i32; WIDE], line: &[i16; WIDE], much: i16) {
    for (sum, &v) in sums.iter_mut().zip(line) {
        *sum = sum.wrapping_add(i32::from(v).wrapping_mul(much.into()));
    }
}

impl Part {
    /// One strip of a plane; the first is less high.
    fn strip(
        &mut self,
        (frame, map): (&Frame, &Map),
        rows: &mut Rows<'_>,
        strip: usize,
        whole: &Whole<'_>,
        depth: u8,
    ) {
        let Whole { number, kept, size: (wide, high), halved } = *whole;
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
            self.take((rows, kept), (left, wide, wide_step), (strip, end < high));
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
        (rows, kept): (&Rows<'_>, &Kept),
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
                if strip == 0 {
                    None
                } else {
                    Some(strip.wrapping_sub(1).wrapping_mul(4).wrapping_add(i.saturating_sub(1)))
                }
            } else if i >= self.high.wrapping_add(AROUND) && more {
                let far = i.wrapping_sub(self.high).wrapping_sub(AROUND).min(1);
                Some(strip.wrapping_mul(4).wrapping_add(2).wrapping_add(far))
            } else {
                None
            };
            let from = if let Some(which) = own {
                kept.row(which)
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
            let own = from.get(left..=last).unwrap_or_default();
            let edge = own.last().copied().unwrap_or(0);
            let own = own.iter().copied().chain(std::iter::repeat_n(edge, AROUND));
            for (slot, v) in row.iter_mut().take(all).skip(AROUND).zip(own) {
                *slot = v.cast_signed();
            }
        }
    }

    /// §7.17.4.
    fn wiener(&mut self, rows: &mut Rows<'_>, x: usize, [down, across]: [[i8; 3]; 2], depth: u8) {
        let taps = |own: [i8; 3]| {
            let [a, b, c] = own.map(i16::from);
            let middle = 128i16.wrapping_sub(a.wrapping_add(b).wrapping_add(c).wrapping_mul(2));
            [a, b, c, middle, c, b, a]
        };
        let (down, across) = (taps(down), taps(across));
        let depth = u32::from(depth);
        // How many bits are cut off after the first time, and after the second.
        let first = if depth == 12 { 5u32 } else { 3 };
        let second = 14u32.wrapping_sub(first);
        let offset = 1i32.wrapping_shl(depth.wrapping_add(6).wrapping_sub(first));
        let most = 1i32
            .wrapping_shl(depth.wrapping_add(8).wrapping_sub(first))
            .wrapping_sub(1)
            .wrapping_sub(offset);
        let white = 1i32.wrapping_shl(depth).wrapping_sub(1);
        let high = self.high.wrapping_add(AROUND * 2);
        for (line, row) in self.rows.iter_mut().zip(&self.all).take(high) {
            let mut sums = [1i32.wrapping_shl(first) / 2; WIDE];
            for (j, much) in (0..7usize).zip(across) {
                if let Some(own) = row.get(j..).and_then(<[i16]>::first_chunk) {
                    add_line(&mut sums, own, much);
                }
            }
            for (slot, sum) in line.iter_mut().zip(sums) {
                let v = sum.wrapping_shr(first).max(offset.wrapping_neg()).min(most);
                *slot = i16::try_from(v).unwrap_or(0);
            }
        }
        for (row, own) in rows.from(x, self.wide).zip(self.rows.windows(7)).take(self.high) {
            let mut sums = [1i32.wrapping_shl(second) / 2; WIDE];
            for (line, much) in own.iter().zip(down) {
                add_line(&mut sums, line, much);
            }
            for (slot, sum) in row.iter_mut().zip(sums) {
                *slot = u16::try_from(sum.wrapping_shr(second).max(0).min(white)).unwrap_or(0);
            }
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
        let white = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
        let rows = rows.from(x, self.wide).zip(one.iter().zip(two.iter()));
        for (row, (one, two)) in rows.take(self.high) {
            for ((slot, &one), &two) in row.iter_mut().zip(one).zip(two) {
                let own = i32::from(*slot).wrapping_shl(4);
                let mut v = own.wrapping_mul(w1);
                v = v.wrapping_add(w0.wrapping_mul(if first > 0 { one } else { own }));
                v = v.wrapping_add(w2.wrapping_mul(if second > 0 { two } else { own }));
                let v = v.wrapping_add(1024).wrapping_shr(11);
                *slot = u16::try_from(v.max(0).min(white)).unwrap_or(0);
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
