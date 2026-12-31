//! Gains of `ATRAC3plus`: how loud a band is within a frame, told as up to seven points for each band.

use super::BANDS;
use super::read::small;
use super::tables::{Codes, GAINS};
use crate::bits::Bits;

/// A level that changes nothing.
pub(super) const EVEN: u8 = 6;
/// What a point is taken for that is told by steps from another, which isn't there.
const MISSING: u8 = 7;
/// Bits of a level, all of them 1.
const LEVEL: u8 = 15;
/// The last place in a frame.
const PLACE: u8 = 31;
/// The most points of a band.
const POINTS: usize = 7;

/// A band is as loud as this up to a place, of four samples each.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Point {
    pub level: u8,
    pub place: u8,
}

/// The points of a band.
#[derive(Clone, Copy, Debug)]
pub(super) struct Gains {
    points: [Point; POINTS],
    count: u8,
}

/// Those of all bands.
type All = [Gains; BANDS];

impl Gains {
    /// As loud as it is: no points.
    pub(super) const NEW: Self = Self { points: [Point { level: 0, place: 0 }; POINTS], count: 0 };

    pub(super) fn all(&self) -> impl Iterator<Item = &Point> {
        self.points.iter().take(self.count.into())
    }

    fn all_mut(&mut self) -> impl Iterator<Item = &mut Point> {
        self.points.iter_mut().take(self.count.into())
    }

    /// The point of a number, if there is one.
    fn get(&self, number: usize) -> Option<Point> {
        self.all().nth(number).copied()
    }
}

/// One of the codes of gains.
fn code(bits: &mut Bits<'_>, number: usize) -> Option<u8> {
    GAINS.get(number).and_then(|own: &Codes| own.read(bits))
}

/// The gains of the first channel, or of the second one by the first's.
pub(super) fn read(bits: &mut Bits<'_>, first: Option<&All>) -> Option<All> {
    let mut own = [Gains::NEW; BANDS];
    if !bits.flag() {
        return Some(own);
    }
    let count = bits.count(4).wrapping_add(1);
    let reach = if bits.flag() { bits.count(4).wrapping_add(1) } else { count };
    let told = own.get_mut(..count)?;
    counts(bits, told, first)?;
    levels(bits, told, first)?;
    places(bits, told, first)?;
    // (Each place is after the last.)
    let is_rising = |own: &Gains| {
        let nexts = own.all().skip(1).map(|own| own.place).chain([PLACE.wrapping_add(1)]);
        own.all().zip(nexts).all(|(own, next)| own.place < next)
    };
    if !told.iter().all(is_rising) {
        return None;
    }
    let last = *told.last()?;
    for to in own.iter_mut().take(reach).skip(count) {
        *to = last;
    }
    Some(own)
}

/// How many points each band has.
fn counts(bits: &mut Bits<'_>, own: &mut [Gains], first: Option<&All>) -> Option<()> {
    /// The most points, all bits being 1.
    const MOST: u8 = 7;
    let way = bits.read(2);
    let (size, base) =
        if way == 3 && first.is_none() { (small(bits, 2), small(bits, 3)) } else { (3, 0) };
    let mut last = None;
    for (to, number) in own.iter_mut().zip(0usize..BANDS) {
        let first = first.and_then(|own| own.get(number)).map(|own| own.count);
        to.count = match (way, first, last) {
            (0, ..) => small(bits, 3),
            (2, Some(before), _) | (2, None, Some(before)) => {
                code(bits, 1)?.wrapping_add(before) & MOST
            }
            (3, Some(first), _) => first,
            (3, None, _) => base.wrapping_add(small(bits, size)),
            _ => code(bits, 0)?,
        };
        if to.count > MOST {
            return None;
        }
        last = Some(to.count);
    }
    Some(())
}

/// The levels of a band's points: the first one, and steps from each to the next.
fn level_steps(bits: &mut Bits<'_>, own: &mut Gains) -> Option<()> {
    let mut last = None;
    for to in own.all_mut() {
        to.level = match last {
            None => code(bits, 2)?,
            Some(last) => code(bits, 3)?.wrapping_add(last) & LEVEL,
        };
        last = Some(to.level);
    }
    Some(())
}

/// The levels of all points.
fn levels(bits: &mut Bits<'_>, own: &mut [Gains], first: Option<&All>) -> Option<()> {
    let way = bits.read(2);
    let (size, base) =
        if way == 3 && first.is_none() { (small(bits, 2), small(bits, 4)) } else { (4, 0) };
    // (The band before, where there is one.)
    let mut last: Option<Gains> = None;
    for (own, number) in own.iter_mut().zip(0usize..BANDS) {
        let first = first.and_then(|own| own.get(number));
        let than = first.copied().or(last);
        let is_as_first = way == 2 && first.is_some() && own.count > 0 && !bits.flag();
        match (way, first, last) {
            (0, ..) | (3, None, _) => {
                for to in own.all_mut() {
                    to.level = base.wrapping_add(small(bits, size));
                    if to.level > LEVEL {
                        return None;
                    }
                }
            }
            (1, None, _) | (2, None, None) => level_steps(bits, own)?,
            (2, Some(_), _) if !is_as_first => level_steps(bits, own)?,
            _ => {
                // (Steps from the first channel, or the band before; or as the first channel.)
                let steps = match (way, first) {
                    (1, _) => Some(5),
                    (2, None) => Some(4),
                    _ => None,
                };
                for (to, number) in own.all_mut().zip(0usize..POINTS) {
                    let than =
                        than.and_then(|own| own.get(number)).map_or(MISSING, |own| own.level);
                    let step = steps.map_or(Some(0), |steps| code(bits, steps))?;
                    to.level = than.wrapping_add(step) & LEVEL;
                }
            }
        }
        last = Some(*own);
    }
    Some(())
}

/// A place that comes after another, in as many bits as it needs.
fn plain_place(bits: &mut Bits<'_>, last: Option<u8>) -> u8 {
    let Some(last) = last.filter(|own| *own >= 15) else { return small(bits, 5) };
    let left = PLACE.saturating_sub(1).saturating_sub(last);
    left.checked_ilog2().map_or(PLACE, |size| {
        let size = u8::try_from(size).unwrap_or(0).wrapping_add(1);
        last.wrapping_add(small(bits, size)).wrapping_add(1)
    })
}

/// Whether each point is louder told than the one before: a step up. The first one's isn't asked for.
fn ups(own: &Gains) -> [bool; POINTS] {
    let mut all = [false; POINTS];
    for (to, (last, next)) in all.iter_mut().skip(1).zip(own.all().zip(own.all().skip(1))) {
        *to = next.level > last.level;
    }
    all
}

/// The places of a band's points: the first one plain, and steps from each to the next.
fn place_steps(bits: &mut Bits<'_>, own: &mut Gains) -> Option<()> {
    let ups = ups(own);
    let mut last = None;
    for (to, is_up) in own.all_mut().zip(ups) {
        to.place = match last {
            None => small(bits, 5),
            Some(last) => code(bits, if is_up { 9 } else { 7 })?.wrapping_add(last),
        };
        last = Some(to.place);
    }
    Some(())
}

/// The places of all points.
fn places(bits: &mut Bits<'_>, own: &mut [Gains], first: Option<&All>) -> Option<()> {
    let way = bits.read(2);
    let (size, base) = if way == 3 && first.is_none() {
        (small(bits, 2).wrapping_add(1), small(bits, 5))
    } else {
        (0, 0)
    };
    let mut before: Option<Gains> = None;
    for (own, number) in own.iter_mut().zip(0usize..BANDS) {
        let first = first.and_then(|own| own.get(number));
        match (way, first, before) {
            (1, None, _) => place_steps(bits, own)?,
            (1, Some(first), _) => by_first(bits, own, first)?,
            (2, Some(first), _) if own.count > 0 => {
                if own.count > first.count || bits.flag() {
                    place_steps(bits, own)?;
                } else {
                    for (to, first) in own.all_mut().zip(first.all()) {
                        to.place = first.place;
                    }
                }
            }
            (2, None, Some(before)) => by_band(bits, own, &before)?,
            (3, None, _) => {
                for (to, number) in own.all_mut().zip(0u8..8) {
                    to.place = base.wrapping_add(number).wrapping_add(small(bits, size));
                }
            }
            _ => {
                // (Plain, but for those that the first channel has, in the way that says so.)
                let first = first.filter(|_| way == 3);
                let mut last = None;
                for (to, number) in own.all_mut().zip(0usize..POINTS) {
                    to.place = match first.and_then(|own| own.get(number)) {
                        Some(first) => first.place,
                        None => plain_place(bits, last),
                    };
                    last = Some(to.place);
                }
            }
        }
        before = Some(*own);
    }
    Some(())
}

/// Places as steps from those of the band before, and where that has none from the point before.
fn by_band(bits: &mut Bits<'_>, own: &mut Gains, before: &Gains) -> Option<()> {
    let ups = ups(own);
    let mut last = None;
    for ((to, is_up), number) in own.all_mut().zip(ups).zip(0usize..POINTS) {
        let than = before.get(number).map(|own| own.place);
        let steps = match (is_up, than) {
            (false, _) if last.is_none() => 6,
            (false, Some(_)) => 6,
            (false, None) => 7,
            (true, Some(_)) => 8,
            (true, None) => 9,
        };
        let step = code(bits, steps)?;
        to.place = match (than, last) {
            (Some(than), _) => than.wrapping_add(step) & PLACE,
            (None, None) => step,
            (None, Some(last)) => step.wrapping_add(last),
        };
        last = Some(to.place);
    }
    Some(())
}

/// Places as steps from those of the first channel.
fn by_first(bits: &mut Bits<'_>, own: &mut Gains, first: &Gains) -> Option<()> {
    let ups = ups(own);
    let mut last = None;
    for ((to, is_up), number) in own.all_mut().zip(ups).zip(0usize..POINTS) {
        let than = first.get(number).map(|own| own.place);
        to.place = match (than, last, is_up) {
            (_, None, _) | (Some(_), _, false) => {
                than.unwrap_or(0).wrapping_add(code(bits, 10)?) & PLACE
            }
            (Some(than), ..) if !bits.flag() => than,
            (Some(_), ..) => plain_place(bits, last),
            (None, Some(last), _) => last.wrapping_add(code(bits, if is_up { 9 } else { 7 })?),
        };
        last = Some(to.place);
    }
    Some(())
}

/// Makes a band as loud as its points say: each level up to its place, and then in four samples to the next one's. After the last it is as it is.
pub(super) fn follow(gains: &Gains, to: &mut [f32]) {
    let nexts = gains.all().skip(1).map(|own| own.level).chain([EVEN]);
    let mut at = 0usize;
    for (point, next) in gains.all().zip(nexts) {
        let place = usize::from(point.place).wrapping_mul(4);
        let by = loud(point.level);
        for to in to.iter_mut().skip(at).take(place.saturating_sub(at)) {
            *to *= by;
        }
        for (to, quarter) in to.iter_mut().skip(place).zip(0u8..4) {
            *to *= between(point.level, next, quarter);
        }
        at = place.wrapping_add(4);
    }
}

/// How loud a level is.
pub(super) fn loud(level: u8) -> f32 {
    between(level, EVEN, 0)
}

/// How loud it is on the way from one level to the next, in quarters: each is half as loud as the one below.
fn between(level: u8, next: u8, quarter: u8) -> f32 {
    let (from, to) = (f32::from(level), f32::from(next));
    (f32::from(EVEN) - from - (to - from) * f32::from(quarter) / 4.0).exp2()
}
