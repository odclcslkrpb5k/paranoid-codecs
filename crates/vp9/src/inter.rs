//! Samples of blocks that are made of other frames (§8.5.2).

use crate::frame::{ACROSS, Sample, Taps};
use crate::make::Plane;
use crate::map::{Size, Vector};
use crate::{Error, at, many, size, tables};

/// The largest block's side.
const SIDE: usize = 64;
/// Samples that are needed besides: three before it and four after.
const MORE: usize = 7;
/// Lines of the largest block with these.
const LINES: usize = SIDE + MORE;
/// The same from a frame that is twice as large (§8.5.2.3 allows steps of up to 5 samples, but no frame is more than twice as large).
const FAR_LINES: usize = 2 * SIDE + MORE + 1;

/// [`tables::TAPS`], each as often as samples are made at a time.
static TAPS: [[Taps; 16]; 4] = wide();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn wide() -> [[Taps; 16]; 4] {
    let mut out = [[[[0; ACROSS]; 8]; 16]; 4];
    let mut i = 0;
    while i < 4 * 16 * 8 {
        let (kind, part, tap) = (i / 128, i / 8 % 16, i % 8);
        out[kind][part][tap] = [tables::TAPS[kind][part][tap]; ACROSS];
        i += 1;
    }
    out
}

/// How much larger another frame is, of 2^14ths (`xScale`).
type Scale = (i64, i64);

/// A plane of another frame.
#[derive(Clone, Copy)]
pub(crate) struct View<'a, T> {
    pub(crate) samples: &'a [T],
    pub(crate) wide: usize,
    pub(crate) high: usize,
    /// If it is not as large as this one.
    pub(crate) scale: Option<Scale>,
}

/// Where a part is, and how large.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spot {
    /// In its plane.
    pub(crate) x: u32,
    pub(crate) y: u32,
    /// The row in which it is put.
    pub(crate) row: usize,
    pub(crate) wide: usize,
    pub(crate) high: usize,
}

/// How large a frame is, of 2^14ths of this one.
pub(crate) fn scale(own: (u32, u32), other: (u32, u32)) -> Option<Scale> {
    if own == other {
        return None;
    }
    let one = |own: u32, other: u32| {
        i64::from(other).wrapping_shl(14).checked_div(own.into()).unwrap_or(0)
    };
    Some((one(own.0, other.0), one(own.1, other.1)))
}

/// So that a block does not lead far past the frame's edges, in 16ths of a sample of its plane (§8.5.2.2). `at` is where the block is, and `all`
/// how large the frame, in eights of samples of light.
pub(crate) fn clamp(
    own: Vector,
    block: Size,
    (at, all): ((u32, u32), (u32, u32)),
    shifts: (u32, u32),
) -> (i32, i32) {
    let (wide, high) = block.eights();
    let one = |own: i16, (at, all, size): (u32, u32, u32), shift: u32| {
        let part = |eights: u32| i32::try_from(eights).unwrap_or(0).wrapping_mul(128);
        let before = part(at).wrapping_neg().wrapping_shr(shift);
        let after = part(all).wrapping_sub(part(size)).wrapping_sub(part(at)).wrapping_shr(shift);
        // (4 samples for the filter, and the block itself.)
        let more = part(size).wrapping_shr(shift).wrapping_add(64);
        let own = i32::from(own).wrapping_mul(2).wrapping_shr(shift);
        own.min(after.wrapping_add(more).wrapping_sub(16)).max(before.wrapping_sub(more))
    };
    (one(own.x, (at.0, all.0, wide), shifts.0), one(own.y, (at.1, all.1, high), shifts.1))
}

/// Room for a block.
pub(crate) struct Room<T> {
    /// Lines that are filtered across, to be filtered down.
    lines: Vec<i16>,
    /// Samples round a block that is over an edge.
    window: Vec<T>,
}

impl<T: Sample> View<'_, T> {
    /// So many samples across and down from a place on, and how far it is from a row to the next. What is past an edge is as the last before it.
    fn window<'b>(
        &'b self,
        (x, y): (i32, i32),
        (wide, high): (usize, usize),
        window: &'b mut [T],
    ) -> (&'b [T], usize) {
        let inside = |from: i32, count: usize, all: usize| {
            let from = usize::try_from(from).ok()?;
            (from.checked_add(count)? <= all).then_some(from)
        };
        if let (Some(x), Some(y)) = (inside(x, wide, self.wide), inside(y, high, self.high)) {
            let from = y.wrapping_mul(self.wide).wrapping_add(x);
            return (self.samples.get(from..).unwrap_or_default(), self.wide);
        }
        for (by, slots) in
            (0..i32::MAX).zip(window.as_chunks_mut::<LINES>().0.iter_mut().take(high))
        {
            let row = self.row(y.wrapping_add(by));
            for (by, slot) in (0..i32::MAX).zip(slots.iter_mut().take(wide)) {
                *slot = at(row, near(x.wrapping_add(by), self.wide));
            }
        }
        (window, LINES)
    }

    /// The row nearest to one.
    fn row(&self, y: i32) -> &[T] {
        let from = near(y, self.high).wrapping_mul(self.wide);
        self.samples.get(from..from.saturating_add(self.wide)).unwrap_or_default()
    }
}

/// The nearest place that there is.
fn near(own: i32, all: usize) -> usize {
    usize::try_from(own).unwrap_or(0).min(all.saturating_sub(1))
}

/// Puts samples in a line, or the mean of them and of what is there.
#[inline]
fn put<T: Sample, const W: usize>(own: &[i16; W], to: &mut [T], is_second: bool) {
    let Some(to) = to.first_chunk_mut::<W>() else { return };
    if !is_second {
        for (to, own) in to.iter_mut().zip(own) {
            *to = T::cut(*own);
        }
        return;
    }
    for (to, own) in to.iter_mut().zip(own) {
        *to = T::cut(to.wide().wrapping_add(*own).wrapping_add(1).wrapping_shr(1));
    }
}

/// How a block is filtered: how far it is past whole samples, of 16ths, and which filter that is.
#[derive(Clone, Copy)]
struct Way {
    part: (usize, usize),
    filter: u8,
    is_second: bool,
    most: i16,
}

impl<T: Sample> Room<T> {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            lines: many(FAR_LINES.saturating_mul(SIDE), 0)?,
            window: many(LINES.saturating_mul(LINES), T::default())?,
        })
    }

    /// Makes a part of a block from another frame, or, for the second one, the mean of both. `by` is in 16ths of a sample.
    pub(crate) fn take(
        &mut self,
        view: &View<'_, T>,
        (plane, spot): (&mut Plane<T>, Spot),
        by: (i32, i32),
        (filter, is_second, most): (u8, bool, i16),
        shifts: (u32, u32),
    ) {
        if let Some(scale) = view.scale {
            let own = (filter, is_second, most);
            self.take_scaled(view, scale, (plane, spot), by, own, shifts);
            return;
        }
        let split = |own: i32| (own.wrapping_shr(4), usize::try_from(own & 15).unwrap_or(0));
        let ((x, part_x), (y, part_y)) = (split(by.0), split(by.1));
        let way = Way { part: (part_x, part_y), filter, is_second, most };
        let from = (x.wrapping_add_unsigned(spot.x), y.wrapping_add_unsigned(spot.y));
        let back = |from: i32, part: usize| if part > 0 { from.wrapping_sub(3) } else { from };
        let more = |count: usize, part: usize| {
            if part > 0 { count.wrapping_add(MORE) } else { count }
        };
        let from = (back(from.0, part_x), back(from.1, part_y));
        let around = (more(spot.wide, part_x), more(spot.high, part_y));
        let (own, step) = view.window(from, around, &mut self.window);
        if way.part == (0, 0) && !is_second {
            for (row, own) in
                (spot.row..spot.row.wrapping_add(spot.high)).zip(own.chunks(step.max(1)))
            {
                let to = plane.row(size(spot.x), row, spot.wide);
                if let Some(own) = own.get(..to.len()) {
                    to.copy_from_slice(own);
                }
            }
            return;
        }
        // (In pieces as wide as is known when it is built, so that each is done some samples at a time.)
        let mut col = 0usize;
        while col < spot.wide {
            let own = own.get(col..).unwrap_or_default();
            let mut spot = spot;
            spot.x = spot.x.wrapping_add(u32::try_from(col).unwrap_or(0));
            let to = (&mut *plane, spot);
            let wide = match spot.wide.wrapping_sub(col) {
                16.. => piece::<T, 16>((own, step), way, to, &mut self.lines),
                8.. => piece::<T, 8>((own, step), way, to, &mut self.lines),
                _ => piece::<T, 4>((own, step), way, to, &mut self.lines),
            };
            col = col.wrapping_add(wide);
        }
    }

    /// The same from a frame of another size (§8.5.2.3, §8.5.2.4).
    fn take_scaled(
        &mut self,
        view: &View<'_, T>,
        scale: Scale,
        (plane, spot): (&mut Plane<T>, Spot),
        by: (i32, i32),
        (filter, is_second, most): (u8, bool, i16),
        shifts: (u32, u32),
    ) {
        let one = |at: u32, by: i32, scale: i64, shift: u32| {
            let times = |own: i64| own.wrapping_mul(scale).wrapping_shr(14);
            let whole = times(at.into()).wrapping_shl(4);
            let part = times(i64::from(at).wrapping_shl(shift).wrapping_mul(16)) & 15;
            let from = whole.wrapping_add(times(by.into())).wrapping_add(part);
            (i32::try_from(from).unwrap_or(0), i32::try_from(times(16)).unwrap_or(0))
        };
        let (x, x_step) = one(spot.x, by.0, scale.0, shifts.0);
        let (y, y_step) = one(spot.y, by.1, scale.1, shifts.1);
        let Some(taps) = tables::TAPS.get(usize::from(filter)) else { return };
        let taps = |own: i32| at(taps, usize::try_from(own & 15).unwrap_or(0));
        let settle = |sum: i32| {
            let own = sum.wrapping_add(64).wrapping_shr(7).max(0).min(most.into());
            crate::frame::short(own)
        };
        let down = i32::try_from(spot.high.saturating_sub(1)).unwrap_or(0).wrapping_mul(y_step);
        let count = down.wrapping_add(15).wrapping_shr(4).wrapping_add(8);
        let lines = self.lines.as_chunks_mut::<SIDE>().0;
        for (line, to) in (0..count).zip(&mut *lines) {
            let row = view.row(y.wrapping_shr(4).wrapping_add(line).wrapping_sub(3));
            let mut from = x;
            for to in to.iter_mut().take(spot.wide) {
                let first = from.wrapping_shr(4).wrapping_sub(3);
                let mut sum = 0i32;
                for (tap, i) in taps(from).iter().zip(0..8i32) {
                    let own = at(row, near(first.wrapping_add(i), view.wide)).wide();
                    sum = sum.wrapping_add(i32::from(*tap).wrapping_mul(own.into()));
                }
                *to = settle(sum);
                from = from.wrapping_add(x_step);
            }
        }
        let mut from = y & 15;
        for row in 0..spot.high {
            let first = usize::try_from(from.wrapping_shr(4)).unwrap_or(0);
            let rows = lines.get(first..).unwrap_or_default();
            let taps = taps(from);
            let to = plane.row(size(spot.x), spot.row.wrapping_add(row), spot.wide);
            for (to, col) in to.iter_mut().zip(0..SIDE) {
                let mut sum = 0i32;
                for (tap, row) in taps.iter().zip(rows) {
                    sum = sum.wrapping_add(i32::from(*tap).wrapping_mul(at(row, col).into()));
                }
                put(&[settle(sum)], std::slice::from_mut(to), is_second);
            }
            from = from.wrapping_add(y_step);
        }
    }
}

/// So many columns of a block; how many these are.
fn piece<T: Sample, const W: usize>(
    (own, step): (&[T], usize),
    way: Way,
    (plane, spot): (&mut Plane<T>, Spot),
    lines: &mut [i16],
) -> usize {
    let rows = own.chunks(step.max(1));
    let plain = |row: &[T], to: &mut [i16; W]| {
        if let Some(row) = row.first_chunk::<W>() {
            for (to, own) in to.iter_mut().zip(row) {
                *to = own.wide();
            }
        }
    };
    let taps = |part: usize| TAPS.get(usize::from(way.filter)).and_then(|own| own.get(part));
    let (Some(across), Some(down)) = (taps(way.part.0), taps(way.part.1)) else { return W };
    let x = size(spot.x);
    if way.part.1 == 0 {
        for (row, own) in (spot.row..spot.row.wrapping_add(spot.high)).zip(rows) {
            let mut line = [0; W];
            if way.part.0 == 0 {
                plain(own, &mut line);
            } else {
                T::across(own, across, way.most, &mut line);
            }
            put(&line, plane.row(x, row, W), way.is_second);
        }
        return W;
    }
    let lines = lines.as_chunks_mut::<W>().0;
    for (line, own) in lines.iter_mut().zip(rows).take(spot.high.wrapping_add(MORE)) {
        if way.part.0 == 0 {
            plain(own, line);
        } else {
            T::across(own, across, way.most, line);
        }
    }
    let mut from = &*lines;
    for row in spot.row..spot.row.wrapping_add(spot.high) {
        let Some(own) = from.first_chunk::<8>() else { return W };
        let mut line = [0; W];
        T::down(own, down, way.most, &mut line);
        put(&line, plane.row(x, row, W), way.is_second);
        from = from.get(1..).unwrap_or_default();
    }
    W
}

#[cfg(test)]
#[expect(
    clippy::arithmetic_side_effects,
    reason = "a test: the specification's formulas as they are written"
)]
mod tests {
    use super::{Room, Spot, View, scale};
    use crate::frame::Sample;
    use crate::header::is_scaled_well;
    use crate::make::Plane;
    use crate::tables;

    /// What a test asks for: how large this frame is, and the other; what depth, which filter, and how a block lies.
    #[derive(Debug, Clone, Copy)]
    struct Asked {
        size: (u32, u32),
        other: (u32, u32),
        most: i16,
        filter: u8,
        at: (u32, u32),
        block: (usize, usize),
        by: (i32, i32),
        is_second: bool,
    }

    /// §8.5.2.3 and §8.5.2.4, of a plane that is not halved, sample by sample.
    fn plain(own: Asked, samples: &[i64], (row, col): (i64, i64)) -> i64 {
        let start = |at: u32, by: i32, size: u32, other: u32| {
            let scale = (i64::from(other) << 14) / i64::from(size);
            let part = ((16 * i64::from(at) * scale) >> 14) & 15;
            let from =
                (((i64::from(at) * scale) >> 14) << 4) + ((i64::from(by) * scale) >> 14) + part;
            (from, (16 * scale) >> 14)
        };
        let (x, x_step) = start(own.at.0, own.by.0, own.size.0, own.other.0);
        let (y, y_step) = start(own.at.1, own.by.1, own.size.1, own.other.1);
        let (wide, high) = (i64::from(own.other.0), i64::from(own.other.1));
        let taps =
            |at: i64| tables::TAPS[usize::from(own.filter)][usize::try_from(at & 15).unwrap()];
        let settle = |sum: i64| ((sum + 64) >> 7).clamp(0, own.most.into());
        let across = |line: i64| {
            let at = x + x_step * col;
            let row = ((y >> 4) + line - 3).clamp(0, high - 1);
            let one = |tap: i64| {
                let col = ((at >> 4) + tap - 3).clamp(0, wide - 1);
                samples[usize::try_from(row * wide + col).unwrap()]
            };
            settle((0..8).zip(taps(at)).map(|(i, tap)| i64::from(tap) * one(i)).sum())
        };
        let at = (y & 15) + y_step * row;
        settle((0..8).zip(taps(at)).map(|(i, tap)| i64::from(tap) * across((at >> 4) + i)).sum())
    }

    fn check<T: Sample>(own: Asked, mut chance: u32) {
        let mut next = || {
            chance ^= chance << 13;
            chance ^= chance >> 17;
            chance ^= chance << 5;
            // (Often the ends: there sums are largest.)
            let most = u32::try_from(own.most).unwrap();
            let v = match chance >> 30 {
                0 => 0,
                1 => most,
                _ => (chance >> 8) % (most + 1),
            };
            i16::try_from(v).unwrap()
        };
        let count = usize::try_from(own.other.0 * own.other.1).unwrap();
        let samples: Vec<i16> = (0..count).map(|_| next()).collect();
        let far: Vec<i64> = samples.iter().map(|own| i64::from(*own)).collect();
        let near: Vec<T> = samples.iter().map(|own| T::cut(*own)).collect();
        let view = View {
            samples: near.as_slice(),
            wide: usize::try_from(own.other.0).unwrap(),
            high: usize::try_from(own.other.1).unwrap(),
            scale: scale(own.size, own.other),
        };
        let stride = usize::try_from(own.at.0).unwrap() + own.block.0;
        let before: Vec<i16> = (0..stride * own.block.1).map(|_| next()).collect();
        let mut plane = Plane { samples: before.iter().map(|own| T::cut(*own)).collect(), stride };
        let spot = Spot { x: own.at.0, y: own.at.1, row: 0, wide: own.block.0, high: own.block.1 };
        let mut room = Room::new().unwrap();
        let how = (own.filter, own.is_second, own.most);
        room.take(&view, (&mut plane, spot), own.by, how, (0, 0));
        for (at, (was, own_now)) in before.iter().zip(&plane.samples).enumerate() {
            let (row, col) = (at / stride, at % stride);
            let before = i64::from(*was);
            let wanted = match col.checked_sub(stride - own.block.0) {
                None => before,
                Some(col) => {
                    let own_at = [row, col].map(|own| i64::try_from(own).unwrap());
                    let pred = plain(own, &far, own_at.into());
                    if own.is_second { (before + pred + 1) >> 1 } else { pred }
                }
            };
            assert_eq!(i64::from(own_now.wide()), wanted, "{own:?}: row {row}, {col}");
        }
    }

    proptest::proptest! {
        #![proptest_config(proptest::prelude::ProptestConfig::with_cases(2000))]
        /// Vectors to all places, inside and far outside, from frames as large as this one, up to twice as large and down to a sixteenth.
        #[test]
        fn blocks_are_made_as_the_specification_says(
            size in (1u32..100, 1u32..100),
            other in (1u32..100, 1u32..100),
            is_same in 0u8..2,
            (deep, filter) in (0usize..3, 0u8..4),
            at in (0u32..30, 0u32..30),
            block in (0u32..5, 0u32..5),
            by in (-1500i32..1500, -1500i32..1500),
            whole in (0u8..3, 0u8..3),
            is_second in 0u8..2,
            chance in 1u32..,
        ) {
            let other = if is_same == 1 { size } else { other };
            if is_scaled_well(size, other) {
                let part = |by: i32, whole: u8| if whole == 0 { by & !15 } else { by };
                let own = Asked {
                    size,
                    other,
                    most: [255, 1023, 4095][deep],
                    filter,
                    at: (at.0 * 4, at.1 * 4),
                    block: (4 << block.0, 4 << block.1),
                    by: (part(by.0, whole.0), part(by.1, whole.1)),
                    is_second: is_second == 1,
                };
                if deep == 0 { check::<u8>(own, chance) } else { check::<u16>(own, chance) }
            }
        }
    }
}
