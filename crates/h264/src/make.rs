//! Makes the samples of a picture from what was read of it (§8.3, §8.4, §8.5).

use crate::between::{Blend, Part, Room, SIDE, View, both};
use crate::direct::{share, when};
use crate::frame::{Sample, Shape, Sheets, Three, each, short};
use crate::grid::{Block, Made, Motion, Near};
use crate::header::{Kind, Lines};
use crate::inside::{Edge, There, slope, smooth, square};
use crate::picture::{By, setting};
use crate::rows::{Plane, Strip, Whole};
use crate::slice::{ORDER, Read, Setting};
use crate::split;
use crate::transform::{
    Scales, Switch, large, place, place_plain, slowest, slowest_of_eight, slowest_of_four, small,
    waves,
};

use std::ops::Range;

/// The quantizers of colours, from 30 on, before which they are those of brightness (Table 8-15).
const COLOUR_QUANTIZERS: [i8; 22] =
    [29, 30, 31, 32, 32, 33, 34, 34, 35, 35, 36, 36, 37, 37, 37, 38, 38, 38, 39, 39, 39, 39];

/// The quantizer of a colour, from that of brightness and what is added to it (§8.5.8); `more` is what more bits a sample add.
pub(crate) fn colour_quantizer(light: i8, offset: i8, more: i32) -> i32 {
    let own = i32::from(light).wrapping_add(offset.into()).clamp(more.wrapping_neg(), 51);
    let at = usize::try_from(own.wrapping_sub(30)).ok();
    at.and_then(|at| COLOUR_QUANTIZERS.get(at)).map_or(own, |own| i32::from(*own))
}

/// A slice, and what its macroblocks are made of.
struct Source<'a, T> {
    set: Setting<'a>,
    scales: &'a Scales,
    by: &'a By<'a>,
    is_second: bool,
    /// The first picture there is of those it chooses from, for what is not there.
    spare: Option<Taking<'a, T>>,
}

/// The samples of another picture, and which field of it is there, if only one is.
type Taking<'a, T> = (&'a Sheets<T>, Option<Lines>);

impl<'a, T: Sample> Source<'a, T> {
    fn new(whole: &Whole<'a>, number: u32) -> Option<Self> {
        let (one, scales) = whole.made.slice(number)?;
        let (parameters, _) = whole.parameters.get(one.cut.parameters)?;
        let set = setting(&one.cut, parameters, &whole.head, (&whole.shape, number));
        let (by, is_second) = (whole.by, whole.is_second);
        let mut lists = set.lists.iter().flat_map(|own| own.iter());
        let spare = lists.find_map(|own| by.sheets(own, is_second));
        Some(Self { set, scales, by, is_second, spare })
    }
}

/// What is missing is as it was in the first picture that this one is made of, if there is one.
fn spare<'a, T: Sample>(whole: &Whole<'a>) -> Option<Taking<'a, T>> {
    let mut all = whole.made.all.iter().flat_map(|own| own.cut.lists.iter().flatten());
    all.find_map(|own| whole.by.sheets(own, whole.is_second))
}

/// Where a macroblock is in a plane: its first sample, and from one line to the next.
#[derive(Clone, Copy)]
pub(crate) struct Spot {
    pub(crate) first: usize,
    pub(crate) step: usize,
}

struct Maker<'a, 'b, T> {
    planes: &'a mut Three<T>,
    room: &'a mut Room<T>,
    shape: Shape,
    read: &'a Read,
    motion: &'a [Motion],
    source: &'a Source<'b, T>,
    /// The macroblock at hand, and what comes next of its coefficients.
    at: usize,
    inner: Inner,
    lines: Lines,
    near: Near,
    rest: &'a [i32],
    /// Of the second colour, while the first is made: see [`Self::switched`].
    slowest: [i32; 4],
}

/// Makes macroblocks of a row: those in some columns.
pub(crate) fn make_row<T: Blend>(
    whole: &Whole<'_>,
    Plane { read, motion }: Plane<'_>,
    strip: &mut Strip<T>,
    row: usize,
    columns: Range<usize>,
) {
    let Whole { shape, layout, .. } = *whole;
    let Strip { planes, above, room, .. } = strip;
    let mut last: Option<(u32, Option<Source<'_, T>>)> = None;
    for at in layout.places(row, columns) {
        let Some(block) = read.blocks.get(at) else { continue };
        let is_lower = split(at, layout.across).1 & 1 == 1;
        let lines = match (block.is_field, is_lower) {
            (false, _) => layout.lines,
            (true, false) => Lines::Upper,
            (true, true) => Lines::Lower,
        };
        let is_field = layout.is_mixed && block.is_field;
        let inner = Inner { above: *above, is_lower: layout.is_mixed && is_lower, is_field };
        // (Most are of the same slice as the one before.)
        if last.as_ref().is_none_or(|own| own.0 != block.slice) {
            last = Some((block.slice, Source::new(whole, block.slice)));
        }
        let Some((_, Some(source))) = &last else {
            fill(planes, whole, at, inner);
            continue;
        };
        let near = layout.near(at, block.is_field, &read.blocks, block.slice);
        let from = usize::try_from(block.from).unwrap_or(usize::MAX);
        let rest = read.coefficients.get(from..).unwrap_or_default();
        let slowest = [0; 4];
        let room = &mut *room;
        Maker { planes, room, shape, read, motion, source, at, inner, lines, near, rest, slowest }
            .one(block);
    }
}

/// A sample and what is added to it, from 0 to `most`. (Of 14 bits, with as much added as there can be, it is more than 2^15.)
#[inline]
fn sum(own: u16, more: i16, most: i16) -> u16 {
    own.cast_signed().saturating_add(more).max(0).min(most).cast_unsigned()
}

#[test]
fn sums_stay_within_a_sample() {
    let most: i16 = (1 << 14) - 1;
    assert_eq!(sum(most.cast_unsigned(), i16::MAX, most), most.cast_unsigned());
    assert_eq!(
        [sum(most.cast_unsigned(), i16::MIN, most), sum(5, 7, 255), sum(250, 7, 255)],
        [0, 12, 255]
    );
}

/// What is missing in a picture is as it was in another, or grey.
fn fill<T: Sample>(planes: &mut Three<T>, whole: &Whole<'_>, at: usize, inner: Inner) {
    let shape = whole.shape;
    let across = shape.across.max(1);
    let (column, row) = split(at, across);
    let spare = spare::<T>(whole);
    for (plane, own) in (0..3usize).zip(planes.iter_mut()) {
        let (wide, high) = shape.block(plane);
        let x = column.wrapping_mul(wide);
        let Spot { first, step } = inner.spot(&shape, plane, column);
        let (y, by) = if inner.is_field || whole.layout.lines != Lines::All {
            ((row & !1).wrapping_mul(high).wrapping_add(row & 1), 2usize)
        } else {
            (row.wrapping_mul(high), 1)
        };
        let grey = whole.shape.most(plane).wrapping_shr(1).wrapping_add(1);
        let spare = spare.map(|own| View::new(own, (&shape, plane), Lines::All));
        let Some(own) = own.get_mut(first..) else { continue };
        for (by_line, to) in (0..high).zip(own.chunks_mut(step.max(1))) {
            let Some(to) = to.get_mut(..wide) else { continue };
            let from = spare.map(|own| own.line(y.wrapping_add(by_line.wrapping_mul(by))));
            let from = from.and_then(|own| own.get(x..)).and_then(|own| own.get(..wide));
            match from {
                Some(from) => to.copy_from_slice(from),
                None => to.fill(T::narrow(short(grey))),
            }
        }
    }
}

/// Where a macroblock is in a strip.
#[derive(Clone, Copy)]
pub(crate) struct Inner {
    /// How many lines there are above the row.
    pub(crate) above: usize,
    /// It is the second of a pair; and has the lines of one field of it.
    pub(crate) is_lower: bool,
    pub(crate) is_field: bool,
}

impl Inner {
    #[inline]
    pub(crate) fn spot(self, shape: &Shape, plane: usize, column: usize) -> Spot {
        let (wide, high) = shape.block(plane);
        let line = wide.wrapping_mul(shape.across);
        let (y, step) = match (self.is_lower, self.is_field) {
            (false, false) => (0, line),
            (true, false) => (high, line),
            // (Two macroblocks share their lines.)
            (is_lower, true) => (usize::from(is_lower), line.wrapping_mul(2)),
        };
        let first = self.above.wrapping_add(y).wrapping_mul(line);
        Spot { first: first.wrapping_add(column.wrapping_mul(wide)), step }
    }
}

impl<'a, 'b, T: Blend> Maker<'a, 'b, T> {
    fn one(&mut self, block: &Block) {
        let planes: usize = if self.shape.colours == 3 { 3 } else { 1 };
        let own = usize::from(self.source.set.slice.plane);
        match block.made {
            Made::Raw => return self.raw(planes, own),
            Made::Others => {
                self.others(own);
                let kind = self.source.set.slice.kind;
                if kind == Kind::SwitchOne && self.shape.colours == 1 && !block.is_large {
                    return self.switched(block);
                }
            }
            Made::Small | Made::Large | Made::Whole => {}
        }
        for plane in 0..planes {
            self.light(block, plane, if self.shape.is_apart { own } else { plane });
        }
        if matches!(self.shape.colours, 1 | 2) {
            self.colours(block);
        }
    }

    /// Where the macroblock is in a plane.
    fn spot(&self, plane: usize) -> Spot {
        self.inner.spot(&self.shape, plane, split(self.at, self.shape.across).0)
    }

    fn get(&self, plane: usize, at: usize) -> i32 {
        self.planes.get(plane).and_then(|own| own.get(at)).copied().unwrap_or_default().into()
    }

    /// The next coefficients.
    fn take(&mut self, count: usize) -> &'a [i32] {
        let all = self.rest;
        let (own, rest) = all.split_at_checked(count).unwrap_or((all, &[]));
        self.rest = rest;
        own
    }

    fn raw(&mut self, planes: usize, own: usize) {
        for plane in 0..3usize {
            if planes == 1 && self.shape.colours == 0 && plane > 0 {
                return;
            }
            let to = if self.shape.is_apart { own } else { plane };
            let (wide, high) = self.shape.block(to);
            let spot = self.spot(to);
            let samples = self.take(wide.wrapping_mul(high));
            let most = self.shape.most(to);
            for (row, y) in samples.chunks(wide.max(1)).zip(0..) {
                let from = spot.first.wrapping_add(spot.step.wrapping_mul(y));
                let Some(all) = self.planes.get_mut(to).and_then(|own| own.get_mut(from..)) else {
                    return;
                };
                for (to, own) in all.iter_mut().zip(row) {
                    *to = T::near(*own, most);
                }
            }
        }
    }

    /// Whether samples of a macroblock can be used for one that is made of its own picture.
    fn is_there(&self, at: Option<usize>) -> bool {
        let block = at.and_then(|at| self.read.blocks.get(at));
        block.is_some_and(|own| own.is_own() || !self.source.set.parameters.is_strict)
    }

    /// Whether what is to the left of the lines from one row of squares on can be used. (Where the pair to the left has other lines, a
    /// row is next to both of its macroblocks.)
    fn is_left_there(&self, row: usize) -> bool {
        let Some(&(at, _)) = self.near.rows.get(row) else { return false };
        if self.near.left.is_none() || !self.is_there(Some(at)) {
            return false;
        }
        let is_field = |at: usize| self.read.blocks.get(at).is_some_and(|own| own.is_field);
        if self.source.set.layout.is_mixed && !is_field(self.at) && is_field(at) {
            let across = self.shape.across.max(1);
            let is_lower = split(at, across).1 & 1 == 1;
            let other = if is_lower { at.wrapping_sub(across) } else { at.wrapping_add(across) };
            return self.is_there(Some(other));
        }
        true
    }

    fn is_corner_there(&self, row: usize) -> bool {
        self.is_there(self.near.slant.get(row).copied().flatten().map(|own| own.0))
    }

    /// What is next to a square of a plane, `x` and `y` being those of its first sample in the macroblock.
    fn edge<const N: usize>(
        &self,
        (plane, spot): (usize, Spot),
        (x, y): (usize, usize),
        there: There,
        most: i32,
    ) -> Edge<N> {
        let middle = short(most.wrapping_shr(1).wrapping_add(1));
        let get = |at: usize| {
            self.planes.get(plane).and_then(|own| own.get(at)).copied().unwrap_or_default().wide()
        };
        let first = spot.first.wrapping_add(y.wrapping_mul(spot.step)).wrapping_add(x);
        let up = first.wrapping_sub(spot.step);
        let mut own =
            Edge { left: [middle; N], corner: middle, above: [middle; N], right: [middle; N] };
        if there.left {
            for (to, by) in own.left.iter_mut().zip(0usize..) {
                let line = first.wrapping_add(by.wrapping_mul(spot.step));
                *to = get(line.wrapping_sub(1));
            }
        }
        if there.corner {
            own.corner = get(up.wrapping_sub(1));
        }
        let row = |from: usize| {
            let all = self.planes.get(plane).and_then(|own| own.get(from..));
            all.and_then(|own| own.first_chunk::<N>()).map(|own| each(own, T::wide))
        };
        if there.above {
            own.above = row(up).unwrap_or(own.above);
            own.right = [own.above.last().copied().unwrap_or(middle); N];
            if there.right {
                own.right = row(up.wrapping_add(N)).unwrap_or(own.right);
            }
        }
        own
    }

    /// Puts rows of samples in their place.
    fn write<const N: usize>(
        &mut self,
        (plane, spot): (usize, Spot),
        (x, y): (usize, usize),
        own: &[[u16; N]],
    ) {
        let first = spot.first.wrapping_add(y.wrapping_mul(spot.step)).wrapping_add(x);
        let Some(all) = self.planes.get_mut(plane).and_then(|own| own.get_mut(first..)) else {
            return;
        };
        let mut lines = [[T::default(); N]; SIDE];
        narrow(own, &mut lines);
        for (to, from) in all.chunks_mut(spot.step.max(1)).zip(&lines).take(own.len()) {
            let Some(to) = to.first_chunk_mut::<N>() else { return };
            *to = *from;
        }
    }

    /// Adds to what is there.
    fn add<const N: usize>(
        &mut self,
        (plane, spot): (usize, Spot),
        (x, y): (usize, usize),
        own: &[[i16; N]; N],
        most: i32,
    ) {
        let first = spot.first.wrapping_add(y.wrapping_mul(spot.step)).wrapping_add(x);
        let Some(all) = self.planes.get_mut(plane).and_then(|own| own.get_mut(first..)) else {
            return;
        };
        let most = short(most).cast_signed();
        let mut sums = [[0u16; N]; N];
        for ((to, row), more) in sums.iter_mut().zip(all.chunks(spot.step.max(1))).zip(own) {
            let Some(row) = row.first_chunk::<N>() else { return };
            *to = each(row, T::wide);
            for (to, more) in to.iter_mut().zip(more) {
                #[cfg(test)]
                tell::sum(to.cast_signed().saturating_add(*more), most);
                *to = sum(*to, *more, most);
            }
        }
        let mut lines = [[T::default(); N]; N];
        narrow(&sums, &mut lines);
        for (to, from) in all.chunks_mut(spot.step.max(1)).zip(&lines) {
            let Some(to) = to.first_chunk_mut::<N>() else { return };
            *to = *from;
        }
    }

    /// The quantizer of a plane, with what more bits a sample add; `None` where there is no transform.
    fn quantizer(&self, block: &Block, plane: usize) -> Option<u32> {
        let set = &self.source.set;
        let [light, colour] = set.sequence.depths;
        let more = |own: u8| i32::from(own).wrapping_sub(8).wrapping_mul(6);
        let first = i32::from(block.quantizer).wrapping_add(more(light));
        let is_plain = first == 0 && set.sequence.has_lossless;
        #[cfg(test)]
        tell::begin(is_plain);
        if is_plain {
            return None;
        }
        let own = match plane.checked_sub(1) {
            None => first,
            Some(at) => {
                let offset = set.parameters.offsets.get(at).copied().unwrap_or(0);
                colour_quantizer(block.quantizer, offset, more(colour)).wrapping_add(more(colour))
            }
        };
        u32::try_from(own).ok()
    }

    /// Brightness, or a colour that is stored like it: `kind` says which weights it has, `plane` where it goes.
    fn light(&mut self, block: &Block, kind: usize, plane: usize) {
        let counts = block.counts.get(kind).copied().unwrap_or([0; 16]);
        if !block.is_own() && counts == [0; 16] {
            return;
        }
        let target = (plane, self.spot(plane));
        let most = self.shape.most(plane);
        let quantizer = self.quantizer(block, kind);
        let scales = self.source.scales;
        // (Those stored apart have weights of their own too.)
        let weights = if self.shape.is_apart { plane } else { kind };
        let list = weights.wrapping_add(if block.is_own() { 0 } else { 3 });
        let six = quantizer.unwrap_or(0).wrapping_div(6);
        let is_arithmetic = self.source.set.parameters.is_arithmetic;
        let mut first = [0i32; 16];
        if block.made == Made::Whole {
            self.whole(block, target, most);
            let bit = [1u8, 2, 4].get(kind).copied().unwrap_or(1);
            if block.slowest & bit != 0 {
                let count = block.firsts.get(kind).copied().unwrap_or(0);
                place_plain(&mut first, self.take(count.into()));
                if let Some(quantizer) = quantizer {
                    let by = scales.small(list, quantizer).first().copied().unwrap_or(16);
                    first = slowest(&first, by, six);
                }
            }
        }
        if block.is_large {
            let list = weights.wrapping_mul(2).wrapping_add(usize::from(!block.is_own()));
            for (spot, at) in [0usize, 2, 8, 10].into_iter().zip(0usize..) {
                let (x, y) = ((spot & 3).wrapping_mul(4), spot.wrapping_shr(2).wrapping_mul(4));
                let get = |by: usize| counts.get(spot.wrapping_add(by)).copied().unwrap_or(0);
                let count = if is_arithmetic {
                    usize::from(get(0))
                } else {
                    [0, 1, 4, 5].iter().fold(0usize, |sum, by| sum.wrapping_add(get(*by).into()))
                };
                let mode = block.modes.get(spot).copied().unwrap_or(2);
                if block.made == Made::Large {
                    let there = self.there(at.wrapping_mul(4), 8);
                    let edge = self.edge::<8>(target, (x, y), there, most);
                    let own = square(mode, &smooth(&edge, there), there, short(most));
                    self.write(target, (x, y), &own);
                }
                if count == 0 {
                    continue;
                }
                let mut own = [0i32; 64];
                if let Some(quantizer) = quantizer {
                    let by = scales.large(list, quantizer);
                    place(&mut own, self.take(count), by, six, 6);
                    self.add(target, (x, y), &large(&own), most);
                } else {
                    place_plain(&mut own, self.take(count));
                    let way = if block.made == Made::Large { mode } else { 2 };
                    self.add(target, (x, y), &unchanged::<8>(&own, way), most);
                }
            }
            return;
        }
        let mut all = [[0i32; 16]; 16];
        for (spot, at) in ORDER.into_iter().zip(0usize..) {
            let (x, y) = ((spot & 3).wrapping_mul(4), spot.wrapping_shr(2).wrapping_mul(4));
            let mode = block.modes.get(spot).copied().unwrap_or(2);
            if block.made == Made::Small {
                let there = self.there(at, 4);
                let edge = self.edge::<4>(target, (x, y), there, most);
                let own = square(mode, &edge, there, short(most));
                self.write(target, (x, y), &own);
            }
            let count = usize::from(counts.get(spot).copied().unwrap_or(0));
            let slowest = first.get(spot).copied().unwrap_or(0);
            if count == 0 && slowest == 0 {
                continue;
            }
            let mut own = [0i32; 16];
            if let Some(quantizer) = quantizer {
                place(&mut own, self.take(count), scales.small(list, quantizer), six, 4);
            } else {
                place_plain(&mut own, self.take(count));
            }
            if block.made == Made::Whole {
                own[0] = slowest;
            }
            if quantizer.is_some() {
                self.add(target, (x, y), &small(&own), most);
            } else if block.made == Made::Whole {
                lay_down(&mut all, (x, y), &own);
            } else {
                let way = if block.is_own() { mode } else { 2 };
                self.add(target, (x, y), &unchanged::<4>(&own, way), most);
            }
        }
        if quantizer.is_none() && block.made == Made::Whole {
            self.add(target, (0, 0), &unchanged::<16>(all.as_flattened(), block.modes[0]), most);
        }
    }

    /// What there is next to a square of 4 by 4 or 8 by 8, by the number of its first one in the order they are stored.
    fn there(&self, at: usize, side: usize) -> There {
        let spot = ORDER.get(at).copied().unwrap_or(0);
        let (x, y) = (spot & 3, spot.wrapping_shr(2));
        let wide = side.wrapping_div(4);
        let is_large = wide == 2;
        let is_above = self.is_there(self.near.above);
        let right = match (y, x.wrapping_add(wide)) {
            (0, 4) => self.is_there(self.near.right),
            (0, _) => is_above,
            (_, 4) => false,
            // (Those of the first two rows of 8 by 8 were made before it; of 4 by 4, all but those of a later square of 8 by 8, or of
            // the last of four.)
            _ if is_large => true,
            _ => !matches!(at, 3 | 7 | 11 | 13 | 15),
        };
        There {
            left: if x == 0 {
                self.is_left_there(y) && (!is_large || self.is_left_there(y.wrapping_add(1)))
            } else {
                true
            },
            above: y > 0 || is_above,
            right,
            corner: match (x, y) {
                (0, _) => self.is_corner_there(y),
                (_, 0) => is_above,
                _ => true,
            },
        }
    }

    /// What there is next to the macroblock as a whole.
    fn there_all(&self) -> There {
        There {
            left: (0..4).all(|row| self.is_left_there(row)),
            above: self.is_there(self.near.above),
            right: false,
            corner: self.is_corner_there(0),
        }
    }

    /// A macroblock that is made of what is next to it as a whole (§8.3.3).
    fn whole(&mut self, block: &Block, target: (usize, Spot), most: i32) {
        let there = self.there_all();
        let edge = self.edge::<16>(target, (0, 0), there, most);
        let mode = block.modes[0];
        if mode < 3 {
            let own = square(mode, &edge, there, short(most));
            return self.write(target, (0, 0), &own);
        }
        let own = slope((&edge.left, &edge.above), edge.corner, short(most));
        self.write(target, (0, 0), &own);
    }

    /// Colours that have less samples than brightness (§8.3.4, §8.5.4).
    fn colours(&mut self, block: &Block) {
        if block.is_own() {
            self.colours_inside(block);
        }
        let [_, counts @ ..] = &block.counts;
        if block.slowest & 6 == 0 && *counts == [[0; 16]; 2] {
            return;
        }
        let count = if self.shape.colours == 2 { 8usize } else { 4 };
        let mut first = [[0i32; 8]; 2];
        for (first, (plane, bit)) in first.iter_mut().zip([(1usize, 2u8), (2, 4)]) {
            if block.slowest & bit == 0 {
                continue;
            }
            let taken = block.firsts.get(plane).copied().unwrap_or(0);
            place_plain(first, self.take(taken.into()));
            let Some(quantizer) = self.quantizer(block, plane) else { continue };
            let list = plane.wrapping_add(if block.is_own() { 0 } else { 3 });
            let by = |quantizer: u32| {
                let own = self.source.scales.small(list, quantizer);
                (own.first().copied().unwrap_or(16), quantizer.wrapping_div(6))
            };
            if count == 8 {
                let (by, six) = by(quantizer.wrapping_add(3));
                *first = slowest_of_eight(first, by, six);
            } else {
                let (by, six) = by(quantizer);
                let [a, b, c, d, ..] = *first;
                let own = slowest_of_four([a, b, c, d], by, six);
                for (to, from) in first.iter_mut().zip(own) {
                    *to = from;
                }
            }
        }
        for (first, plane) in first.iter().zip([1usize, 2]) {
            let target = (plane, self.spot(plane));
            let most = self.shape.most(plane);
            let quantizer = self.quantizer(block, plane);
            let six = quantizer.unwrap_or(0).wrapping_div(6);
            let list = plane.wrapping_add(if block.is_own() { 0 } else { 3 });
            let counts = block.counts.get(plane).copied().unwrap_or([0; 16]);
            // (How they are made says in what order what is unchanged adds up: 0 for down, 1 for across.)
            let way = match (block.is_own(), block.colour_mode) {
                (true, 1) => 1,
                (true, 2) => 0,
                _ => 2,
            };
            let mut all = [[0i32; 16]; 16];
            for ((spot, slowest), count) in (0..count).zip(first).zip(counts) {
                if count == 0 && *slowest == 0 {
                    continue;
                }
                let (x, y) = ((spot & 1).wrapping_mul(4), spot.wrapping_shr(1).wrapping_mul(4));
                let mut own = [0i32; 16];
                if let Some(quantizer) = quantizer {
                    let by = self.source.scales.small(list, quantizer);
                    place(&mut own, self.take(count.into()), by, six, 4);
                    own[0] = *slowest;
                    self.add(target, (x, y), &small(&own), most);
                } else {
                    place_plain(&mut own, self.take(count.into()));
                    own[0] = *slowest;
                    lay_down(&mut all, (x, y), &own);
                }
            }
            if quantizer.is_none() {
                let all = unchanged::<16>(all.as_flattened(), way);
                let (_, high) = self.shape.block(plane);
                for (part, y) in all.as_chunks::<8>().0.iter().zip([0usize, 8]).take(high / 8) {
                    let part = part.map(|own| own.first_chunk::<8>().copied().unwrap_or_default());
                    self.add(target, (0, y), &part, most);
                }
            }
        }
    }

    fn colours_inside(&mut self, block: &Block) {
        let there = self.there_all();
        for plane in [1, 2] {
            let target = (plane, self.spot(plane));
            let most = self.shape.most(plane);
            let (_, high) = self.shape.block(plane);
            let edges = [0usize, 8].map(|y| {
                let left = self.near.left.is_some();
                let there = There { above: there.above && y == 0, left, ..there };
                self.edge::<8>(target, (0, y), there, most)
            });
            let above = edges[0].above;
            match block.colour_mode {
                0 => self.colour_means(target, there, (&edges, high), most),
                1 => {
                    for (edge, y) in edges.iter().zip([0usize, 8]).take(high / 8) {
                        self.write(target, (0, y), &edge.left.map(|own| [own; 8]));
                    }
                }
                2 => {
                    for y in [0usize, 8].into_iter().take(high / 8) {
                        self.write(target, (0, y), &[above; 8]);
                    }
                }
                _ => {
                    let (corner, most) = (edges[0].corner, short(most));
                    if high == 8 {
                        let own = slope((&edges[0].left, &above), corner, most);
                        self.write(target, (0, 0), &own);
                    } else {
                        let mut left = [0u16; 16];
                        let all = edges.iter().flat_map(|own| own.left);
                        for (to, from) in left.iter_mut().zip(all) {
                            *to = from;
                        }
                        self.write(target, (0, 0), &slope((&left, &above), corner, most));
                    }
                }
            }
        }
    }

    /// Each square of 4 by 4 of a colour is a mean of what is next to it (§8.3.4.1 to §8.3.4.3).
    fn colour_means(
        &mut self,
        target: (usize, Spot),
        there: There,
        (edges, high): (&[Edge<8>; 2], usize),
        most: i32,
    ) {
        // (Of four samples each.)
        let sum = |own: &[u16; 8], at: usize| {
            own.chunks(4)
                .nth(at)
                .map(|own| own.iter().fold(0i32, |sum, own| sum.wrapping_add((*own).into())))
        };
        for y in 0..high.wrapping_div(4) {
            let edge = edges.get(y.wrapping_shr(1)).unwrap_or(&edges[0]);
            let is_there = if high == 16 {
                self.is_left_there(y)
            } else {
                // (Four samples are two rows of squares of brightness.)
                let row = y.wrapping_mul(2);
                self.is_left_there(row) && self.is_left_there(row.wrapping_add(1))
            };
            let left = sum(&edge.left, y & 1).filter(|_| is_there);
            for x in 0..2usize {
                let above = sum(&edges[0].above, x).filter(|_| there.above);
                let one = |own: i32| own.wrapping_add(2).wrapping_shr(2);
                // (On the way down the right, and on the left below the first, one side goes before the other.)
                let own = match (left, above) {
                    (Some(left), Some(above)) => match (x, y) {
                        (0, 0) => left.wrapping_add(above).wrapping_add(4).wrapping_shr(3),
                        (1, 0) => one(above),
                        (0, _) => one(left),
                        _ => left.wrapping_add(above).wrapping_add(4).wrapping_shr(3),
                    },
                    (Some(own), None) | (None, Some(own)) => one(own),
                    (None, None) => most.wrapping_shr(1).wrapping_add(1),
                };
                let place = (x.wrapping_mul(4), y.wrapping_mul(4));
                self.write(target, place, &[[short(own); 4]; 4]);
            }
        }
    }

    /// What was made of another picture, once its waves have levels as if they were told (§8.6.1, §8.6.2).
    fn switched(&mut self, block: &Block) {
        let slice = self.source.set.slice;
        let offsets = self.source.set.parameters.offsets;
        let get = |own: i32| u32::try_from(own).unwrap_or(0);
        for plane in 0..3usize {
            let of = |own: i8| match plane.checked_sub(1).and_then(|at| offsets.get(at)) {
                Some(offset) => get(colour_quantizer(own, *offset, 0)),
                None => get(own.into()),
            };
            let switch = Switch {
                quantizer: of(block.quantizer),
                switching: of(slice.switching),
                is_once: slice.is_switch,
            };
            let target = (plane, self.spot(plane));
            let counts = block.counts.get(plane).copied().unwrap_or([0; 16]);
            if plane == 0 {
                for spot in ORDER {
                    let count = counts.get(spot).copied().unwrap_or(0);
                    let mut told = [0i32; 16];
                    place_plain(&mut told, self.take(count.into()));
                    let place = ((spot & 3).wrapping_mul(4), spot.wrapping_shr(2).wrapping_mul(4));
                    let waves = waves(&self.square(target, place));
                    self.switch(target, place, (&waves, &told, None), switch);
                }
                continue;
            }
            // (Of both colours the slowest come first.)
            let mut first = [[0i32; 4]; 2];
            if plane == 1 {
                for (first, count) in first.iter_mut().zip(block.firsts.iter().skip(1)) {
                    place_plain(first, self.take((*count).into()));
                }
                self.slowest = first[1];
            } else {
                first[0] = self.slowest;
            }
            let [first, _] = first;
            let places = [(0usize, 0usize), (4, 0), (0, 4), (4, 4)];
            let all = places.map(|place| waves(&self.square(target, place)));
            let slowest = ways_of_four(all.map(|own| own[0]));
            let mut levels = [0i32; 4];
            for ((to, wave), told) in levels.iter_mut().zip(slowest).zip(first) {
                *to = switch.level(0, wave, told, 1);
            }
            let slowest = ways_of_four(levels).map(|own| switch.wave(0, own).wrapping_shr(1));
            for (((place, waves), slowest), count) in
                places.into_iter().zip(&all).zip(slowest).zip(counts)
            {
                let mut told = [0i32; 16];
                place_plain(&mut told, self.take(count.into()));
                self.switch(target, place, (waves, &told, Some(slowest)), switch);
            }
        }
    }

    /// What is in a square of 4 by 4 now.
    fn square(&self, (plane, spot): (usize, Spot), (x, y): (usize, usize)) -> [[i32; 4]; 4] {
        let first = spot.first.wrapping_add(y.wrapping_mul(spot.step)).wrapping_add(x);
        [0usize, 1, 2, 3].map(|row| {
            let from = first.wrapping_add(row.wrapping_mul(spot.step));
            [0usize, 1, 2, 3].map(|column| self.get(plane, from.wrapping_add(column)))
        })
    }

    fn switch(
        &mut self,
        target: (usize, Spot),
        place: (usize, usize),
        (waves, told, slowest): (&[i32; 16], &[i32; 16], Option<i32>),
        switch: Switch,
    ) {
        let mut own = [0i32; 16];
        for (((to, wave), told), at) in own.iter_mut().zip(waves).zip(told).zip(0usize..) {
            *to = switch.wave(at, switch.level(at, *wave, *told, 0));
        }
        if let Some(slowest) = slowest {
            own[0] = slowest;
        }
        let own = small(&own);
        let own = own.map(|own| each(&own, |own| own.clamp(0, 255).cast_unsigned()));
        self.write(target, place, &own);
    }

    /// Makes the macroblock of other pictures.
    fn others(&mut self, own: usize) {
        let Some(motion) = self.motion.get(self.at) else { return };
        let same = |of: &[usize]| {
            let first = of.first().copied().unwrap_or(0);
            motion.vectors.iter().all(|own| of.iter().all(|at| own.get(*at) == own.get(first)))
        };
        let is_one = motion.refs.iter().all(|own| own.iter().all(|which| *which == own[0]));
        if is_one && same(&ORDER) {
            return self.part(motion, (0, 0), (16, 16), own);
        }
        for quarter in 0..4usize {
            let (x, y) = ((quarter & 1).wrapping_mul(2), quarter & 2);
            let first = y.wrapping_mul(4).wrapping_add(x);
            let four = [0, 1, 4, 5].map(|by: usize| first.wrapping_add(by));
            if same(&four) {
                self.part(motion, (x, y), (8, 8), own);
            } else {
                for spot in four {
                    self.part(motion, (spot & 3, spot.wrapping_shr(2)), (4, 4), own);
                }
            }
        }
    }

    /// Makes a part of it, `x` and `y` being in squares of 4 by 4.
    fn part(
        &mut self,
        motion: &Motion,
        (x, y): (usize, usize),
        (wide, high): (usize, usize),
        own: usize,
    ) {
        let spot = y.wrapping_mul(4).wrapping_add(x);
        let quarter = (y & 2) | x.wrapping_shr(1);
        let get = |list: usize| {
            let which = motion.refs.get(list).and_then(|own| own.get(quarter)).copied();
            let vector = motion.vectors.get(list).and_then(|own| own.get(spot)).copied();
            which.filter(|own| *own >= 0).zip(vector)
        };
        let lists = [get(0), get(1)];
        let sheets = [0usize, 1].map(|list| {
            lists.get(list).copied().flatten().and_then(|own| self.sheets(list, own.0))
        });
        let across = self.shape.across.max(1);
        let (column, row) = split(self.at, across);
        let row = if self.lines == Lines::All { row } else { row.wrapping_shr(1) };
        let start = |at: usize, by: usize| {
            i32::try_from(at.wrapping_mul(16).wrapping_add(by.wrapping_mul(4))).unwrap_or(0)
        };
        let (left, top) = (start(column, x), start(row, y));
        for plane in 0..3usize {
            let is_light = self.shape.colours == 3 || plane == 0;
            if !is_light && self.shape.colours == 0 {
                break;
            }
            let to = if self.shape.is_apart { own } else { plane };
            let (block_wide, block_high) = self.shape.block(to);
            let (by_x, by_y) = (block_wide.wrapping_div(8), block_high.wrapping_div(8));
            // (1 for half as many samples, and 2 for as many as there are of brightness.)
            let size =
                (wide.wrapping_mul(by_x).wrapping_shr(1), high.wrapping_mul(by_y).wrapping_shr(1));
            let most = self.shape.most(to);
            let mut has = [false; 2];
            for (list, has) in (0usize..).zip(&mut has) {
                let Some((_, [over, down])) = lists.get(list).copied().flatten() else {
                    continue;
                };
                let Some((own, lines)) = sheets.get(list).copied().flatten() else { continue };
                let view = View::new(own, (&self.shape, to), lines);
                *has = true;
                let x = left.wrapping_mul(4).wrapping_add(over.into());
                let mut y = top.wrapping_mul(4).wrapping_add(down.into());
                if is_light {
                    T::light(&view, (x, y), size, most, (&mut *self.room, list));
                    continue;
                }
                if by_y == 1 {
                    // Lines of colour lie elsewhere in the other field (Table 8-9).
                    y = y.wrapping_add(match (self.lines, lines) {
                        (Lines::Upper, Lines::Lower) => -2,
                        (Lines::Lower, Lines::Upper) => 2,
                        _ => 0,
                    });
                } else {
                    // (Four of brightness are as many of colour down: in eighths it is twice as much.)
                    y = y.wrapping_mul(2);
                }
                T::colour(&view, (x, y), size, (&mut *self.room, list));
            }
            // (There is always something: what was left there of another row would be told apart by who made that one.)
            let which = self.weigh((has, lists), plane, (size.1, most)).unwrap_or_else(|| {
                let grey = T::narrow(short(most.wrapping_shr(1).wrapping_add(1)));
                self.room.parts[0] = [[grey; SIDE]; SIDE];
                0
            });
            let spot = self.spot(to);
            let place = (
                x.wrapping_mul(block_wide).wrapping_div(4),
                y.wrapping_mul(block_high).wrapping_div(4),
            );
            self.lay((to, spot), place, size, which);
        }
    }

    /// Another picture, or the field of it that is meant, and which one that is. If it is not there, any other will do: the picture is
    /// said not to be whole.
    fn sheets(&self, list: usize, which: i8) -> Option<(Taking<'b, T>, Lines)> {
        let other = self.source.set.other(list, which, self.lines);
        let lines = other.map_or(self.lines, |own| own.lines);
        let Source { by, is_second, spare, .. } = *self.source;
        let own = other.and_then(|own| by.sheets(&own, is_second)).or(spare)?;
        Some((own, lines))
    }

    fn lay(
        &mut self,
        (plane, spot): (usize, Spot),
        (x, y): (usize, usize),
        (wide, high): (usize, usize),
        which: usize,
    ) {
        let first = spot.first.wrapping_add(y.wrapping_mul(spot.step)).wrapping_add(x);
        let Some(all) = self.planes.get_mut(plane).and_then(|own| own.get_mut(first..)) else {
            return;
        };
        let Some(part) = self.room.parts.get(which) else { return };
        let part = part.get(..high).unwrap_or(part);
        match wide {
            16 => lay::<T, 16>(all, spot.step, part),
            8 => lay::<T, 8>(all, spot.step, part),
            4 => lay::<T, 4>(all, spot.step, part),
            _ => lay::<T, 2>(all, spot.step, part),
        }
    }

    /// Weighs what was taken from one picture, or from two (§8.4.2.3): in which part it is then, if there is any.
    fn weigh(
        &mut self,
        (has, lists): ([bool; 2], [Option<Taken>; 2]),
        plane: usize,
        (high, most): (usize, i32),
    ) -> Option<usize> {
        let set = &self.source.set;
        let is_mixed = set.slice.lines != self.lines;
        let which = lists.map(|own| own.map_or(0, |own| own.0));
        // What is told is for 8 bits a sample.
        let depth = if plane == 0 { set.sequence.depths[0] } else { set.sequence.depths[1] };
        let more = u32::from(depth).wrapping_sub(8);
        let told = |list: usize| {
            let balance = set.slice.balance.as_ref()?;
            let at = usize::try_from(*which.get(list)?).ok()?;
            let at = if is_mixed { at.wrapping_shr(1) } else { at };
            let (by, add) = *balance.all.get(list)?.get(at)?.get(plane)?;
            Some((i32::from(by), i32::from(add).wrapping_shl(more)))
        };
        let bits = set
            .slice
            .balance
            .as_ref()
            .map(|own| u32::from(if plane == 0 { own.bits[0] } else { own.bits[1] }));
        match has {
            [false, false] => None,
            [true, true] => {
                if let Some(((first, second), bits)) = told(0).zip(told(1)).zip(bits) {
                    let add = first.1.wrapping_add(second.1).wrapping_add(1).wrapping_shr(1);
                    let (one, other) = two(&mut self.room.parts);
                    both((one, other), high, bits, ([first.0, second.0], add), most);
                    return Some(0);
                }
                let by = if set.parameters.weighting == 2 { self.by_time(which) } else { [32; 2] };
                let (one, other) = two(&mut self.room.parts);
                if by == [32; 2] {
                    T::mean(one, other, high);
                } else {
                    both((one, other), high, 5, (by, 0), most);
                }
                Some(0)
            }
            [is_first, _] => {
                let own = usize::from(!is_first);
                let by = told(own).zip(bits);
                // (Most are to stay as they are.)
                let by = by.filter(|(by, bits)| *by != (1i32.wrapping_shl(*bits), 0));
                if let (Some((by, bits)), Some(part)) = (by, self.room.parts.get_mut(own)) {
                    T::weighed(part, high, bits, by, most);
                }
                Some(own)
            }
        }
    }

    /// The nearer one in time weighs more (§8.4.2.3.1, 8-280 and those after it).
    fn by_time(&self, which: [i8; 2]) -> [i32; 2] {
        let set = &self.source.set;
        let [first, second] = [0usize, 1]
            .map(|list| which.get(list).and_then(|which| set.other(list, *which, self.lines)));
        let even = [32, 32];
        let Some((first, second)) = first.zip(second) else { return even };
        let now = when(set.order, self.lines);
        let [one, two] = [first, second].map(|own| when(own.order, own.lines));
        let part = share(now, one, two).map(|own| own.wrapping_shr(2));
        match part.filter(|own| (-64..=128).contains(own)) {
            Some(part) if !first.is_long && !second.is_long => [64i32.wrapping_sub(part), part],
            _ => even,
        }
    }
}

/// Back to samples, sixteen at a time: for less there is no instruction. (All squares have a multiple of that.)
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
fn narrow<T: Sample, const N: usize>(from: &[[u16; N]], to: &mut [[T; N]]) {
    let to = to.as_flattened_mut().as_chunks_mut::<16>().0;
    for (to, from) in to.iter_mut().zip(from.as_flattened().as_chunks().0) {
        *to = each(from, T::narrow);
    }
}

/// Both parts at once.
fn two<T>([one, other]: &mut [Part<T>; 2]) -> (&mut Part<T>, &Part<T>) {
    (one, other)
}

/// From which picture of a list a part is taken, and how far from its place.
type Taken = (i8, [i16; 2]);

/// Puts a part in its place, row by row.
fn lay<T: Sample, const W: usize>(to: &mut [T], step: usize, part: &[[T; SIDE]]) {
    let mut at = 0usize;
    for from in part {
        let to = to.get_mut(at..).and_then(|own| own.first_chunk_mut::<W>());
        if let (Some(to), Some(from)) = (to, from.first_chunk::<W>()) {
            *to = *from;
        }
        at = at.saturating_add(step);
    }
}

/// Two by two numbers, added up and taken from one another in four ways.
#[expect(clippy::many_single_char_names, reason = "waves and their sums, as the standard has them")]
fn ways_of_four([a, b, c, d]: [i32; 4]) -> [i32; 4] {
    let (e, f) = (a.wrapping_add(b), a.wrapping_sub(b));
    let (g, h) = (c.wrapping_add(d), c.wrapping_sub(d));
    [e.wrapping_add(g), f.wrapping_add(h), e.wrapping_sub(g), f.wrapping_sub(h)]
}

/// Puts what a square of 4 by 4 adds in its place in a macroblock.
fn lay_down(all: &mut [[i32; 16]; 16], (x, y): (usize, usize), own: &[i32; 16]) {
    for (to, from) in all.iter_mut().skip(y).zip(own.as_chunks::<4>().0) {
        for (to, from) in to.iter_mut().skip(x).zip(from) {
            *to = *from;
        }
    }
}

/// What a square adds where there is no transform: as it is; or, where it is made of what is above it or to its left, each with all
/// before it in that direction (§8.5.15).
fn unchanged<const N: usize>(own: &[i32], mode: u8) -> [[i16; N]; N] {
    let mut to = [[0i32; N]; N];
    for (to, from) in to.iter_mut().zip(own.as_chunks::<N>().0) {
        *to = *from;
    }
    if mode == 0 {
        let mut last = [0; N];
        for row in &mut to {
            for (own, last) in row.iter_mut().zip(&mut last) {
                *own = own.wrapping_add(*last);
                *last = *own;
            }
        }
    } else if mode == 1 {
        for row in &mut to {
            let mut last = 0i32;
            for own in row {
                *own = own.wrapping_add(last);
                last = *own;
            }
        }
    }
    to.map(|own| each(&own, |own| short(own).cast_signed()))
}

/// Whether what is stored without loss adds up to more than a sample can be, or less: no film may do that (§8.5.1), and decoders differ.
/// The tests, whose films are drawn by lot, have to know.
#[cfg(test)]
pub(crate) mod tell {
    use std::cell::Cell;

    thread_local! {
        static IS_PLAIN: Cell<bool> = const { Cell::new(false) };
        static IS_OVER: Cell<bool> = const { Cell::new(false) };
    }

    pub(super) fn begin(is_plain: bool) {
        IS_PLAIN.set(is_plain);
    }

    pub(super) fn sum(own: i16, most: i16) {
        if IS_PLAIN.get() && !(0..=most).contains(&own) {
            IS_OVER.set(true);
        }
    }

    /// Whether there was any since this was asked last.
    pub(crate) fn was_over() -> bool {
        IS_OVER.replace(false)
    }
}
