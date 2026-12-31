//! The filters of speech, stored as sixteen lines of a spectrum (ISO/IEC 23003-3, 7.13).

use crate::bits::Bits;
use crate::lattice::{Eight, ones, point};
use crate::speech_numbers::LINES;
use crate::transform::single;
use std::f32::consts::PI;

/// Numbers of a filter, besides the first, which is 1.
pub(crate) const ORDER: usize = 16;
/// How far lines are from each other at least, and from both ends.
const GAP: f32 = 50.0;
/// The end of the spectrum, which half a turn stands for.
const END: f32 = 6400.0;
/// How much farther each number of the lattice moves a line where lines are farther apart: of lines without others to go by, between
/// two, from one of them, and from the last.
const WEIGHTS: [f32; 4] = [60.0, 65.0, 64.0, 63.0];
/// What the weights are parts of.
const WHOLE: f32 = 400.0;

/// Where the lines are.
pub(crate) type Lines = [f32; ORDER];
/// The numbers of a filter after the first.
pub(crate) type Filter = [f32; ORDER];

/// The lines before anything was read: as far apart as they can be.
pub(crate) const EVEN: Lines = [
    375.0, 750.0, 1125.0, 1500.0, 1875.0, 2250.0, 2625.0, 3000.0, 3375.0, 3750.0, 4125.0, 4500.0,
    4875.0, 5250.0, 5625.0, 6000.0,
];

/// How the numbers of the books are stored: which are likely.
#[derive(Clone, Copy)]
enum Books {
    /// The third to the fifth, and those near them.
    Some,
    /// Any.
    Any,
    /// The third to the fifth, and those larger.
    More,
}

/// Reads the lines at the ends of the quarters of a frame, `last` being those before it, and `is_first` if those are stored too.
/// Those within a block of `modes` are not stored.
pub(crate) fn read(
    bits: &mut Bits<'_>,
    last: &Lines,
    is_first: bool,
    modes: [u8; 4],
) -> Option<[Lines; 5]> {
    let mut all = [*last; 5];
    all[4] = fresh(bits)?;
    if is_first {
        all[0] = beside(bits, &all[4])?;
    }
    if modes[0] < 3 {
        all[2] = beside(bits, &all[4])?;
    }
    if modes[0] < 2 {
        all[1] = if !bits.flag() {
            moved(bits, &all[2], 2, Books::More)?
        } else if bits.flag() {
            middle(&all[0], &all[2])
        } else {
            fresh(bits)?
        };
    }
    if modes[2] < 2 {
        let is_near = !bits.flag();
        all[3] = if is_near {
            moved(bits, &middle(&all[2], &all[4]), 1, Books::Any)?
        } else if !bits.flag() {
            fresh(bits)?
        } else {
            let from = if bits.flag() { all[4] } else { all[2] };
            moved(bits, &from, 2, Books::More)?
        };
    }
    Some(all)
}

/// Reads lines that are near those of the end of the frame, or not.
fn beside(bits: &mut Bits<'_>, last: &Lines) -> Option<Lines> {
    if bits.flag() { moved(bits, last, 3, Books::Some) } else { fresh(bits) }
}

fn middle(one: &Lines, two: &Lines) -> Lines {
    let mut own = *one;
    for (to, two) in own.iter_mut().zip(two) {
        *to = f32::midpoint(*to, *two);
    }
    own
}

/// Reads lines without others to go by.
fn fresh(bits: &mut Bits<'_>) -> Option<Lines> {
    let from = LINES.get(bits.count(8))?;
    let mut own = moved(bits, from, 0, Books::Some)?;
    ordered(&mut own);
    Some(own)
}

/// Reads how far lines are from others.
fn moved(bits: &mut Bits<'_>, from: &Lines, weight: usize, books: Books) -> Option<Lines> {
    let [one, two] = numbers(bits, books)?;
    let points: [Eight; 2] = [point(bits, one)?, point(bits, two)?];
    let weight = WEIGHTS.get(weight)? / WHOLE;
    let mut own = *from;
    let after = from.iter().skip(1).chain(std::iter::once(&END));
    let (mut before, mut least) = (0.0, GAP);
    for ((to, after), by) in own.iter_mut().zip(after).zip(points.as_flattened()) {
        let line = *to;
        let by = f32::from(i16::try_from(*by).ok()?);
        *to = (line + weight * ((line - before) * (after - line)).max(0.0).sqrt() * by).max(least);
        before = line;
        least = *to + GAP;
    }
    Some(own)
}

/// Sees to it that lines are before the end and as far from each other as they have to be.
fn ordered(lines: &mut Lines) {
    let mut most = END - GAP;
    for own in lines.iter_mut().rev() {
        *own = own.min(most);
        most = *own - GAP;
    }
}

/// Reads which books two points are of.
fn numbers(bits: &mut Bits<'_>, books: Books) -> Option<[u32; 2]> {
    if matches!(books, Books::Any) {
        let mut one = || ones(bits).map(|own| if own > 0 { own.saturating_add(1) } else { 0 });
        return Some([one()?, one()?]);
    }
    let mut own = [bits.read(2), bits.read(2)].map(|own| own.saturating_add(2));
    for own in own.iter_mut().filter(|own| **own > 4) {
        let more = ones(bits)?;
        let none = if matches!(books, Books::More) { 0 } else { 2 };
        *own = match more {
            _ if more == none => 0,
            0 | 1 if none == 2 => more.saturating_add(5),
            _ => more.saturating_add(4),
        };
    }
    Some(own)
}

/// Where lines are around half a circle: what is between two filters is found there.
pub(crate) fn places(lines: &Lines) -> Lines {
    lines.map(|own| (own * (PI / END)).cos())
}

/// The filter of lines whose places are `part` of the way from some to others.
pub(crate) fn filter(from: &Lines, to: &Lines, part: f32) -> Filter {
    // Two products of eight factors each, of every second place.
    let mut both = [[0.0f64; ORDER + 1]; 2];
    for own in &mut both {
        own[0] = 1.0;
    }
    for (from, to) in from.as_chunks::<2>().0.iter().zip(to.as_chunks::<2>().0) {
        for ((all, from), to) in both.iter_mut().zip(from).zip(to) {
            let by = -2.0 * f64::from(from * (1.0 - part) + to * part);
            let (mut last, mut before) = (0.0, 0.0);
            for own in all {
                let old = *own;
                *own += by * last + before;
                (before, last) = (last, old);
            }
        }
    }
    let [even, odd] = &both;
    let mut own = [0.0; ORDER];
    let pairs = even.array_windows::<2>().zip(odd.array_windows::<2>());
    for (to, ([a, b], [c, d])) in own.iter_mut().zip(pairs) {
        *to = single(0.5 * ((a + b) + (d - c)));
    }
    own
}

/// A filter that does less: each number so much less than the one before.
pub(crate) fn softened(filter: &Filter) -> Filter {
    /// How much less.
    const LESS: f32 = 0.92;
    let mut by = 1.0;
    filter.map(|own| {
        by *= LESS;
        own * by
    })
}

/// What a filter still has to add to the samples that come, from those that were.
#[derive(Clone, Copy)]
pub(crate) struct Echo([f32; ORDER + 1]);

impl Echo {
    pub(crate) const NONE: Self = Self([0.0; ORDER + 1]);

    #[inline]
    fn push(&mut self, filter: &Filter, own: f32) {
        let old = self.0;
        for ((to, next), by) in self.0.iter_mut().zip(&old[1..]).zip(filter) {
            *to = next + by * own;
        }
    }

    /// After some samples: those of the sound that a filter makes, or those that it is taken from.
    pub(crate) fn after(filter: &Filter, samples: impl Iterator<Item = f32>) -> Self {
        let mut own = Self::NONE;
        for sample in samples {
            own.push(filter, sample);
        }
        own
    }

    /// Puts the filter into samples that are without it.
    pub(crate) fn put(&mut self, filter: &Filter, samples: &mut [f32]) {
        for own in samples {
            *own -= self.0[0];
            self.push(filter, *own);
        }
    }

    /// A sample without the filter.
    #[inline]
    pub(crate) fn without(&mut self, filter: &Filter, own: f32) -> f32 {
        let to = own + self.0[0];
        self.push(filter, own);
        to
    }
}
