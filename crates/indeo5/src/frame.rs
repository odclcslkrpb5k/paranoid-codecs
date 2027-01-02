//! A frame, its bands, and how they make a picture.

use crate::band::{Heading, Shape, band};
use crate::head::{self, BANDS, Group, Head, Kind};
use crate::slant::Block;
use crate::tables::Way;
use crate::{Error, Layer, many, old};
use std::sync::atomic::{AtomicBool, Ordering};

/// What is added to each sample of a picture: they are stored as more or less than the middle.
const MIDDLE: i32 = 128;

/// Samples of a band, a row after the other.
#[derive(Debug, Default)]
pub(crate) struct Plane {
    /// Both are whole blocks.
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) samples: Vec<i16>,
}

#[derive(Debug, Default)]
pub(crate) struct Frame {
    /// Light, or its four bands; then the colours red and blue.
    pub(crate) bands: [Plane; BANDS],
}

/// How large a band is, of what is to be seen.
pub(crate) fn seen(group: &Group, number: usize) -> (usize, usize) {
    let side = |own: u32| {
        let own = usize::try_from(own).unwrap_or(0);
        if group.is_colour(number) {
            own.div_ceil(4)
        } else if group.is_split {
            own.div_ceil(2)
        } else {
            own
        }
    };
    (side(group.size.0), side(group.size.1))
}

/// And what its blocks are, if they can have a past, and steps where nothing is stored.
fn shape(group: &Group, number: usize, (has_past, has_all_steps): (bool, bool)) -> Shape {
    let has_halves = group.halves.get(number).copied().unwrap_or(false);
    let [light, colours] = group.has_four;
    let has_all_steps = has_all_steps && number == 0;
    let own = |way, has_four: bool| Shape {
        way,
        across: if has_four { 2 } else { 1 },
        has_halves,
        has_past,
        has_all_steps,
        ratio: 1,
    };
    let way = group.ways.get(number).copied().flatten();
    if group.is_colour(number) {
        // (Motions go as far as the sides of what has a head are to each other.)
        let first = shape(group, 0, (has_past, false)).sides().1;
        let own = own(way.unwrap_or(Way::COLOURS), colours);
        let ratio = first.checked_div(own.sides().1).and_then(|own| i32::try_from(own).ok());
        return Shape { ratio: ratio.unwrap_or(1), ..own };
    }
    own(way.unwrap_or(Way::light(None)), light)
}

/// How large a band is as it is held: whole blocks, or fours of them.
pub(crate) fn held(group: &Group, number: usize) -> (usize, usize) {
    let (width, height) = seen(group, number);
    let (_, side) = shape(group, number, (false, false)).sides();
    let whole = |own: usize| own.div_ceil(side.max(1)).saturating_mul(side);
    (whole(width), whole(height))
}

impl Plane {
    /// One like that of an earlier picture, if there is such and it is as large; else of nothing.
    fn new((width, height): (usize, usize), past: Option<&Self>) -> Result<Self, Error> {
        let all = width.saturating_mul(height);
        let mut samples = Vec::new();
        samples.try_reserve_exact(all).map_err(|_e| Error::OutOfMemory)?;
        if let Some(past) = past {
            samples.extend_from_slice(&past.samples);
        }
        samples.resize(all, 0);
        Ok(Self { width, height, samples })
    }

    /// Puts a block where it belongs.
    pub(crate) fn put(&mut self, (x, y): (usize, usize), side: usize, own: &Block) {
        let at = y.saturating_mul(self.width).saturating_add(x);
        let rows = self.samples.get_mut(at..).unwrap_or_default();
        for (to, from) in rows.chunks_mut(self.width.max(1)).zip(own).take(side) {
            for (to, from) in to.iter_mut().zip(from).take(side) {
                let own = (*from).max(i16::MIN.into()).min(i16::MAX.into());
                *to = i16::try_from(own).unwrap_or(0);
            }
        }
    }

    /// The sum that a band is stored with, over what is to be seen.
    fn sum(&self, (width, height): (usize, usize)) -> u16 {
        let mut all = 0u16;
        for row in self.samples.chunks(self.width.max(1)).take(height) {
            for own in row.iter().take(width) {
                all = all.wrapping_add(own.cast_unsigned());
            }
        }
        all
    }

    fn row(&self, number: usize) -> &[i16] {
        let from = number.saturating_mul(self.width);
        self.samples.get(from..).and_then(|own| own.get(..self.width)).unwrap_or_default()
    }
}

/// Makes a frame, and says whether all of it was there.
pub(crate) fn make(
    head: &Head<'_>,
    past: Option<&Frame>,
    stop: &AtomicBool,
) -> Result<(Frame, bool), Error> {
    let mut frame = Frame::default();
    let group = &head.group;
    let has_past = head.kind != Kind::Whole;
    let mut is_whole = has_past == past.is_some();
    let mut rest = Some(head.rest);
    let (mut first, mut later): (Vec<Heading>, Vec<Heading>) = (Vec::new(), Vec::new());
    for (to, number) in frame.bands.iter_mut().zip(0..group.bands()) {
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let size = held(group, number);
        let past = past.and_then(|own| own.bands.get(number));
        let past = past.filter(|own| (own.width, own.height) == size);
        *to = Plane::new(size, past)?;
        // (Where a band cannot be read and is not told how long it is, those after it cannot be found.)
        let read = rest.map(|own| {
            if group.is_old {
                old::band(own, group, number).map(|(own, long, _)| (own, long))
            } else {
                head::band(own, head.has_sizes)
            }
        });
        is_whole &= group.ways.get(number).is_some_and(Option::is_some);
        let Some(Ok((own, long))) = read else {
            (is_whole, rest) = (false, None);
            continue;
        };
        let mut used = long;
        if let Some(own) = own {
            let shape = shape(group, number, (has_past, head.has_all_steps));
            let (known, headings) =
                if number == 0 { (&[][..], &mut first) } else { (&first[..], &mut later) };
            let (bytes, is_right) = band(&own, (&head.book, &shape), (past, known), to, headings)?;
            is_whole &= is_right && own.sum.is_none_or(|own| own == to.sum(seen(group, number)));
            let before = rest.unwrap_or_default().len();
            used = used.or_else(|| {
                is_right.then(|| bytes.saturating_add(before.saturating_sub(own.data.len())))
            });
        } else {
            is_whole &= has_past;
        }
        rest = rest.and_then(|own| own.get(used?..));
    }
    Ok((frame, is_whole))
}

/// A sample as it is to be seen.
fn sample(own: i32) -> u8 {
    u8::try_from(own.saturating_add(MIDDLE).clamp(0, 255)).unwrap_or(0)
}

/// What of a band is to be seen.
fn layer(own: &Plane, (width, height): (usize, usize)) -> Result<Layer, Error> {
    let mut samples = Vec::new();
    samples.try_reserve_exact(width.saturating_mul(height)).map_err(|_e| Error::OutOfMemory)?;
    for row in own.samples.chunks(own.width.max(1)).take(height) {
        samples.extend(row.iter().take(width).map(|own| sample((*own).into())));
    }
    Ok(Layer { width, height, samples })
}

/// Adds so much of each of some rows of a band.
fn mix(to: &mut [i32], from: &Plane, rows: [usize; 3], parts: [i32; 3]) {
    for (much, row) in parts.into_iter().zip(rows) {
        if much != 0 {
            for (to, from) in to.iter_mut().zip(from.row(row)) {
                *to = to.wrapping_add(i32::from(*from).wrapping_mul(much));
            }
        }
    }
}

/// Light from its four bands: of each two rows and two samples, the first is of what lies there, and the second between it and the next.
pub(crate) fn light(
    bands: &[Plane; BANDS],
    (width, height): (usize, usize),
) -> Result<Layer, Error> {
    let [low, upright, across, fine, ..] = bands;
    let (wide, high) = (width.div_ceil(2), height.div_ceil(2));
    let last = high.saturating_sub(1);
    let mut samples = Vec::new();
    samples.try_reserve_exact(width.saturating_mul(height)).map_err(|_e| Error::OutOfMemory)?;
    let (mut soft, mut sharp) = (many(wide, 0i32)?, many(wide, 0i32)?);
    for y in 0..height {
        let at = y.wrapping_shr(1);
        let rows = [at.saturating_sub(1), at, at.saturating_add(1).min(last)];
        let is_first = y.is_multiple_of(2);
        // (Of bands with what is smooth from row to row there is twice as much.)
        let (even, odd) = if is_first { ([0, 4, 0], [2, 2, 0]) } else { ([0, 2, 2], [1, -6, 1]) };
        for (to, smooth, rough) in [(&mut soft, low, upright), (&mut sharp, across, fine)] {
            to.fill(0);
            mix(to, smooth, rows, even);
            mix(to, rough, rows, odd);
        }
        let mut before = sharp.first().copied().unwrap_or(0);
        let mut left = width;
        let next =
            soft.iter().skip(1).chain(soft.last()).zip(sharp.iter().skip(1).chain(sharp.last()));
        for ((soft, sharp), (soft_next, sharp_next)) in soft.iter().zip(&sharp).zip(next) {
            let first = soft.wrapping_mul(2).wrapping_mul(2);
            let first = first.wrapping_add(before.wrapping_add(*sharp).wrapping_mul(2));
            samples.push(sample(first.wrapping_shr(6)));
            left = left.saturating_sub(1);
            if left == 0 {
                break;
            }
            let second = soft.wrapping_add(*soft_next).wrapping_mul(2).wrapping_add(before);
            let second = second.wrapping_sub(sharp.wrapping_mul(6)).wrapping_add(*sharp_next);
            samples.push(sample(second.wrapping_shr(6)));
            left = left.saturating_sub(1);
            before = *sharp;
        }
    }
    Ok(Layer { width, height, samples })
}

/// The same in Indeo 4: each four samples are made of one of each band, which count as much for all, or against some.
fn old_light(bands: &[Plane; BANDS], (width, height): (usize, usize)) -> Result<Layer, Error> {
    let [low, upright, across, fine, ..] = bands;
    let mut samples = Vec::new();
    samples.try_reserve_exact(width.saturating_mul(height)).map_err(|_e| Error::OutOfMemory)?;
    for y in 0..height {
        let [low, upright, across, fine] = [low, upright, across, fine]
            .map(|own| own.row(y.wrapping_shr(1)).iter().copied().map(i32::from));
        let mut left = width;
        for (((low, upright), across), fine) in low.zip(upright).zip(across).zip(fine) {
            let (upright, fine) = if y.is_multiple_of(2) {
                (upright, fine)
            } else {
                (upright.wrapping_neg(), fine.wrapping_neg())
            };
            let even = low.wrapping_add(upright).wrapping_add(2);
            let odd = across.wrapping_add(fine);
            for own in [even.wrapping_add(odd), even.wrapping_sub(odd)].into_iter().take(left) {
                samples.push(sample(own.wrapping_shr(2)));
            }
            left = left.saturating_sub(2);
        }
    }
    Ok(Layer { width, height, samples })
}

/// The picture of a frame: light, and then the colours blue and red.
pub(crate) fn shown(frame: &Frame, group: &Group) -> Result<[Layer; 3], Error> {
    let size = |own: u32| usize::try_from(own).unwrap_or(0);
    let all = (size(group.size.0), size(group.size.1));
    let colours = seen(group, group.bands().saturating_sub(1));
    let [first, red, blue, _, last_red, last_blue] = &frame.bands;
    if group.is_split {
        let light = if group.is_old { old_light } else { light };
        return Ok([
            light(&frame.bands, all)?,
            layer(last_blue, colours)?,
            layer(last_red, colours)?,
        ]);
    }
    Ok([layer(first, all)?, layer(blue, colours)?, layer(red, colours)?])
}
