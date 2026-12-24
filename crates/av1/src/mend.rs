//! Frames stretched to their full width (§7.16), and mended (§7.17).
#![expect(
    clippy::similar_names,
    clippy::many_single_char_names,
    clippy::large_stack_arrays,
    reason = "a place in a plane; names of the specification; and 38 KB at most, for one square"
)]

use crate::frame::Frame;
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

/// A part of a strip with three samples around it.
struct Part {
    all: [[u16; WIDE + AROUND * 2]; HIGH + AROUND * 2],
    wide: usize,
    high: usize,
    /// Where the part before this one began, if it was mended: its last samples are taken from here, as they were.
    last: Option<usize>,
}

/// Mends a plane; `kept` are its rows before the filter along lines.
pub(crate) fn mend(
    frame: &Frame,
    map: &Map,
    (plane, number): (&mut Plane, usize),
    kept: &Kept,
    ((wide, high), halved): ((usize, usize), u32),
    depth: u8,
) {
    let mends = map.mends.get(number).map_or(&[][..], |own| &own[..]);
    let across = size(at(&map.mends_across, number)).max(1);
    let down = mends.len().checked_div(across).unwrap_or(0);
    let shift = at(&frame.mending_size, number);
    let early = EARLY.wrapping_shr(halved);
    let step = HIGH.wrapping_shr(halved);
    let mut part =
        Part { all: [[0; WIDE + AROUND * 2]; HIGH + AROUND * 2], wide: 0, high: 0, last: None };
    let mut top = 0usize;
    let mut strip = 0usize;
    while top < high {
        let end = strip.wrapping_add(1).wrapping_mul(step).wrapping_sub(early).min(high);
        let unit_row = top.wrapping_add(early).wrapping_shr(shift).min(down.wrapping_sub(1));
        let wide_step = WIDE.min(1usize.wrapping_shl(shift));
        part.last = None;
        for left in (0..wide).step_by(wide_step.max(1)) {
            let unit = left.wrapping_shr(shift).min(across.wrapping_sub(1));
            let own: Mend = at(mends, unit_row.wrapping_mul(across).wrapping_add(unit));
            if own == Mend::None {
                continue;
            }
            part.high = end.wrapping_sub(top);
            part.take((plane, kept), (left, wide, wide_step), (top, strip, end, high));
            match own {
                Mend::Wiener(taps) => part.wiener(plane, (left, top), taps, depth),
                Mend::Guided(set, much) => part.guided(plane, (left, top), (set, much), depth),
                Mend::None => {}
            }
        }
        top = end;
        strip = strip.wrapping_add(1);
    }
}

fn rounded(v: i64, bits: u32) -> i64 {
    v.wrapping_add(1i64.wrapping_shl(bits) / 2).wrapping_shr(bits)
}

impl Part {
    /// §7.17.6: samples as they are to be seen by the filters.
    fn take(
        &mut self,
        (plane, kept): (&Plane, &Kept),
        (left, wide, step): (usize, usize, usize),
        (top, strip, end, high): (usize, usize, usize, usize),
    ) {
        let last = wide.wrapping_sub(1);
        let before = self.last == left.checked_sub(step) && left > 0;
        self.last = Some(left);
        self.wide = wide.wrapping_sub(left).min(step);
        for (i, row) in self.all.iter_mut().enumerate().take(self.high.wrapping_add(AROUND * 2)) {
            // Which row it is, no more than two before the strip or after it, and in the picture.
            let own = if i < AROUND {
                if top == 0 {
                    None
                } else {
                    Some(strip.wrapping_sub(1).wrapping_mul(4).wrapping_add(i.saturating_sub(1)))
                }
            } else if i >= self.high.wrapping_add(AROUND) && end < high {
                let far = i.wrapping_sub(self.high).wrapping_sub(AROUND).min(1);
                Some(strip.wrapping_mul(4).wrapping_add(2).wrapping_add(far))
            } else {
                None
            };
            let from = if let Some(which) = own {
                kept.row(which)
            } else {
                let y =
                    top.wrapping_add(i).saturating_sub(AROUND).max(top).min(end.wrapping_sub(1));
                plane.samples.get(y.wrapping_mul(plane.stride)..).unwrap_or_default()
            };
            if before {
                row.copy_within(step..step.wrapping_add(AROUND), 0);
            }
            let first = if before { AROUND } else { 0 };
            for (j, slot) in
                row.iter_mut().enumerate().take(self.wide.wrapping_add(AROUND * 2)).skip(first)
            {
                *slot = at(from, left.wrapping_add(j).saturating_sub(AROUND).min(last));
            }
        }
    }

    /// §7.17.4.
    fn wiener(
        &self,
        plane: &mut Plane,
        (x, y): (usize, usize),
        [down, across]: [[i8; 3]; 2],
        depth: u8,
    ) {
        let taps = |own: [i8; 3]| {
            let [a, b, c] = own.map(i32::from);
            let middle = 128i32.wrapping_sub(a.wrapping_add(b).wrapping_add(c).wrapping_mul(2));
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
        let mut lines = [[0i32; WIDE]; HIGH + AROUND * 2];
        for (line, row) in lines.iter_mut().zip(&self.all).take(self.high.wrapping_add(AROUND * 2))
        {
            for (slot, own) in line.iter_mut().zip(row.windows(7)).take(self.wide) {
                let sum = own.iter().zip(across).fold(0i32, |sum, (&v, much)| {
                    sum.wrapping_add(i32::from(v).wrapping_mul(much))
                });
                let sum = sum.wrapping_add(1i32.wrapping_shl(first) / 2).wrapping_shr(first);
                *slot = sum.max(offset.wrapping_neg()).min(most);
            }
        }
        for (row, own) in plane.rows(x, y, self.wide).zip(lines.windows(7)).take(self.high) {
            for (j, slot) in row.iter_mut().enumerate() {
                let sum = own.iter().zip(down).fold(0i32, |sum, (line, much)| {
                    sum.wrapping_add(at::<i32>(line, j).wrapping_mul(much))
                });
                let v = sum.wrapping_add(1i32.wrapping_shl(second) / 2).wrapping_shr(second);
                *slot = u16::try_from(v.max(0).min(white)).unwrap_or(0);
            }
        }
    }

    /// §7.17.2.
    fn guided(
        &self,
        plane: &mut Plane,
        place: (usize, usize),
        (set, much): (u8, [i8; 2]),
        depth: u8,
    ) {
        let [first, first_strength, second, second_strength] = at::<[u16; 4]>(&SGR_PARAMS, set);
        let mut made = [[[0i32; WIDE]; HIGH]; 2];
        let [one, two] = &mut made;
        if first > 0 {
            self.boxes(one, (first.into(), first_strength.into(), true), depth);
        }
        if second > 0 {
            self.boxes(two, (second.into(), second_strength.into(), false), depth);
        }
        let [w0, w1] = much.map(i32::from);
        let w2 = 128i32.wrapping_sub(w0).wrapping_sub(w1);
        let white = 1i32.wrapping_shl(depth.into()).wrapping_sub(1);
        let rows = plane.rows(place.0, place.1, self.wide).zip(one.iter().zip(two.iter()));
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
    fn boxes(
        &self,
        out: &mut [[i32; WIDE]; HIGH],
        (reach, strength, odd): (usize, i64, bool),
        depth: u8,
    ) {
        let side = reach.wrapping_mul(2).wrapping_add(1);
        let count = i64::try_from(side.wrapping_mul(side)).unwrap_or(9);
        let scale = count.wrapping_mul(count).wrapping_mul(strength);
        let scale = (1i64 << 20).wrapping_add(scale / 2).checked_div(scale).unwrap_or(0);
        let one = 4096i64.wrapping_add(count / 2).checked_div(count).unwrap_or(0);
        let shift = u32::from(depth).wrapping_sub(8);
        // How flat it is around each, and one more on each side: of 256, and that much of the average.
        let mut flat = [[(0i32, 0i32); WIDE + 2]; HIGH + 2];
        for (i, line) in (0..self.high.wrapping_add(2)).zip(&mut flat) {
            if odd && i & 1 == 1 {
                continue;
            }
            for (j, slot) in (0..self.wide.wrapping_add(2)).zip(line) {
                let (mut squares, mut sum) = (0i64, 0i64);
                let (top, left) =
                    (i.wrapping_add(2).wrapping_sub(reach), j.wrapping_add(2).wrapping_sub(reach));
                for row in self.all.iter().skip(top).take(side) {
                    for &v in row.iter().skip(left).take(side) {
                        let v = i64::from(v);
                        squares = squares.wrapping_add(v.wrapping_mul(v));
                        sum = sum.wrapping_add(v);
                    }
                }
                let a = rounded(squares, shift.wrapping_mul(2));
                let d = rounded(sum, shift);
                let p = a.wrapping_mul(count).wrapping_sub(d.wrapping_mul(d)).max(0);
                let z = rounded(p.wrapping_mul(scale), 20);
                let much = match z {
                    255.. => 256,
                    0 => 1,
                    _ => z
                        .wrapping_mul(256)
                        .wrapping_add(z / 2)
                        .checked_div(z.wrapping_add(1))
                        .unwrap_or(0),
                };
                let b = 256i64.wrapping_sub(much).wrapping_mul(sum).wrapping_mul(one);
                *slot =
                    (i32::try_from(much).unwrap_or(0), i32::try_from(rounded(b, 12)).unwrap_or(0));
            }
        }
        for (i, line) in (0..self.high).zip(out) {
            let bits = if odd && i & 1 == 1 { 8 } else { 9u32 };
            let own = self
                .all
                .get(i.wrapping_add(AROUND))
                .map_or(&[][..], |own| own.get(AROUND..).unwrap_or_default());
            for (j, (slot, &v)) in (0..self.wide).zip(line.iter_mut().zip(own)) {
                let (mut a, mut b) = (0i32, 0i32);
                for (down, line) in (0..3usize).zip(flat.iter().skip(i)) {
                    // (Odd rows, counted from the first of the strip, are even here.)
                    if odd && i.wrapping_add(down) & 1 == 1 {
                        continue;
                    }
                    for (over, &(much, average)) in (0..3usize).zip(line.iter().skip(j)) {
                        let weight = match (odd, over == 1, down == 1) {
                            (true, true, _) => 6,
                            (true, false, _) => 5,
                            (_, false, false) => 3,
                            _ => 4,
                        };
                        a = a.wrapping_add(much.wrapping_mul(weight));
                        b = b.wrapping_add(average.wrapping_mul(weight));
                    }
                }
                let v = i64::from(a).wrapping_mul(v.into()).wrapping_add(b.into());
                *slot = i32::try_from(rounded(v, bits)).unwrap_or(0);
            }
        }
    }
}
