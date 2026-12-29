//! A frame's samples as others see them: they are written a row of squares at a time, and whoever needs lines that are not there yet waits for
//! them. So a frame can be made of another that is still being made.

use crate::frame::{Sample, Shape};
use crate::make::{ABOVE, SQUARE};
use crate::{Error, many, size};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Lines of all three planes.
pub(crate) type Three<T> = [Vec<T>; 3];

/// Lines that are written all at once.
#[derive(Debug)]
struct Band<T> {
    /// Memory for them, until they are.
    room: Mutex<Three<T>>,
    made: OnceLock<Three<T>>,
}

/// The lines of a frame. A band has all those that no row after it changes: so it begins [`ABOVE`] lines before its row of squares, but for the first,
/// and the last goes on to the end.
#[derive(Debug)]
pub(crate) struct Bands<T> {
    all: Vec<Band<T>>,
    /// How many samples a line of each plane has, and how many lines there are.
    planes: [(usize, usize); 3],
    /// How many lines a row of squares has, as a power of two.
    high: [u32; 3],
}

impl<T: Sample> Bands<T> {
    /// Those of a frame that is still to be made: in the memory of another that is like it, if there is one.
    pub(crate) fn new(shape: &Shape, gone: Option<Self>) -> Result<Self, Error> {
        let planes = [0, 1, 2].map(|plane| shape.plane(plane));
        let log2 = SQUARE.trailing_zeros();
        let high = [0, 1, 2].map(|plane| log2.wrapping_sub(shape.format.shifts(plane).1));
        let count = size(shape.squares().1);
        let gone = gone.filter(|own| (own.planes, own.high) == (planes, high));
        if let Some(mut own) = gone
            && own.is_cleared()
        {
            return Ok(own);
        }
        let mut own = Self { all: Vec::new(), planes, high };
        own.all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for band in 0..count {
            let one = |plane: usize| {
                many(own.long(plane, band, count).ok_or(Error::OutOfMemory)?, T::default())
            };
            let room = Mutex::new([one(0)?, one(1)?, one(2)?]);
            own.all.push(Band { room, made: OnceLock::new() });
        }
        Ok(own)
    }

    /// All bands can be written again: not if of one that went wrong some memory is gone.
    fn is_cleared(&mut self) -> bool {
        let count = self.all.len();
        let mut all = std::mem::take(&mut self.all);
        let mut fits = true;
        for (number, band) in (0..count).zip(&mut all) {
            let room = band.room.get_mut().unwrap_or_else(PoisonError::into_inner);
            if let Some(lines) = band.made.take() {
                *room = lines;
            }
            let long = [0, 1, 2].map(|plane| self.long(plane, number, count));
            fits &= room.each_ref().map(|own| Some(own.len())) == long;
        }
        self.all = all;
        fits
    }

    /// How many samples a band has of a plane.
    fn long(&self, plane: usize, band: usize, count: usize) -> Option<usize> {
        let (from, to) = self.between(plane, band, count);
        self.plane(plane).0.checked_mul(to.saturating_sub(from))
    }

    /// The first line of a band, of so many, and that after its last.
    fn between(&self, plane: usize, band: usize, count: usize) -> (usize, usize) {
        let lines = self.planes.get(plane).map_or(0, |own| own.1);
        let log2 = self.high.get(plane).copied().unwrap_or(0);
        let from = |band: usize| band.wrapping_shl(log2).saturating_sub(ABOVE).min(lines);
        let next = band.wrapping_add(1);
        (from(band), if next == count { lines } else { from(next) })
    }

    /// Memory for a band, for whoever writes it.
    pub(crate) fn room(&self, band: usize) -> Three<T> {
        let Some(own) = self.all.get(band) else { return Three::default() };
        std::mem::take(&mut *own.room.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// A band is written: now others can see it. (Each is written once: another time changes nothing.)
    pub(crate) fn put(&self, band: usize, lines: Three<T>) {
        if let Some(own) = self.all.get(band) {
            let _it_is_there = own.made.set(lines);
        }
    }

    /// Writes all bands, with one plane.
    #[cfg(test)]
    pub(crate) fn fill(&self, plane: usize, samples: &[T]) {
        let mut rest = samples;
        for band in 0..self.all.len() {
            let mut lines = self.room(band);
            if let Some(to) = lines.get_mut(plane)
                && let Some((own, others)) = rest.split_at_checked(to.len())
            {
                to.copy_from_slice(own);
                rest = others;
            }
            self.put(band, lines);
        }
        assert!(rest.is_empty());
    }

    /// How many samples a line of a plane has, and how many lines there are.
    pub(crate) fn plane(&self, plane: usize) -> (usize, usize) {
        self.planes.get(plane).copied().unwrap_or_default()
    }

    /// Lines of a plane from one on, to the end of its band; this waits for them.
    #[inline]
    pub(crate) fn lines(&self, plane: usize, y: usize) -> &[T] {
        self.rest(plane, y).0
    }

    /// The same, and how many lines these are.
    #[inline]
    pub(crate) fn rest(&self, plane: usize, y: usize) -> (&[T], usize) {
        let (Some(&(wide, high)), Some(&log2)) = (self.planes.get(plane), self.high.get(plane))
        else {
            return (&[], 0);
        };
        let last = self.all.len().saturating_sub(1);
        let band = y.wrapping_add(ABOVE).wrapping_shr(log2).min(last);
        let Some(own) = self.all.get(band) else { return (&[], 0) };
        let first = band.wrapping_shl(log2).saturating_sub(ABOVE);
        let end = if band == last {
            high
        } else {
            band.wrapping_add(1).wrapping_shl(log2).saturating_sub(ABOVE)
        };
        let from = y.wrapping_sub(first).wrapping_mul(wide);
        let lines = own.made.wait().get(plane).and_then(|own| own.get(from..));
        (lines.unwrap_or_default(), end.saturating_sub(y))
    }

    /// All lines of a plane, one after the other: a band at a time.
    pub(crate) fn all(&self, plane: usize) -> impl Iterator<Item = &[T]> {
        self.all.iter().filter_map(move |own| own.made.wait().get(plane).map(Vec::as_slice))
    }
}
