//! The curves that say how loud each part of what is heard is (6 and 7, `floor`).

use crate::bits::{Bits, length};
use crate::book::Book;
use crate::numbers::LOUD;
use crate::{Error, grow};
use std::f64::consts::PI;

/// Points of a curve at the most (7.2.2).
const POINTS: usize = 65;
/// Numbers of a curve of the older kind at the most.
const ORDER: usize = 255;
/// Decibels to the natural logarithm: `ln(10) / 20` (6.2.3).
const DECIBEL: f64 = 0.115_129_25;

/// What a packet says of a channel's curve.
#[derive(Clone, Debug)]
pub(crate) struct Told {
    /// Of the newer kind: how high each point is, if the line goes through it.
    points: [Option<i32>; POINTS],
    /// Of the older kind.
    loud: u32,
    numbers: [f32; ORDER],
}

impl Told {
    pub(crate) fn new() -> Self {
        Self { points: [None; POINTS], loud: 0, numbers: [0.0; ORDER] }
    }
}

#[derive(Clone, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "there are 64 at the most, and nearly all are the large one"
)]
pub(crate) enum Curve {
    Smooth(Smooth),
    Lines(Lines),
}

/// The older kind (6, `floor 0`).
#[derive(Clone, Debug)]
pub(crate) struct Smooth {
    order: usize,
    /// How many bits say how loud it is, and what is taken from that.
    bits: u32,
    less: f64,
    books: Vec<u8>,
    /// For blocks of both sizes, twice the cosine of where each line is, on a scale as ears have it.
    places: [Vec<f32>; 2],
}

/// Some points that are read together (`partition class`).
#[derive(Clone, Copy, Debug, Default)]
struct Class {
    count: usize,
    /// How many bits say with which book a point is read, and the book that says it for all of them.
    bits: u32,
    main: usize,
    books: [Option<u8>; 8],
}

/// A point: where it is, and which of those before it are next to it.
#[derive(Clone, Copy, Debug, Default)]
struct Point {
    x: i32,
    low: usize,
    high: usize,
}

/// The newer kind (7, `floor 1`), which all have but the very first files.
#[derive(Clone, Debug)]
pub(crate) struct Lines {
    classes: [Class; 16],
    parts: [u8; 31],
    count: usize,
    /// How much a step is.
    by: i32,
    points: [Point; POINTS],
    /// Which point is how far to the right.
    sorted: [u8; POINTS],
    all: usize,
}

/// Where a frequency is on a scale as ears have it (`bark`).
fn bark(own: f64) -> f64 {
    13.1 * (0.000_74 * own).atan() + 2.24 * (0.000_000_018_5 * own * own).atan() + 0.0001 * own
}

fn real(own: usize) -> f64 {
    u32::try_from(own).map_or(0.0, f64::from)
}

#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
fn single(own: f64) -> f32 {
    own as f32
}

impl Smooth {
    fn read(bits: &mut Bits<'_>, books: &[Book], sizes: [usize; 2]) -> Result<Self, Error> {
        let order = bits.place(8);
        let (rate, steps) = (f64::from(bits.get(16)), f64::from(bits.get(16)));
        let (loud, less) = (bits.get(6), f64::from(bits.get(8)));
        let count = bits.place(4).wrapping_add(1);
        let mut own =
            Self { order, bits: loud, less, books: Vec::new(), places: [Vec::new(), Vec::new()] };
        grow(&mut own.books, count, 0)?;
        for to in &mut own.books {
            *to = u8::try_from(bits.get(8)).unwrap_or(0);
            if !books.get(usize::from(*to)).is_some_and(Book::has_values) {
                return Err(Error::Unknown);
            }
        }
        if order == 0 || rate < 1.0 || steps < 1.0 || bits.is_over() {
            return Err(Error::Unknown);
        }
        for (to, size) in own.places.iter_mut().zip(sizes) {
            grow(to, size, 0.0)?;
            for (to, at) in to.iter_mut().zip(0..usize::MAX) {
                let part = bark(rate * real(at) / (2.0 * real(size))) / bark(0.5 * rate);
                let step = (part * steps).floor().min(steps - 1.0);
                // (Rounded as `libvorbis` does it, which is what all files were made to be heard with: next to where the curve is highest,
                // little is left of the 32 bits.)
                let place = single(PI / steps) * single(step);
                *to = single(2.0 * f64::from(place).cos());
            }
        }
        Ok(own)
    }

    fn told(&self, bits: &mut Bits<'_>, books: &[Book], to: &mut Told) -> Option<()> {
        // (More than 32 bits no program writes, and none can be read.)
        to.loud = if self.bits > 32 { 0 } else { bits.get(self.bits) };
        if to.loud == 0 || bits.is_over() {
            return None;
        }
        let book = self.books.get(bits.place(length(self.books.len())))?;
        let book = books.get(usize::from(*book))?;
        let mut last = 0.0;
        for to in to.numbers.get_mut(..self.order)?.chunks_mut(book.wide.max(1)) {
            let mut now = last;
            for (to, own) in to.iter_mut().zip(book.some(bits)?) {
                now = own + last;
                *to = now;
            }
            last = now;
        }
        Some(())
    }

    fn draw(&self, told: &Told, is_long: bool, lines: &mut [f32]) {
        let mut twice = [0.0f32; ORDER];
        for (to, own) in twice.iter_mut().zip(&told.numbers) {
            *to = single(2.0 * f64::from(*own).cos());
        }
        let numbers = twice.get(..self.order).unwrap_or_default();
        let most = if self.bits > 32 { 0.0 } else { 2f64.powi(self.bits.cast_signed()) - 1.0 };
        let loud = single(f64::from(told.loud) * self.less / most);
        let [short, long] = &self.places;
        let (mut last, mut by) = (f32::NAN, 0.0);
        for (line, place) in lines.iter_mut().zip(if is_long { long } else { short }) {
            if last.to_bits() != place.to_bits() {
                last = *place;
                // (Halved, as the numbers and the place are twice what they are.)
                let (mut p, mut q) = (0.5f32, 0.5f32);
                let pairs = numbers.as_chunks::<2>();
                for [even, odd] in pairs.0 {
                    q *= even - place;
                    p *= odd - place;
                }
                let sum = if let [even] = pairs.1 {
                    q *= even - place;
                    // (`1 - cos^2`, where the place is `2 * cos`.)
                    p * p * (4.0 - place * place) + q * q
                } else {
                    p * p * (2.0 - place) + q * q * (2.0 + place)
                };
                by = single((DECIBEL * (f64::from(loud / sum.sqrt()) - self.less)).exp());
            }
            *line *= by;
        }
    }
}

/// What is kept of how high a point is: 15 bits.
///
/// The specification has none that go beyond the range, but a file can. `libvorbis` keeps so much of them, even of those below 0, foretells the
/// next points from that, and takes as the highest what is too high only when it draws.
const MOST: i32 = 0x7fff;

impl Lines {
    fn read(bits: &mut Bits<'_>, books: &[Book]) -> Result<Self, Error> {
        let is_book = |own: usize| own < books.len();
        let mut own = Self {
            classes: [Class::default(); 16],
            parts: [0; 31],
            count: bits.place(5),
            by: 0,
            points: [Point::default(); POINTS],
            sorted: [0; POINTS],
            all: 2,
        };
        let parts = own.parts.get_mut(..own.count).unwrap_or_default();
        let mut classes = 0;
        for to in &mut *parts {
            *to = u8::try_from(bits.get(4)).unwrap_or(0);
            classes = classes.max(usize::from(*to).wrapping_add(1));
        }
        for class in own.classes.iter_mut().take(classes) {
            (class.count, class.bits) = (bits.place(3).wrapping_add(1), bits.get(2));
            class.main = if class.bits > 0 { bits.place(8) } else { 0 };
            let mut is_known = is_book(class.main);
            for to in class.books.iter_mut().take(1usize.wrapping_shl(class.bits)) {
                *to = u8::try_from(bits.get(8)).unwrap_or(0).checked_sub(1);
                is_known &= to.is_none_or(|own| is_book(own.into()));
            }
            if !is_known {
                return Err(Error::Unknown);
            }
        }
        own.by = bits.get(2).wrapping_add(1).cast_signed();
        let long = bits.get(4);
        own.points[1].x = 1i32.wrapping_shl(long);
        for part in &*parts {
            let count = own.classes.get(usize::from(*part)).map_or(0, |own| own.count);
            for _ in 0..count {
                let to = own.points.get_mut(own.all).ok_or(Error::Unknown)?;
                to.x = bits.get(long).cast_signed();
                own.all = own.all.wrapping_add(1);
            }
        }
        if bits.is_over() || !own.set() {
            return Err(Error::Unknown);
        }
        Ok(own)
    }

    /// Finds which points are next to each other. Two at the same place cannot be.
    fn set(&mut self) -> bool {
        let points = self.points.get_mut(..self.all).unwrap_or_default();
        for at in 2..points.len() {
            let (before, rest) = points.split_at_mut_checked(at).unwrap_or_default();
            let Some(own) = rest.first_mut() else { continue };
            let (mut low, mut high) = (-1, i32::MAX);
            for (other, place) in before.iter().zip(0..usize::MAX) {
                if other.x < own.x && other.x > low {
                    (low, own.low) = (other.x, place);
                }
                if other.x > own.x && other.x < high {
                    (high, own.high) = (other.x, place);
                }
            }
            // (One that is beyond the last has none on one side.)
            if before.iter().any(|other| other.x == own.x) || high == i32::MAX {
                return false;
            }
        }
        let sorted = self.sorted.get_mut(..self.all).unwrap_or_default();
        for (to, at) in sorted.iter_mut().zip(0..u8::MAX) {
            *to = at;
        }
        let points = &self.points;
        sorted.sort_unstable_by_key(|own| points.get(usize::from(*own)).map_or(0, |own| own.x));
        true
    }

    /// How many steps there are.
    fn range(&self) -> i32 {
        match self.by {
            1 => 256,
            2 => 128,
            3 => 86,
            _ => 64,
        }
    }

    fn told(&self, bits: &mut Bits<'_>, books: &[Book], to: &mut Told) -> Option<()> {
        if !bits.flag() {
            return None;
        }
        let range = self.range();
        let long = length(usize::try_from(range).unwrap_or(0).wrapping_sub(1));
        let mut read = [0i32; POINTS];
        for to in read.iter_mut().take(2) {
            *to = bits.get(long).cast_signed();
        }
        let mut rest = read.iter_mut().skip(2);
        for part in self.parts.iter().take(self.count) {
            let class = self.classes.get(usize::from(*part))?;
            let mut which = if class.bits > 0 { books.get(class.main)?.code(bits)? } else { 0 };
            for to in rest.by_ref().take(class.count) {
                let low = 1usize.wrapping_shl(class.bits).wrapping_sub(1);
                if let Some(book) = class.books.get(which & low).copied().flatten() {
                    *to = i32::try_from(books.get(usize::from(book))?.code(bits)?).unwrap_or(0);
                }
                which = which.wrapping_shr(class.bits);
            }
        }
        if bits.is_over() {
            return None;
        }
        self.points(&read, range, &mut to.points);
        Some(())
    }

    /// How high each point is, of how much it is off the line that those before it make (7.2.4, step 1).
    fn points(&self, read: &[i32; POINTS], range: i32, to: &mut [Option<i32>; POINTS]) {
        *to = [None; POINTS];
        let mut high = [0i32; POINTS];
        for (at, ((point, read), _)) in
            (0..POINTS).zip(self.points.iter().zip(read).zip(0..self.all))
        {
            if at < 2 {
                if let (Some(high), Some(to)) = (high.get_mut(at), to.get_mut(at)) {
                    (*high, *to) = (*read, Some(*read));
                }
                continue;
            }
            let end = |own: usize| {
                let x = self.points.get(own).map_or(0, |own| own.x);
                (x, high.get(own).copied().unwrap_or(0))
            };
            let guess = between(end(point.low), end(point.high), point.x);
            let (over, under) = (range.wrapping_sub(guess), guess);
            let room = over.min(under).wrapping_mul(2);
            let read = *read;
            let own = if read >= room {
                if over > under {
                    read.wrapping_sub(under).wrapping_add(guess)
                } else {
                    guess.wrapping_sub(read).wrapping_add(over).wrapping_sub(1)
                }
            } else if read & 1 == 1 {
                guess.wrapping_sub(read.wrapping_add(1) >> 1)
            } else {
                guess.wrapping_add(read >> 1)
            };
            let own = own & MOST;
            let own = if read == 0 { guess } else { own };
            if let Some(high) = high.get_mut(at) {
                *high = own;
            }
            if read != 0 {
                for at in [point.low, point.high, at] {
                    if let Some(to) = to.get_mut(at) {
                        *to = high.get(at).copied();
                    }
                }
            }
        }
    }

    /// Makes each line as loud as the curve is there (7.2.4, step 2).
    fn draw(&self, told: &Told, lines: &mut [f32]) {
        let mut rest = lines;
        let (mut x, mut y) = (0, 0);
        for at in self.sorted.iter().take(self.all) {
            let at = usize::from(*at);
            let own = told.points.get(at).copied().flatten().zip(self.points.get(at));
            let Some((high, point)) = own else { continue };
            let high = high.wrapping_mul(self.by).clamp(0, 255);
            let wide = point.x.wrapping_sub(x);
            if wide > 0 {
                let count = usize::try_from(wide).unwrap_or(0).min(rest.len());
                let (these, after) = rest.split_at_mut_checked(count).unwrap_or_default();
                line(these, y, high, wide);
                rest = after;
            }
            (x, y) = (point.x, high);
        }
        line(rest, y, y, 1);
    }
}

/// How high the line between two points is at a place (`render_point`).
fn between(low: (i32, i32), high: (i32, i32), x: i32) -> i32 {
    let (rise, wide) = (high.1.wrapping_sub(low.1), high.0.wrapping_sub(low.0));
    let far = rise.wrapping_abs().wrapping_mul(x.wrapping_sub(low.0));
    let off = far.checked_div(wide).unwrap_or(0);
    low.1.wrapping_add(if rise < 0 { off.wrapping_neg() } else { off })
}

/// Makes lines as loud as a straight curve is there, from one height to another that it would have after `wide` lines (`render_line`).
fn line(lines: &mut [f32], from: i32, to: i32, wide: i32) {
    let loud = |own: i32| {
        let own = LOUD.get(usize::try_from(own).unwrap_or(0)).copied();
        own.unwrap_or(1.0)
    };
    if from == to {
        let by = loud(from);
        for own in lines {
            *own *= by;
        }
        return;
    }
    let rise = to.wrapping_sub(from);
    let base = rise.checked_div(wide).unwrap_or(0);
    let more = rise.wrapping_abs().wrapping_sub(base.wrapping_abs().wrapping_mul(wide));
    let (mut y, mut over) = (from, 0i32);
    for own in lines {
        *own *= loud(y);
        over = over.wrapping_add(more);
        y = y.wrapping_add(base);
        if over >= wide {
            over = over.wrapping_sub(wide);
            y = y.wrapping_add(rise.signum());
        }
    }
}

impl Curve {
    /// `sizes`: how many lines blocks have.
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        books: &[Book],
        sizes: [usize; 2],
    ) -> Result<Self, Error> {
        match bits.get(16) {
            0 => Smooth::read(bits, books, sizes).map(Self::Smooth),
            1 => Lines::read(bits, books).map(Self::Lines),
            _ => Err(Error::Unknown),
        }
    }

    /// Reads what a packet says of a channel; `None` if that is silent.
    pub(crate) fn told(&self, bits: &mut Bits<'_>, books: &[Book], to: &mut Told) -> Option<()> {
        match self {
            Self::Smooth(own) => own.told(bits, books, to),
            Self::Lines(own) => own.told(bits, books, to),
        }
    }

    /// Makes each line as loud as the curve is there.
    pub(crate) fn draw(&self, told: &Told, is_long: bool, lines: &mut [f32]) {
        match self {
            Self::Smooth(own) => own.draw(told, is_long, lines),
            Self::Lines(own) => own.draw(told, lines),
        }
    }
}
