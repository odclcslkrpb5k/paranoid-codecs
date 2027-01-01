//! Rows of macroblocks (§9.4, §10).

use crate::Chroma;
use crate::codes::{Bits, Broken, TABLES, Table};
use crate::header::{Header, SIDE};
use crate::tables::Weights;
use paranoid_dct::fine;

/// Where the numbers of a block belong, in their order, a column after the other (figure 50, whose lines are across).
const SCAN: [u8; 64] = [
    0, 8, 1, 2, 9, 16, 24, 17, 10, 3, 4, 11, 18, 25, 32, 40, 33, 26, 19, 12, 5, 6, 13, 20, 27, 34,
    41, 48, 56, 49, 42, 35, 28, 21, 14, 7, 15, 22, 29, 36, 43, 50, 57, 58, 51, 44, 37, 30, 23, 31,
    38, 45, 52, 59, 60, 53, 46, 39, 47, 54, 61, 62, 55, 63,
];
/// What red, green and blue have of the two colours, in 2^16ths: 1.5748 of the second; -0.187324 of the first and -0.468124 of the second; and
/// 1.8556 of the first (formula 9.2).
const RED: i32 = 103_206;
const GREEN: [i32; 2] = [-12_276, -30_679];
const BLUE: i32 = 121_609;
/// By how many bits more the samples are made that are turned into others, so that they are rounded once.
const MORE: u32 = 2;

/// Samples of a block, line after line.
type Square = [[u16; 8]; 8];
/// How many blocks a macroblock has at the most: four of each of three planes.
const MOST: usize = 12;

/// A plane, and where a row of macroblocks goes in it: from its first line on.
#[derive(Debug)]
pub(crate) struct Goal<'a> {
    pub(crate) samples: &'a mut [u16],
    /// How far it is from a line to the next: twice as far in a field.
    pub(crate) step: usize,
    /// How many samples and lines there are: fewer than the macroblocks have at the right and at the bottom.
    pub(crate) wide: usize,
    pub(crate) high: usize,
}

impl Goal<'_> {
    /// A block whose first sample is there, and whose lines are so many apart.
    #[inline]
    fn put(&mut self, (x, y): (usize, usize), apart: usize, own: &Square) {
        let mut y = y;
        for own in own {
            if y >= self.high {
                return;
            }
            let at = y.wrapping_mul(self.step).wrapping_add(x);
            y = y.wrapping_add(apart);
            let Some(line) = self.samples.get_mut(at..) else { return };
            match line.first_chunk_mut::<8>() {
                Some(line) if x.wrapping_add(8) <= self.wide => *line = *own,
                _ => {
                    for (to, own) in line.iter_mut().zip(own).take(self.wide.saturating_sub(x)) {
                        *to = *own;
                    }
                }
            }
        }
    }

    /// All the same from there on to the right.
    fn fill(&mut self, x: usize, own: u16) {
        for line in self.samples.chunks_mut(self.step.max(1)).take(self.high) {
            for to in line.get_mut(..self.wide).and_then(|own| own.get_mut(x..)).unwrap_or_default()
            {
                *to = own;
            }
        }
    }
}

/// A row's numbers, as they come.
struct Row<'a> {
    bits: Bits<'a>,
    table: &'static Table,
    weights: [&'static Weights; 2],
    /// By how much numbers are divided, as a power of 2, and by how much they are multiplied then: the transform wants them from -2^14 to 2^14.
    down: u32,
    up: u32,
    /// The largest number, and how many bits say by how many times 64 one is larger (table 12, annex A).
    most: i32,
    more: u32,
    depth: u32,
    /// The first numbers of the last blocks: of light, of the two colours, and of alpha.
    firsts: [i32; 4],
}

impl Row<'_> {
    /// Samples of so many bits of the next block, whose quantizer is this. `plane` counts as [`Self::firsts`].
    fn block(&mut self, plane: usize, scale: i32, depth: u32) -> Result<Square, Broken> {
        let first = self.firsts.get_mut(plane).ok_or(Broken)?;
        *first = first.wrapping_add(self.bits.first(self.table));
        let least = self.most.wrapping_neg().wrapping_sub(1);
        let made = |own: i32| {
            i16::try_from(own.max(least).min(self.most).wrapping_shl(self.up)).unwrap_or(0)
        };
        let mut all = [0i16; 64];
        let [start, ..] = &mut all;
        *start = made(*first);
        let [light, colours] = self.weights;
        let weights = if plane == 1 || plane == 2 { colours } else { light };
        // (Half of what it is divided by.)
        let half = 1i32.wrapping_shl(self.down.wrapping_sub(1));
        let mut at = 0usize;
        while let Some((run, size, is_less)) = self.bits.number(self.table, self.more) {
            at = at.wrapping_add(run).wrapping_add(1);
            // (After the last number comes the end, and nothing else.)
            let to = usize::from(*SCAN.get(at).ok_or(Broken)?);
            // (Weights are in lines across, and numbers in columns.)
            let turned = to.wrapping_shr(3) | to.wrapping_shl(3) & 63;
            let weight = weights.get(turned).copied().map_or(0, i32::from).wrapping_mul(scale);
            let more = if weight == 1i32.wrapping_shl(self.down) { 0 } else { half };
            let own = size
                .wrapping_mul(weight)
                .wrapping_add(weight.wrapping_mul(quarters()).wrapping_shr(2))
                .wrapping_add(more)
                .wrapping_shr(self.down);
            let own = made(if is_less { own.wrapping_neg() } else { own });
            *all.get_mut(to).ok_or(Broken)? = own;
        }
        // (Where there are no more bytes noughts are read, which never end a block: so it has come past its last number, and not here. A test of
        // `codes` looks.)
        Ok(if at == 0 { fine::flat(&all, depth) } else { fine::samples(&all, depth) })
    }
}

/// By how many quarters of a step a number is larger than the least that is stored so: to the middle (formula 10.1).
pub(crate) const MIDDLE: i32 = 2;

#[cfg(not(test))]
const fn quarters() -> i32 {
    MIDDLE
}

/// `FFmpeg` takes three, against all editions of the standard: a test that compares with it does so too.
#[cfg(test)]
pub(crate) fn quarters() -> i32 {
    QUARTERS.get()
}

#[cfg(test)]
std::thread_local! {
    pub(crate) static QUARTERS: std::cell::Cell<i32> = const { std::cell::Cell::new(MIDDLE) };
}

/// Which plane each block of a macroblock is of, and where in it, in blocks (tables 2 to 4).
type Places = &'static [(usize, usize, usize)];
/// Of 4:2:0: four blocks of light, and one of each colour (table 2).
const QUARTER: Places = &[(0, 0, 0), (0, 1, 0), (1, 0, 0), (2, 0, 0), (0, 0, 1), (0, 1, 1)];
/// Of 4:2:2: four of light, and two of each colour, in two halves (table 3).
const HALF: Places =
    &[(0, 0, 0), (0, 1, 0), (1, 0, 0), (2, 0, 0), (0, 0, 1), (0, 1, 1), (1, 0, 1), (2, 0, 1)];
/// Of 4:4:4: four of each, in two halves (table 4).
const FULL: Places = &[
    (0, 0, 0),
    (0, 1, 0),
    (1, 0, 0),
    (1, 1, 0),
    (2, 0, 0),
    (2, 1, 0),
    (0, 0, 1),
    (0, 1, 1),
    (1, 0, 1),
    (1, 1, 1),
    (2, 0, 1),
    (2, 1, 1),
];

/// Turns light and two colours, of [`MORE`] bits more, into red, green and blue.
fn turn(all: &mut [Square; MOST], depth: u32) {
    let middle = 1i32.wrapping_shl(depth.wrapping_add(MORE).wrapping_sub(1));
    let most = 1i32.wrapping_shl(depth).wrapping_sub(1);
    let (first, second) = all.split_at_mut(6);
    for half in [first, second] {
        let [y0, y1, b0, b1, r0, r1] = half else { return };
        for (light, blue, red) in [(y0, b0, r0), (y1, b1, r1)] {
            let lines = light.as_flattened_mut().iter_mut();
            let others = blue.as_flattened_mut().iter_mut().zip(red.as_flattened_mut());
            for (light, (blue, red)) in lines.zip(others) {
                let own = i32::from(*light).wrapping_shl(16);
                let [first, second] =
                    [&*blue, &*red].map(|own| i32::from(*own).wrapping_sub(middle));
                let [less, more] = GREEN;
                let made = |own: i32| {
                    let half = 1i32.wrapping_shl(MORE.wrapping_add(15));
                    let own = own.wrapping_add(half).wrapping_shr(MORE.wrapping_add(16));
                    u16::try_from(own.clamp(0, most)).unwrap_or(0)
                };
                *light = made(own.wrapping_add(second.wrapping_mul(RED)));
                let green = first.wrapping_mul(less).wrapping_add(second.wrapping_mul(more));
                let last = made(own.wrapping_add(first.wrapping_mul(BLUE)));
                *blue = made(own.wrapping_add(green));
                *red = last;
            }
        }
    }
}

/// A row of macroblocks of its planes, and of alpha: whether it is whole. What is not there of it is grey, and may not be seen through.
pub(crate) fn row(
    header: &Header<'_>,
    data: &[u8],
    planes: &mut [Goal<'_>; 3],
    alpha: Option<&mut Goal<'_>>,
) -> bool {
    let [first, ..] = &TABLES;
    let is_fine = header.depth > 8;
    let mut row = Row {
        bits: Bits::new(data),
        table: TABLES.get(header.book()).unwrap_or(first),
        weights: header.weights(),
        down: header.divisor(),
        up: if is_fine { 2 } else { 4 },
        most: if is_fine { 4095 } else { 1023 },
        more: if is_fine { 6 } else { 4 },
        depth: header.depth,
        firsts: [0; 4],
    };
    let across = header.size().0.div_ceil(SIDE);
    let mut is_whole = true;
    for at in 0..across {
        if !is_whole || macroblock(&mut row, header, at, planes).is_err() {
            is_whole = false;
            let side = if header.chroma == Chroma::Full { SIDE } else { SIDE / 2 };
            for (to, side) in planes.iter_mut().zip([SIDE, side, side]) {
                to.fill(at.saturating_mul(side), header.grey());
            }
            break;
        }
    }
    let Some(to) = alpha else { return is_whole };
    for at in 0..across {
        let own = if is_whole { see_through(&mut row, header, at, to) } else { Err(Broken) };
        if own.is_err() {
            is_whole = false;
            to.fill(at.saturating_mul(SIDE), header.opaque());
            break;
        }
    }
    is_whole
}

fn macroblock(
    row: &mut Row<'_>,
    header: &Header<'_>,
    at: usize,
    planes: &mut [Goal<'_>; 3],
) -> Result<(), Broken> {
    let head = row.bits.read(12);
    let (mut scale, mut is_apart) = (head.wrapping_shr(1).cast_signed(), false);
    if header.is_mixed() {
        // (Of this kind the first bit says that its lines are those of one field and then of the other.)
        is_apart = scale >= 1 << 10;
        scale &= (1 << 10) - 1;
    }
    if scale == 0 {
        return Err(Broken);
    }
    let (blocks, side) = match header.chroma {
        Chroma::Quarter => (QUARTER, SIDE / 2),
        Chroma::Half => (HALF, SIDE / 2),
        Chroma::Full => (FULL, SIDE),
    };
    let depth = row.depth;
    if header.is_rgb && head & 1 > 0 {
        let mut all = [[[0; 8]; 8]; MOST];
        for (to, (plane, ..)) in all.iter_mut().zip(blocks) {
            *to = row.block(*plane, scale, depth.wrapping_add(MORE))?;
        }
        turn(&mut all, depth);
        for (own, (plane, x, y)) in all.iter().zip(blocks) {
            let to = planes.get_mut(*plane).ok_or(Broken)?;
            let x = at.wrapping_mul(SIDE).wrapping_add(x.wrapping_mul(8));
            to.put((x, y.wrapping_mul(8)), 1, own);
        }
        return Ok(());
    }
    for (plane, x, y) in blocks {
        let own = row.block(*plane, scale, depth)?;
        let to = planes.get_mut(*plane).ok_or(Broken)?;
        let side = if *plane == 0 { SIDE } else { side };
        let x = at.wrapping_mul(side).wrapping_add(x.wrapping_mul(8));
        let (y, apart) = if is_apart { (*y, 2) } else { (y.wrapping_mul(8), 1) };
        to.put((x, y), apart, &own);
    }
    Ok(())
}

/// How opaque the samples of a macroblock are.
fn see_through(
    row: &mut Row<'_>,
    header: &Header<'_>,
    at: usize,
    to: &mut Goal<'_>,
) -> Result<(), Broken> {
    let x = at.wrapping_mul(SIDE);
    if header.is_lossless {
        let all = lossless(&mut row.bits, header.depth)?;
        let (rows, _) = all.as_chunks::<8>();
        for (own, number) in rows.iter().zip(0usize..) {
            let (x, y) = (x.wrapping_add((number & 1).wrapping_mul(8)), number.wrapping_shr(1));
            // (A line of a block that has no others.)
            let line = y.wrapping_mul(to.step).wrapping_add(x);
            let wide = to.wide.saturating_sub(x);
            if y < to.high {
                let line = to.samples.get_mut(line..).unwrap_or_default();
                for (to, own) in line.iter_mut().zip(own).take(wide) {
                    *to = *own;
                }
            }
        }
        return Ok(());
    }
    let scale = row.bits.read(12).wrapping_shr(1).cast_signed();
    if scale == 0 {
        return Err(Broken);
    }
    for (x_block, y) in [(0, 0), (8, 0), (0, 8), (8, 8)] {
        let own = row.block(3, scale, row.depth)?;
        to.put((x.wrapping_add(x_block), y), 1, &own);
    }
    Ok(())
}

/// A macroblock of alpha as it was: its samples one by one, or differences and how often each comes (§9.4.1.3, §10.4). Every other line goes from
/// the right to the left.
fn lossless(bits: &mut Bits<'_>, depth: u32) -> Result<[u16; SIDE * SIDE], Broken> {
    let mut all = [0u16; SIDE * SIDE];
    let mut put = |count: usize, own: u32| {
        let at = if count & SIDE > 0 { count ^ (SIDE - 1) } else { count };
        if let Some(to) = all.get_mut(at) {
            *to = u16::try_from(own).unwrap_or(0);
        }
    };
    let mask = 1u32.wrapping_shl(depth).wrapping_sub(1);
    let mut count = 0usize;
    if bits.read(4) & 1 == 0 {
        while count < SIDE * SIDE {
            put(count, bits.read(depth));
            count = count.wrapping_add(1);
        }
    }
    let (mut last, mut before) = (mask >> 1, mask >> 1);
    while count < SIDE * SIDE {
        let is_steady = bits.read(1) > 0;
        // (Up to 256 of them: 9 bits.)
        let long = bits.count(false);
        if long > 8 {
            return Err(Broken);
        }
        let more = if long > 0 { bits.read(long) } else { 0 };
        let times = usize::try_from(1u32.wrapping_shl(long) | more).unwrap_or(0);
        let code = if bits.read(1) > 0 {
            let rest = (depth >> 1).wrapping_sub(2);
            bits.count(true).wrapping_shl(rest) | bits.read(rest)
        } else {
            bits.read(depth)
        };
        let change = code.wrapping_shr(1);
        let change = if code & 1 > 0 { mask.wrapping_sub(change) } else { change };
        let end = count.wrapping_add(times);
        if end > SIDE * SIDE || code > mask || bits.is_over() {
            return Err(Broken);
        }
        while count < end {
            let from = if is_steady { last.wrapping_mul(2).wrapping_sub(before) } else { last };
            (before, last) = (last, from.wrapping_add(change) & mask);
            put(count, last);
            count = count.wrapping_add(1);
        }
    }
    if bits.is_over() { Err(Broken) } else { Ok(all) }
}

#[cfg(test)]
mod tests {
    use super::SCAN;

    /// Figure 50: which number is at each place, a line after the other.
    const FIGURE: [u8; 64] = [
        0, 1, 5, 6, 14, 15, 27, 28, 2, 4, 7, 13, 16, 26, 29, 42, 3, 8, 12, 17, 25, 30, 41, 43, 9,
        11, 18, 24, 31, 40, 44, 53, 10, 19, 23, 32, 39, 45, 52, 54, 20, 22, 33, 38, 46, 51, 55, 60,
        21, 34, 37, 47, 50, 56, 59, 61, 35, 36, 48, 49, 57, 58, 62, 63,
    ];

    #[test]
    fn numbers_go_where_the_figure_has_them() {
        for (number, place) in (0u8..).zip(SCAN) {
            let (across, down) = (place / 8, place % 8);
            assert_eq!(FIGURE[usize::from(down * 8 + across)], number);
        }
    }
}
