//! Samples of blocks that are taken from another frame (18).

use crate::at;
use crate::intra::{LINE, START};
use crate::tables::TAPS;

/// The largest block's side.
const SIDE: usize = 16;
/// Samples that are needed besides: two before it and three after.
const MORE: usize = 5;
const BACK: i32 = 2;
/// Lines of the largest block with these; and how many samples such a line has room for.
const LINES: usize = SIDE + MORE;
const ROOM: usize = 24;

/// By what each of six samples is multiplied: as often as samples are made at a time, so that a compiler sees that both are of 16 bits.
type Taps = [[i16; SIDE]; 6];
/// [`TAPS`] so.
static WIDE: [[Taps; 8]; 2] = wide();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn wide() -> [[Taps; 8]; 2] {
    let mut out = [[[[0; SIDE]; 6]; 8]; 2];
    let mut i = 0;
    while i < 2 * 8 * 6 {
        let (kind, part, tap) = (i / 48, i / 6 % 8, i % 6);
        out[kind][part][tap] = [TAPS[kind][part][tap]; SIDE];
        i += 1;
    }
    out
}

/// So much is added to sums of 16 bits, that none is less than nothing: they are from -8,160 to 40,800 (the sharper filter, halfway), so that all fit.
/// With it 64, for rounding.
const RAISED: i16 = (1 << 14) + 64;
/// The same once 7 bits are cut off.
const LOWERED: i16 = 1 << 7;

/// A sum of 16 bits, with what it was raised by, as a sample.
#[inline]
fn settle(sum: i16) -> i16 {
    let own = sum.cast_unsigned().wrapping_shr(7).cast_signed();
    own.wrapping_sub(LOWERED).clamp(0, 255)
}

/// `W` samples in a line, each made of six from its own on.
#[inline]
fn across<const W: usize>(own: &[u8], by: &Taps, to: &mut [i16; W]) {
    // (So that it is looked only once whether they are there.)
    let Some(own) = own.get(..W.wrapping_add(MORE)) else { return };
    for (i, to) in (0..W).zip(to) {
        let mut sum = RAISED;
        for (from, by) in (0..6).zip(by) {
            let own = i16::from(at(own, i.wrapping_add(from)));
            sum = sum.wrapping_add(own.wrapping_mul(at(by, i)));
        }
        *to = settle(sum);
    }
}

/// The same of samples below each other.
#[inline]
fn down<const W: usize>(own: &[[i16; W]; 6], by: &Taps, to: &mut [i16; W]) {
    for (i, to) in (0..W).zip(to) {
        let mut sum = RAISED;
        for (row, by) in own.iter().zip(by) {
            sum = sum.wrapping_add(at(row, i).wrapping_mul(at(by, i)));
        }
        *to = settle(sum);
    }
}

/// A plane of another frame.
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    pub(crate) samples: &'a [u8],
    pub(crate) wide: usize,
    pub(crate) high: usize,
}

/// The nearest place that there is.
fn near(own: i32, all: usize) -> usize {
    usize::try_from(own).unwrap_or(0).min(all.saturating_sub(1))
}

impl View<'_> {
    /// So many samples across and down from a place on, and how far it is from a row to the next. What is past an edge is as the last before it.
    fn window<'b>(
        &'b self,
        (x, y): (i32, i32),
        (wide, high): (usize, usize),
        window: &'b mut [[u8; ROOM]; LINES],
    ) -> (&'b [u8], usize) {
        let inside = |from: i32, count: usize, all: usize| {
            let from = usize::try_from(from).ok()?;
            (from.checked_add(count)? <= all).then_some(from)
        };
        if let (Some(x), Some(y)) = (inside(x, wide, self.wide), inside(y, high, self.high)) {
            let from = y.wrapping_mul(self.wide).wrapping_add(x);
            return (self.samples.get(from..).unwrap_or_default(), self.wide);
        }
        for (by, slots) in (0..i32::MAX).zip(window.iter_mut().take(high)) {
            let from = near(y.wrapping_add(by), self.high).wrapping_mul(self.wide);
            let row = self.samples.get(from..from.saturating_add(self.wide)).unwrap_or_default();
            for (by, slot) in (0..i32::MAX).zip(slots.iter_mut().take(wide)) {
                *slot = at(row, near(x.wrapping_add(by), self.wide));
            }
        }
        (window.as_flattened(), ROOM)
    }

    /// Takes a block of `W` by `W` samples, as many eighths away from its place as `by` says, and puts it so far into these lines. `is_soft` chooses the filter
    /// of two samples.
    // (By itself: put in the place of its call it is done sample by sample.)
    #[inline(never)]
    pub(crate) fn take<const W: usize>(
        &self,
        (x, y): (usize, usize),
        by: (i32, i32),
        is_soft: bool,
        lines: &mut [[u8; LINE]],
        col: usize,
    ) {
        let split = |at: usize, by: i32| {
            let from = i32::try_from(at).unwrap_or(0).wrapping_add(by.wrapping_shr(3));
            (from, usize::try_from(by & 7).unwrap_or(0))
        };
        let ((x, part_x), (y, part_y)) = (split(x, by.0), split(y, by.1));
        let mut window = [[0; ROOM]; LINES];
        let col = START.wrapping_add(col);
        let slots = lines
            .iter_mut()
            .take(W)
            .filter_map(|line| line.get_mut(col..).and_then(<[u8]>::first_chunk_mut::<W>));
        if (part_x, part_y) == (0, 0) {
            let (own, step) = self.window((x, y), (W, W), &mut window);
            for (to, own) in slots.zip(own.chunks(step.max(1))) {
                if let Some(own) = own.first_chunk::<W>() {
                    *to = *own;
                }
            }
            return;
        }
        let back = |from: i32, part: usize| if part > 0 { from.wrapping_sub(BACK) } else { from };
        let more = |part: usize| if part > 0 { W.wrapping_add(MORE) } else { W };
        let from = (back(x, part_x), back(y, part_y));
        let (own, step) = self.window(from, (more(part_x), more(part_y)), &mut window);
        let taps = |part: usize| WIDE.get(usize::from(is_soft)).and_then(|own| own.get(part));
        let (Some(taps_x), Some(taps_y)) = (taps(part_x), taps(part_y)) else { return };
        let mut lines = [[0i16; W]; LINES];
        for (line, own) in lines.iter_mut().zip(own.chunks(step.max(1))).take(more(part_y)) {
            if part_x > 0 {
                across(own, taps_x, line);
            } else if let Some(own) = own.first_chunk::<W>() {
                for (to, own) in line.iter_mut().zip(own) {
                    *to = (*own).into();
                }
            }
        }
        if part_y == 0 {
            for (to, own) in slots.zip(&lines) {
                put(own, to);
            }
            return;
        }
        for (to, own) in slots.zip(lines.array_windows::<6>()) {
            let mut line = [0; W];
            down(own, taps_y, &mut line);
            put(&line, to);
        }
    }
}

#[inline]
fn put<const W: usize>(own: &[i16; W], to: &mut [u8; W]) {
    for (to, own) in to.iter_mut().zip(own) {
        *to = own.to_le_bytes()[0];
    }
}
