//! The edges of blocks made smooth, once all of a picture is there.
#![expect(clippy::many_single_char_names, reason = "samples across an edge, one after the other")]

use crate::head::Version;
use crate::tables::{dither, edge, limit};

/// What smoothing needs to know of a macroblock.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Block {
    pub(crate) scale: u8,
    /// Guessed from samples beside it, or its first numbers told apart: its edges are smoothed more.
    pub(crate) is_strong: bool,
    /// Which blocks of brightness have numbers, as `pattern` says it.
    pub(crate) light: u16,
    /// The same, and those with an edge between unlike motions.
    pub(crate) edges: u16,
    /// And which blocks of the two colours have numbers.
    pub(crate) colour: u8,
}

/// The macroblocks of a picture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Blocks<'a> {
    pub(crate) all: &'a [Block],
    pub(crate) across: usize,
}

impl Blocks<'_> {
    fn get(&self, x: usize, y: usize) -> Option<Block> {
        if x >= self.across {
            return None;
        }
        self.all.get(y.saturating_mul(self.across).saturating_add(x)).copied()
    }
}

/// Smooths all edges that belong to a row of macroblocks. `is_small` if the picture has no more samples than 176 by 144.
pub(crate) fn row(
    planes: &mut [Vec<u8>; 3],
    blocks: Blocks<'_>,
    version: Version,
    y: usize,
    is_small: bool,
) {
    match version {
        Version::Third => {
            for is_down in [false, true] {
                for x in 0..blocks.across {
                    third(planes, blocks, (x, y), is_down);
                }
            }
        }
        Version::Fourth => {
            for x in 0..blocks.across {
                fourth(planes, blocks, (x, y), is_small);
            }
        }
    }
}

/// Four lines across an edge: where the first sample after it is, how far it is to the next sample across the edge, and how far to the next line.
#[derive(Clone, Copy, Debug)]
struct Lines {
    at: usize,
    step: usize,
    next: usize,
}

impl Lines {
    /// Samples across the edge in one line, half of `N` on each side.
    #[inline]
    fn get<const N: usize>(self, plane: &[u8], line: usize) -> Option<[i32; N]> {
        let mut own = [0; N];
        let first = self.first::<N>(line)?;
        let from = plane.get(first..)?.iter().step_by(self.step.max(1));
        for (to, own) in own.iter_mut().zip(from) {
            *to = (*own).into();
        }
        Some(own)
    }

    #[inline]
    fn put<const N: usize>(self, plane: &mut [u8], line: usize, own: [i32; N]) {
        let Some(first) = self.first::<N>(line) else { return };
        let to = plane.get_mut(first..).unwrap_or_default().iter_mut().step_by(self.step.max(1));
        for (to, own) in to.zip(own) {
            *to = u8::try_from(own.clamp(0, 255)).unwrap_or(0);
        }
    }

    #[inline]
    fn first<const N: usize>(self, line: usize) -> Option<usize> {
        let at = self.at.checked_add(line.checked_mul(self.next)?)?;
        at.checked_sub(self.step.checked_mul(N.wrapping_shr(1))?)
    }
}

/// Which bit of a mask a block has, `None` outside.
fn has(mask: u32, bit: usize) -> bool {
    mask.checked_shr(u32::try_from(bit).unwrap_or(u32::MAX)).is_some_and(|own| own & 1 == 1)
}

/// The masks of a plane out of what is known of a macroblock.
fn masks(own: Option<Block>, plane: usize) -> u32 {
    let own = own.unwrap_or_default();
    match plane {
        0 => own.edges.into(),
        1 => (own.colour & 15).into(),
        _ => own.colour.wrapping_shr(4).into(),
    }
}

/// `RealVideo` 3: the edges across or down of one macroblock.
fn third(planes: &mut [Vec<u8>; 3], blocks: Blocks<'_>, (x, y): (usize, usize), is_down: bool) {
    let Some(own) = blocks.get(x, y) else { return };
    let before = if is_down {
        y.checked_sub(1).and_then(|y| blocks.get(x, y))
    } else {
        x.checked_sub(1).and_then(|x| blocks.get(x, y))
    };
    let (limit_own, limit_before) = (limit(own.scale), limit(before.unwrap_or_default().scale));
    for (number, plane) in (0usize..).zip(planes.iter_mut()) {
        let four = if number == 0 { 4usize } else { 2 };
        let (size, step) =
            (four.wrapping_mul(4), blocks.across.saturating_mul(four.wrapping_mul(4)));
        let first = masks(Some(own), 1);
        let (own, other) = (masks(Some(own), number), masks(before, number));
        for j in 0..four {
            for i in 0..four {
                let bit = j.wrapping_mul(four).wrapping_add(i);
                // (The first of a row or column of blocks, and how far it is to the one before it.)
                let (is_first, back) = if is_down { (j == 0, four) } else { (i == 0, 1) };
                if is_first && before.is_none() {
                    continue;
                }
                // (Of the second colour the first one's blocks count here: so FFmpeg has it, and nobody else says.)
                let has_own = if is_down && number == 2 { has(first, bit) } else { has(own, bit) };
                let limit = if has_own {
                    limit_own
                } else if is_first {
                    let last = bit.wrapping_add(four.wrapping_sub(1).wrapping_mul(back));
                    if has(other, last) { limit_before } else { 0 }
                } else if has(own, bit.wrapping_sub(back)) {
                    limit_own
                } else {
                    0
                };
                if limit == 0 {
                    continue;
                }
                let row = y.saturating_mul(size).saturating_add(j.wrapping_mul(4));
                let column = x.saturating_mul(size).saturating_add(i.wrapping_mul(4));
                let at = row.saturating_mul(step).saturating_add(column);
                let (across, next) = if is_down { (step, 1) } else { (1, step) };
                weak_third(plane, Lines { at, step: across, next }, limit);
            }
        }
    }
}

fn weak_third(plane: &mut [u8], lines: Lines, limit: i32) {
    for line in 0..4 {
        let Some([a, b, c, d]) = lines.get::<4>(plane, line) else { return };
        let own = a.wrapping_sub(d).wrapping_sub(b.wrapping_sub(c).wrapping_mul(4)).wrapping_shr(3);
        let own = own.max(limit.wrapping_neg()).min(limit);
        lines.put(plane, line, [b.wrapping_add(own), c.wrapping_sub(own)]);
    }
}

/// How the edges of a macroblock of `RealVideo` 4 are smoothed.
#[derive(Clone, Copy, Debug)]
struct Task {
    /// How little two samples may differ to be made alike, those further from the edge, and both of these.
    alpha: i32,
    beta: i32,
    beta_far: i32,
    is_colour: bool,
}

/// `RealVideo` 4: the edges inside of a macroblock, that on its left, and that above or below: which of them is made with which depends on what
/// is on both sides.
fn fourth(planes: &mut [Vec<u8>; 3], blocks: Blocks<'_>, (x, y): (usize, usize), is_small: bool) {
    let Some(own) = blocks.get(x, y) else { return };
    let above = y.checked_sub(1).and_then(|y| blocks.get(x, y));
    let left = x.checked_sub(1).and_then(|x| blocks.get(x, y));
    let below = blocks.get(x, y.saturating_add(1));
    let limits = edge(own.scale);
    let clip = |of: Option<Block>| {
        let [weak, strong] = limits.clips;
        if of.unwrap_or(own).is_strong { strong } else { weak }
    };
    let is_strong = |of: Option<Block>| own.is_strong || of.unwrap_or(own).is_strong;
    for (number, plane) in (0usize..).zip(planes.iter_mut()) {
        let is_colour = number > 0;
        // (How many blocks a row has; and the masks of its first and of its last column, of the first row and the whole macroblock.)
        let (four, first_column, all) =
            if is_colour { (2usize, 5u32, 15u32) } else { (4, 0x1111, 0xFFFF) };
        let bits = u32::try_from(four.wrapping_mul(four)).unwrap_or(0);
        let row_bits = u32::try_from(four).unwrap_or(0);
        let last_row = bits.wrapping_sub(row_bits);
        let mask = |of: Option<Block>| masks(of, number);
        // Those with numbers count for both of their sides, and those of unlike motions for the first only.
        let coded = |of: Option<Block>| {
            if is_colour { mask(of) } else { of.map_or(0, |own| own.light.into()) }
        };
        let both = mask(Some(own)) | mask(below).wrapping_shl(bits);
        let of_own = coded(Some(own));
        let mut across = both | of_own.wrapping_shl(row_bits) | coded(above).wrapping_shr(last_row);
        let last_column = row_bits.wrapping_sub(1);
        let mut down = both & all
            | (of_own.wrapping_shl(1) & !first_column)
            | (coded(left).wrapping_shr(last_column) & first_column);
        let first_row = 1u32.wrapping_shl(row_bits).wrapping_sub(1);
        if left.is_none() {
            down &= !first_column;
        }
        if above.is_none() {
            across &= !first_row;
        }
        if below.is_none() || is_strong(below) {
            across &= !first_row.wrapping_shl(bits);
        }
        let far = limits.beta.wrapping_mul(if is_small && !is_colour { 4 } else { 3 });
        let task = Task { alpha: limits.alpha, beta: limits.beta, beta_far: far, is_colour };
        let size = four.wrapping_mul(4);
        let step = blocks.across.saturating_mul(size);
        for j in 0..four {
            for i in 0..four {
                let bit = j.wrapping_mul(four).wrapping_add(i);
                let next = bit.wrapping_add(four);
                let row = y.saturating_mul(size).saturating_add(j.wrapping_mul(4));
                let column = x.saturating_mul(size).saturating_add(i.wrapping_mul(4));
                let at = row.saturating_mul(step).saturating_add(column);
                let clip_if = |is: bool, of: Option<Block>| if is { clip(of) } else { 0 };
                let clip_own = clip_if(has(both, bit), Some(own));
                let uneven = if is_colour {
                    (i.wrapping_mul(8), j.wrapping_mul(8))
                } else {
                    let own = if j > 0 { bit } else { i.wrapping_mul(4) };
                    (own, own)
                };
                let lying = Lines { at, step, next: 1 };
                let upright = Lines { at, step: 1, next: step };
                if has(across, next) {
                    let at = at.saturating_add(step.saturating_mul(4));
                    let clips = [clip_own, clip_if(has(both, next), Some(own))];
                    task.smooth(plane, Lines { at, ..lying }, uneven.0, clips, false);
                }
                let of_left = if i > 0 {
                    clip_if(has(both, bit.wrapping_sub(1)), Some(own))
                } else {
                    let last = bit.wrapping_add(four).wrapping_sub(1);
                    clip_if(has(mask(left), last), left)
                };
                let is_edge = i == 0 && is_strong(left);
                if has(down, bit) && !is_edge {
                    task.smooth(plane, upright, uneven.1, [of_left, clip_own], false);
                }
                if j == 0 && has(across, bit) && is_strong(above) {
                    let last = usize::try_from(last_row).unwrap_or(0).wrapping_add(i);
                    let of_above = clip_if(has(mask(above), last), above);
                    task.smooth(plane, lying, uneven.0, [of_above, clip_own], true);
                }
                if has(down, bit) && is_edge {
                    task.smooth(plane, upright, uneven.1, [of_left, clip_own], true);
                }
            }
        }
    }
}

impl Task {
    /// Smooths four lines across an edge. `clips` say by how much samples before and after it may change.
    fn smooth(
        self,
        plane: &mut [u8],
        lines: Lines,
        uneven: usize,
        [clip_before, clip_after]: [i32; 2],
        is_edge: bool,
    ) {
        let [mut before, mut after, mut far_before, mut far_after] = [0i32; 4];
        for line in 0..4 {
            let Some([a, b, c, d, e, f]) = lines.get::<6>(plane, line) else { return };
            before = before.wrapping_add(b).wrapping_sub(c);
            after = after.wrapping_add(e).wrapping_sub(d);
            far_before = far_before.wrapping_add(b).wrapping_sub(a);
            far_after = far_after.wrapping_add(e).wrapping_sub(f);
        }
        let near = self.beta.wrapping_mul(4);
        let (is_before, is_after) = (before.wrapping_abs() < near, after.wrapping_abs() < near);
        if !is_before && !is_after {
            return;
        }
        let most = i32::from(is_before)
            .wrapping_add(is_after.into())
            .wrapping_add(clip_before.wrapping_add(clip_after).wrapping_shr(1))
            .wrapping_add(1);
        let is_far = |sum: i32| sum.wrapping_abs() < self.beta_far;
        if is_edge && is_before && is_after && is_far(far_before) && is_far(far_after) {
            self.strong(plane, lines, most, uneven);
            return;
        }
        // (With one side as it is, half as much.)
        let down = u32::from(!(is_before && is_after));
        let clips = [clip_before, most, clip_after].map(|own| own.wrapping_shr(down));
        self.weak(plane, lines, clips, [is_before, is_after]);
    }

    fn weak(
        self,
        plane: &mut [u8],
        lines: Lines,
        [most_before, most, most_after]: [i32; 3],
        [is_before, is_after]: [bool; 2],
    ) {
        let both = is_before && is_after;
        let clip = |own: i32, most: i32| own.max(most.wrapping_neg()).min(most);
        for line in 0..4 {
            let Some([a, b, c, d, e, f]) = lines.get::<6>(plane, line) else { return };
            let far = d.wrapping_sub(c);
            if far == 0 {
                continue;
            }
            let step = self.alpha.wrapping_mul(far.wrapping_abs()).wrapping_shr(7);
            if step > if both { 2 } else { 3 } {
                continue;
            }
            let own = far.wrapping_mul(4);
            let own = if both { own.wrapping_add(b).wrapping_sub(e) } else { own };
            let own = clip(own.wrapping_add(4).wrapping_shr(3), most);
            let mut to = [a, b, c.wrapping_add(own), d.wrapping_sub(own), e, f];
            let [_, before, _, _, after, _] = &mut to;
            let is_near = |own: i32| own.wrapping_abs() <= self.beta;
            if is_before && is_near(b.wrapping_sub(a)) {
                let two = b.wrapping_sub(c).wrapping_add(b).wrapping_sub(a).wrapping_sub(own);
                *before = b.wrapping_sub(clip(two.wrapping_shr(1), most_before));
            }
            if is_after && is_near(e.wrapping_sub(f)) {
                let two = e.wrapping_sub(d).wrapping_add(e).wrapping_sub(f).wrapping_add(own);
                *after = e.wrapping_sub(clip(two.wrapping_shr(1), most_after));
            }
            lines.put(plane, line, to);
        }
    }

    fn strong(self, plane: &mut [u8], lines: Lines, most: i32, uneven: usize) {
        // Five in a row: 25, 26 and so on of 128.
        let five = |own: [i32; 5], by: [i32; 5], more: i32| {
            let all = own
                .into_iter()
                .zip(by)
                .fold(more, |sum, (own, by)| sum.wrapping_add(own.wrapping_mul(by)));
            all.wrapping_shr(7)
        };
        let even = [25, 26, 26, 26, 25];
        for line in 0..4usize {
            let Some([a, b, c, d, e, f, g, h]) = lines.get::<8>(plane, line) else { return };
            let far = e.wrapping_sub(d);
            let step = self.alpha.wrapping_mul(far.wrapping_abs()).wrapping_shr(7);
            if far == 0 || step > 1 {
                continue;
            }
            let [left, right] = dither(uneven.wrapping_add(line));
            let near = |own: i32, was: i32| {
                if step == 0 {
                    own
                } else {
                    own.max(was.wrapping_sub(most)).min(was.wrapping_add(most))
                }
            };
            let new_d = near(five([b, c, d, e, f], even, left), d);
            let new_e = near(five([c, d, e, f, g], even, right), e);
            let new_c = near(five([a, b, c, new_d, e], even, left), c);
            let new_f = near(five([d, new_e, f, g, h], even, right), f);
            let (mut new_b, mut new_g) = (b, g);
            if !self.is_colour {
                let own = [25, 26, 51, 26, 0];
                new_b = five([new_d, new_c, b, a, 0], own, 64);
                new_g = five([new_e, new_f, g, h, 0], own, 64);
            }
            lines.put(plane, line, [a, new_b, new_c, new_d, new_e, new_f, new_g, h]);
        }
    }
}
