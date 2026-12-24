//! What a step of each frequency is worth: 17 tables, each made from a few numbers (Annex I.2.4).
#![expect(clippy::many_single_char_names, reason = "places in a small square, or X, Y and B")]

use crate::bits::Bits;
use crate::modular::{Channel, Image, Tree};
use crate::num::{at, real, real_size};
use crate::{Error, many, push, tables};
use std::f32::consts::SQRT_2;

/// Tables of steps the format has: one for each kind of transform, those turned over sharing one.
const COUNT: usize = 17;
/// Rows and columns of each table, in eights; there are never more rows than columns.
const SIZES: [(usize, usize); COUNT] = [
    (1, 1),
    (1, 1),
    (1, 1),
    (1, 1),
    (2, 2),
    (4, 4),
    (1, 2),
    (1, 4),
    (2, 4),
    (1, 1),
    (1, 1),
    (8, 8),
    (4, 8),
    (16, 16),
    (8, 16),
    (32, 32),
    (16, 32),
];
/// Work for a number of a table.
const TABLE_WORK: u64 = 40;
/// No weight is less than this, nor more than one divided by it.
const LEAST: f32 = 1e-8;
const SMALL: Error = Error::Corrupt("a step too small");

/// Weights at some distances from the lowest frequency: the first, and by how much each next is more or less.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bands {
    pub(crate) count: usize,
    pub(crate) each: [f32; 17],
}

impl Bands {
    pub(crate) const fn of<const N: usize>(all: [f32; N]) -> Self {
        let mut each = [0.0; 17];
        let (mut to, mut from): (&mut [f32], &[f32]) = (&mut each, &all);
        while let (Some((slot, next)), Some((v, rest))) = (to.split_first_mut(), from.split_first())
        {
            *slot = *v;
            (to, from) = (next, rest);
        }
        Self { count: N, each }
    }

    /// Of `count` of them, 16 at most.
    fn read(bits: &mut Bits<'_>, count: usize) -> Result<Self, Error> {
        let mut own = Self { count, each: [0.0; 17] };
        bits.halves(own.each.get_mut(..count).unwrap_or_default())?;
        let [first, ..] = &mut own.each;
        if *first < LEAST {
            return Err(SMALL);
        }
        *first *= 64.0;
        Ok(own)
    }

    /// The weights themselves.
    fn grown(mut self) -> Result<Self, Error> {
        let mut before = None;
        for v in self.each.iter_mut().take(self.count) {
            let own = *v;
            *v = match before {
                None => own,
                Some(before) if own > 0.0 => before * (1.0 + own),
                Some(before) => before / (1.0 - own),
            };
            if *v < LEAST || v.is_nan() {
                return Err(SMALL);
            }
            before = Some(*v);
        }
        Ok(self)
    }

    /// Of weights: what there is at a place among them.
    fn between(&self, place: f32) -> f32 {
        let own = self.each.get(..self.count).unwrap_or_default();
        // (The last pair goes on for ever, and so does the first the other way.)
        let mut pair = None;
        for next in (0u8..u8::MAX).zip(own.windows(2)) {
            if pair.is_some() && f32::from(next.0) > place {
                break;
            }
            pair = Some(next);
        }
        match pair {
            Some((i, [a, b])) => a * (b / a).powf(place - f32::from(i)),
            _ => at(own, 0usize),
        }
    }

    /// Weights by how far a frequency is from the lowest.
    fn table(self, rows: usize, cols: usize) -> Result<Vec<f32>, Error> {
        let own = self.grown()?;
        let steps = real_size(own.count.saturating_sub(1)) / (SQRT_2 + 1e-6);
        let part = |all: usize| steps / real_size(all.saturating_sub(1));
        let (across, down) = (part(cols), part(rows));
        let mut all = many(rows.saturating_mul(cols), 0.0)?;
        for (y, row) in (0..rows).zip(all.chunks_exact_mut(cols.max(1))) {
            for (x, slot) in (0..cols).zip(row) {
                let (x, y) = (real_size(x) * across, real_size(y) * down);
                *slot = own.between((x * x + y * y).sqrt());
            }
        }
        Ok(all)
    }
}

/// What a table is made of, for X, Y and B.
#[derive(Debug)]
#[expect(clippy::large_enum_variant, reason = "there are 17 of them")]
pub(crate) enum Recipe {
    Distance([Bands; 3]),
    Same([[f32; 3]; 3]),
    Halves([[f32; 6]; 3]),
    Fours([Bands; 3], [[f32; 2]; 3]),
    Flat([Bands; 3], [[f32; 1]; 3]),
    Corner([Bands; 3], [Bands; 3], [[f32; 9]; 3]),
    /// Every number, and what they are times.
    All(f32, [Vec<i32>; 3]),
}

/// Numbers for each colour, none of them near 0.
fn some<const N: usize>(bits: &mut Bits<'_>, times: f32) -> Result<[[f32; N]; 3], Error> {
    let mut all = [[0.0; N]; 3];
    for v in all.iter_mut().flatten() {
        *v = bits.half()?;
        if v.abs() < LEAST {
            return Err(SMALL);
        }
        *v *= times;
    }
    Ok(all)
}

fn bands(bits: &mut Bits<'_>) -> Result<[Bands; 3], Error> {
    let count = crate::num::size(bits.read(4)?).wrapping_add(1);
    Ok([Bands::read(bits, count)?, Bands::read(bits, count)?, Bands::read(bits, count)?])
}

impl Recipe {
    fn read(
        bits: &mut Bits<'_>,
        which: usize,
        tree: Option<&Tree>,
        stream: usize,
    ) -> Result<Self, Error> {
        let (rows, cols) = at(&SIZES, which);
        let mode = bits.read(3)?;
        if (1..=5).contains(&mode) && (rows, cols) != (1, 1) {
            return Err(Error::Corrupt("steps for a block of another size"));
        }
        Ok(match mode {
            0 => tables::steps(which),
            1 => Self::Same(some(bits, 64.0)?),
            2 => Self::Halves(some(bits, 64.0)?),
            3 => {
                let by = some(bits, 1.0)?;
                Self::Fours(bands(bits)?, by)
            }
            4 => {
                let by = some(bits, 1.0)?;
                Self::Flat(bands(bits)?, by)
            }
            5 => {
                let mut all = [[0.0; 9]; 3];
                for own in &mut all {
                    bits.halves(own)?;
                    own.iter_mut().take(6).for_each(|v| *v *= 64.0);
                }
                let eight = bands(bits)?;
                Self::Corner(eight, bands(bits)?, all)
            }
            6 => Self::Distance(bands(bits)?),
            _ => {
                let step = bits.half()?;
                if step < LEAST {
                    return Err(SMALL);
                }
                let (w, h) = (cols.saturating_mul(8), rows.saturating_mul(8));
                let mut channels = Vec::new();
                for _ in 0..3 {
                    push(&mut channels, Channel::new(w, h, (0, 0)))?;
                }
                let mut image = Image::new(channels, 8);
                image.read(bits, tree, stream, usize::MAX)?;
                image.undo(&mut bits.work)?;
                let mut own = image.channels.into_iter().map(|c| c.data);
                let all = std::array::from_fn(|_| own.next().unwrap_or_default());
                let is_whole =
                    |c: &Vec<i32>| c.len() == w.saturating_mul(h) && c.iter().all(|v| *v > 0);
                if !all.iter().all(is_whole) {
                    return Err(SMALL);
                }
                Self::All(step, all)
            }
        })
    }

    /// Weights for colour `c`, for a block of so many rows and columns.
    fn weights(&self, rows: usize, cols: usize, c: usize) -> Result<Vec<f32>, Error> {
        /// What is said of a file where a table is asked for a fourth colour.
        const NONE: Error = Error::Corrupt("a colour there is none of");
        fn own<T>(all: &[T; 3], c: usize) -> Result<&T, Error> {
            all.get(c).ok_or(NONE)
        }
        let square = |of: &dyn Fn(usize, usize) -> f32| {
            let mut all = many(64, 0.0)?;
            for (i, slot) in (0usize..usize::MAX).zip(&mut all) {
                *slot = of(i % 8, i / 8);
            }
            Ok::<_, Error>(all)
        };
        let place = |x: usize, y: usize, cols: usize| y.wrapping_mul(cols).wrapping_add(x);
        match self {
            Self::All(step, all) => {
                let all = own(all, c)?;
                let mut out = many(all.len(), 0.0)?;
                out.iter_mut().zip(all).for_each(|(slot, v)| *slot = 1.0 / (step * real(*v)));
                Ok(out)
            }
            Self::Distance(bands) => own(bands, c)?.table(rows, cols),
            Self::Same(all) => {
                let [most, next, last] = *own(all, c)?;
                square(&|x, y| match (x, y) {
                    (0, 1) | (1, 0) => next,
                    (1, 1) => last,
                    _ => most,
                })
            }
            Self::Halves(all) => {
                let [a, b, c, d, e, f] = *own(all, c)?;
                square(&|x, y| match (x.max(y), x.min(y)) {
                    (0, _) => 1.0,
                    (1, 0) => a,
                    (1, _) => b,
                    (2 | 3, 0 | 1) => c,
                    (2 | 3, _) => d,
                    (_, 0..=3) => e,
                    _ => f,
                })
            }
            Self::Fours(bands, by) => {
                let table = own(bands, c)?.table(4, 4)?;
                let [next, last] = *own(by, c)?;
                square(&|x, y| {
                    let v = at(&table, place(x / 2, y / 2, 4));
                    match (x, y) {
                        (0, 1) | (1, 0) => v / next,
                        (1, 1) => v / last,
                        _ => v,
                    }
                })
            }
            Self::Flat(bands, by) => {
                let table = own(bands, c)?.table(4, 8)?;
                let [by] = *own(by, c)?;
                square(&|x, y| {
                    let v = at(&table, place(x, y / 2, 8));
                    if (x, y) == (0, 1) { v / by } else { v }
                })
            }
            Self::Corner(eight, four, all) => {
                let eight = own(eight, c)?.table(4, 8)?;
                let four = own(four, c)?.table(4, 4)?;
                let [down, across, a, b, both, first, rest @ ..] = *own(all, c)?;
                let [second, third, fourth] = rest;
                let high = Bands::of([first, second, third, fourth]).grown()?;
                let (least, most) = (tables::CORNER_LEAST, tables::CORNER_MOST);
                square(&|x, y| match (x, y) {
                    (0, 0) => 1.0,
                    (0, 1) => down,
                    (1, 0) => across,
                    (0, 2) => a,
                    (2, 0) => b,
                    (2, 2) => both,
                    _ if y % 2 == 1 => at(&eight, place(x, y / 2, 8)),
                    _ if x % 2 == 1 => at(&four, place(x / 2, y / 2, 4)),
                    _ => {
                        let how = at(&tables::CORNER_HIGH, place(x / 2, y / 2, 4));
                        high.between((how - least) * 3.0 / (most - least + 1e-6))
                    }
                })
            }
        }
    }
}

type Steps = [Vec<f32>; 3];

/// Tables made as they are needed.
#[derive(Debug)]
pub(crate) struct Tables {
    recipes: Vec<Recipe>,
    made: [Option<Steps>; COUNT],
}

impl Tables {
    /// `stream` is the number of the first table's stream.
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        tree: Option<&Tree>,
        stream: usize,
    ) -> Result<Self, Error> {
        let usual = bits.flag()?;
        let mut recipes = Vec::new();
        for which in 0..COUNT {
            push(
                &mut recipes,
                if usual {
                    tables::steps(which)
                } else {
                    Recipe::read(bits, which, tree, stream.wrapping_add(which))?
                },
            )?;
        }
        Ok(Self { recipes, made: std::array::from_fn(|_| None) })
    }

    /// Makes a table, unless it is there.
    pub(crate) fn prepare(&mut self, bits: &mut Bits<'_>, which: usize) -> Result<(), Error> {
        let (Some(slot), Some(recipe)) = (self.made.get_mut(which), self.recipes.get(which)) else {
            return Ok(());
        };
        if slot.is_some() {
            return Ok(());
        }
        let (rows, cols) = at(&SIZES, which);
        let (rows, cols) = (rows.saturating_mul(8), cols.saturating_mul(8));
        let count = crate::num::long(rows.saturating_mul(cols));
        bits.work.spend(count.saturating_mul(3).saturating_mul(TABLE_WORK))?;
        let mut all = Steps::default();
        for (c, to) in (0usize..usize::MAX).zip(&mut all) {
            *to = recipe.weights(rows, cols, c)?;
            for v in to {
                if !(LEAST..1.0 / LEAST).contains(v) {
                    return Err(SMALL);
                }
                *v = 1.0 / *v;
            }
        }
        *slot = Some(all);
        Ok(())
    }

    pub(crate) fn of(&self, which: usize) -> Option<&Steps> {
        self.made.get(which)?.as_ref()
    }
}
