//! Samples of blocks that are made of other frames (§8.5.2).

use crate::bands::Bands;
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
    pub(crate) bands: &'a Bands<T>,
    pub(crate) plane: usize,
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
    /// So many samples across and down from a place on, put together: what is past an edge is as the last before it.
    fn window(&self, (x, y): (i32, i32), (wide, high): (usize, usize), window: &mut [T]) {
        let is_inside = inside(x, wide, self.wide);
        for (by, slots) in
            (0..i32::MAX).zip(window.as_chunks_mut::<LINES>().0.iter_mut().take(high))
        {
            let row = self.row(y.wrapping_add(by));
            if let Some(x) = is_inside {
                let own = row.get(x..).unwrap_or_default();
                slots.iter_mut().take(wide).zip(own).for_each(|(slot, own)| *slot = *own);
                continue;
            }
            for (by, slot) in (0..i32::MAX).zip(slots.iter_mut().take(wide)) {
                *slot = at(row, near(x.wrapping_add(by), self.wide));
            }
        }
    }

    /// The row nearest to one.
    fn row(&self, y: i32) -> &[T] {
        let lines = self.bands.lines(self.plane, near(y, self.high));
        lines.get(..self.wide).unwrap_or_default()
    }
}

/// Where so many begin, if all of them are inside.
fn inside(from: i32, count: usize, all: usize) -> Option<usize> {
    let from = usize::try_from(from).ok()?;
    (from.checked_add(count)? <= all).then_some(from)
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
            // (More than [`LINES`] columns of [`ACROSS`] need: these are as many as [`SIDE`] has.)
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
        let stride = plane.stride;
        let first = spot.row.wrapping_mul(stride).wrapping_add(size(spot.x));
        let out = plane.samples.get_mut(first..).unwrap_or_default();
        let is_down = part_y > 0;
        // Some of its lines, which are one after the other, from so many after its first.
        let lines = &mut self.lines;
        let mut some = |own: Block<'_, T>, first: usize| {
            let to = first.wrapping_mul(stride);
            let to = (out.get_mut(to..).unwrap_or_default(), stride);
            match spot.wide {
                _ if is_down => {
                    let lines = lines.as_chunks_mut::<ACROSS>().0.as_chunks_mut::<LINES>().0;
                    let all = own.columns(spot.wide).zip(lines);
                    for ((own, wide), lines) in all {
                        let lines = lines.get_mut(first..).unwrap_or_default();
                        match wide {
                            16.. => across::<T, 16>(own, way, lines),
                            8.. => across::<T, 8>(own, way, lines),
                            _ => across::<T, 4>(own, way, lines),
                        }
                    }
                }
                _ if way.part.0 == 0 && !is_second => own.copy(spot.wide, to),
                16.. => rows::<T, 16>(own, way, spot.wide, to),
                8.. => rows::<T, 8>(own, way, spot.wide, to),
                _ => rows::<T, 4>(own, way, spot.wide, to),
            }
        };
        let is_inside = (inside(from.0, around.0, view.wide), inside(from.1, around.1, view.high));
        if let (Some(x), Some(y)) = is_inside {
            let mut first = 0usize;
            while first < around.1 {
                let (own, high) = view.bands.rest(view.plane, y.wrapping_add(first));
                let high = high.min(around.1.wrapping_sub(first)).max(1);
                let own = own.get(x..).unwrap_or_default();
                some(Block { samples: own, stride: view.wide, high }, first);
                first = first.wrapping_add(high);
            }
        } else {
            view.window(from, around, &mut self.window);
            some(Block { samples: &self.window, stride: LINES, high: around.1 }, 0);
        }
        if is_down {
            let lines = lines.as_chunks::<ACROSS>().0.as_chunks::<LINES>().0.iter();
            for (lines, col) in lines.zip((0..spot.wide).step_by(ACROSS)) {
                let to = (out.get_mut(col..).unwrap_or_default(), stride);
                match spot.wide {
                    16.. => down::<T, 16>(lines, way, spot.high, to),
                    8.. => down::<T, 8>(lines, way, spot.high, to),
                    _ => down::<T, 4>(lines, way, spot.high, to),
                }
            }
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

/// Lines of another frame that lie one after the other: so many samples from one to the next.
#[derive(Clone, Copy)]
struct Block<'a, T> {
    samples: &'a [T],
    stride: usize,
    high: usize,
}

impl<'a, T: Sample> Block<'a, T> {
    /// In columns of [`ACROSS`], or as wide as it is if that is less; and how wide each is.
    fn columns(self, wide: usize) -> impl Iterator<Item = (Self, usize)> {
        (0..wide).step_by(ACROSS).map(move |col| {
            let samples = self.samples.get(col..).unwrap_or_default();
            (Self { samples, ..self }, wide.wrapping_sub(col))
        })
    }

    /// The line at a place, and those after it.
    #[inline]
    fn line(&self, at: usize) -> &'a [T] {
        self.samples.get(at..).unwrap_or_default()
    }

    fn copy(self, wide: usize, (to, stride): (&mut [T], usize)) {
        let mut from = 0usize;
        for to in to.chunks_mut(stride.max(1)).take(self.high) {
            if let (Some(own), Some(to)) = (self.line(from).get(..wide), to.get_mut(..wide)) {
                to.copy_from_slice(own);
            }
            from = from.wrapping_add(self.stride);
        }
    }
}

/// The taps for how far something is past whole samples; none if it is not.
fn taps(way: Way, part: usize) -> Option<&'static Taps> {
    TAPS.get(usize::from(way.filter))?.get(part).filter(|_| part > 0)
}

/// A line, filtered across if it has to be.
#[inline]
fn line<T: Sample, const W: usize>(own: &[T], taps: Option<&Taps>, most: i16, to: &mut [i16; W]) {
    if let Some(taps) = taps {
        T::across(own, taps, most, to);
    } else if let Some(own) = own.first_chunk::<W>() {
        to.iter_mut().zip(own).for_each(|(to, own)| *to = own.wide());
    }
}

/// Lines of `W` columns, to be filtered down.
fn across<T: Sample, const W: usize>(own: Block<'_, T>, way: Way, to: &mut [[i16; ACROSS]]) {
    let taps = taps(way, way.part.0);
    let mut from = 0usize;
    for to in to.iter_mut().take(own.high) {
        if let Some(to) = to.first_chunk_mut::<W>() {
            line(own.line(from), taps, way.most, to);
        }
        from = from.wrapping_add(own.stride);
    }
}

/// Lines that are not filtered down, `W` columns at a time.
fn rows<T: Sample, const W: usize>(
    own: Block<'_, T>,
    way: Way,
    wide: usize,
    (to, stride): (&mut [T], usize),
) {
    let taps = taps(way, way.part.0);
    let mut from = 0usize;
    for to in to.chunks_mut(stride.max(1)).take(own.high) {
        let to = to.get_mut(..wide).unwrap_or_default();
        let own_line = own.line(from);
        for (to, col) in to.as_chunks_mut::<W>().0.iter_mut().zip((0..wide).step_by(W)) {
            let mut made = [0; W];
            line(own_line.get(col..).unwrap_or_default(), taps, way.most, &mut made);
            put(&made, to, way.is_second);
        }
        from = from.wrapping_add(own.stride);
    }
}

/// `W` columns of a block, each sample of eight lines.
fn down<T: Sample, const W: usize>(
    lines: &[[i16; ACROSS]],
    way: Way,
    high: usize,
    (to, stride): (&mut [T], usize),
) {
    let Some(taps) = taps(way, way.part.1) else { return };
    let own = lines.windows(8).filter_map(<[[i16; ACROSS]]>::first_chunk::<8>);
    for (own, to) in own.zip(to.chunks_mut(stride.max(1))).take(high) {
        let mut made = [0; W];
        T::down(own, taps, way.most, &mut made);
        put(&made, to, way.is_second);
    }
}

#[cfg(test)]
#[expect(
    clippy::arithmetic_side_effects,
    reason = "a test: the specification's formulas as they are written"
)]
mod tests {
    use super::{Room, Spot, View, scale};
    use crate::Format;
    use crate::bands::Bands;
    use crate::frame::{Sample, Shape};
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
        let format = Format {
            depth: if own.most == 255 { 8 } else { 12 },
            halved: (false, false),
            matrix: 2,
            full: false,
        };
        let bands = Bands::new(&Shape { format, size: own.other }, None).unwrap();
        bands.fill(0, &near);
        let view = View {
            bands: &bands,
            plane: 0,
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
