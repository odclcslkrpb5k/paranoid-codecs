//! A frame's samples as others see them: they are written a region at a time, and whoever needs one that is not there yet waits for it. So a frame can be
//! made of another that is still being made.

use crate::predict::Plane;
use crate::{Error, many};
use std::sync::{Mutex, OnceLock, PoisonError};

/// Rows of all three planes.
pub(crate) type Three = [Vec<u16>; 3];

/// A frame of one region has so many rows in it, as a power of two: more than any frame.
pub(crate) const ALL: u32 = 31;

/// Rows that are written all at once.
#[derive(Debug)]
struct Region {
    /// Memory for them, until they are.
    room: Mutex<Three>,
    made: OnceLock<Three>,
}

impl Region {
    fn new(room: Three) -> Self {
        Self { room: Mutex::new(room), made: OnceLock::new() }
    }
}

/// How the planes of a frame are cut into regions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    /// How many samples a row of each plane has, and how many rows there are.
    pub(crate) wide: [usize; 3],
    pub(crate) high: [usize; 3],
    /// How many rows a region has, as a power of two; and by how many each begins earlier than it would by that.
    pub(crate) each: [u32; 3],
    pub(crate) early: [usize; 3],
}

impl Shape {
    /// The first row of a region of a plane, and that after its last.
    fn rows(&self, plane: usize, region: usize, is_last: bool) -> (usize, usize) {
        let of = |all: &[usize; 3]| all.get(plane).copied().unwrap_or(0);
        let each = self.each.get(plane).copied().unwrap_or(ALL);
        let from = |region: usize| region.wrapping_shl(each).saturating_sub(of(&self.early));
        let high = of(&self.high);
        let end = if is_last { high } else { from(region.wrapping_add(1)).min(high) };
        (from(region).min(high), end)
    }
}

/// The samples of a frame.
#[derive(Debug)]
pub(crate) struct Seen {
    shape: Shape,
    all: Vec<Region>,
}

impl Seen {
    /// So many regions, of which nothing is written yet; in the memory of another frame if that will do.
    pub(crate) fn new(shape: Shape, count: usize, gone: Option<Self>) -> Result<Self, Error> {
        let long = |plane: usize, region: usize| {
            let (first, end) = shape.rows(plane, region, region.wrapping_add(1) == count);
            let wide = shape.wide.get(plane).copied().unwrap_or(0);
            end.saturating_sub(first).saturating_mul(wide)
        };
        if let Some(mut own) = gone.filter(|own| own.shape == shape && own.all.len() == count) {
            let mut fits = true;
            for (number, region) in (0..count).zip(&mut own.all) {
                let room = region.room.get_mut().unwrap_or_else(PoisonError::into_inner);
                if let Some(rows) = region.made.take() {
                    *room = rows;
                }
                // (Of one that went wrong some memory is gone.)
                let all = [0, 1, 2].map(|plane| long(plane, number));
                fits &= room.each_ref().map(Vec::len) == all;
            }
            if fits {
                return Ok(own);
            }
        }
        let mut all = Vec::new();
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for region in 0..count {
            let one = |plane: usize| many(long(plane, region), 0);
            all.push(Region::new([one(0)?, one(1)?, one(2)?]));
        }
        Ok(Self { shape, all })
    }

    /// Of one region, which is written.
    pub(crate) fn whole(planes: [Plane; 3]) -> Result<Self, Error> {
        let wide = planes.each_ref().map(|own| own.stride);
        let high = planes.each_ref().map(|own| own.high);
        let shape = Shape { wide, high, each: [ALL; 3], early: [0; 3] };
        let mut all = Vec::new();
        all.try_reserve_exact(1).map_err(|_e| Error::OutOfMemory)?;
        let own = Region::new([const { Vec::new() }; 3]);
        let _it_is_empty = own.made.set(planes.map(|own| own.samples));
        all.push(own);
        Ok(Self { shape, all })
    }

    pub(crate) fn count(&self) -> usize {
        self.all.len()
    }

    /// Memory for a region, for whoever writes it.
    pub(crate) fn room(&self, region: usize) -> Three {
        let own = self.all.get(region).map(|own| own.room.lock());
        let own = own.map(|own| own.unwrap_or_else(PoisonError::into_inner));
        own.map_or([const { Vec::new() }; 3], |mut own| std::mem::take(&mut *own))
    }

    /// A region is written: now others can see it. (Each is written once: another time changes nothing.)
    pub(crate) fn put(&self, region: usize, rows: Three) {
        if let Some(own) = self.all.get(region) {
            let _it_is_there = own.made.set(rows);
        }
    }

    /// Writes all regions from planes that are whole.
    pub(crate) fn fill(&self, planes: &[Plane; 3]) {
        for region in 0..self.all.len() {
            let mut rows = self.room(region);
            for (number, (to, plane)) in (0..3).zip(rows.iter_mut().zip(planes)) {
                let first = self.shape.rows(number, region, false).0;
                let wide = self.shape.wide.get(number).copied().unwrap_or(0).max(1);
                let from =
                    plane.samples.get(first.wrapping_mul(plane.stride)..).unwrap_or_default();
                for (to, from) in to.chunks_exact_mut(wide).zip(from.chunks(plane.stride.max(1))) {
                    to.iter_mut().zip(from).for_each(|(slot, v)| *slot = *v);
                }
            }
            self.put(region, rows);
        }
    }

    /// A row of a plane, and those after it to the end of its region; this waits for them.
    #[inline]
    pub(crate) fn row(&self, plane: usize, y: usize) -> &[u16] {
        let Shape { wide, each, early, .. } = &self.shape;
        let (Some(&wide), Some(&each), Some(&early)) =
            (wide.get(plane), each.get(plane), early.get(plane))
        else {
            return &[];
        };
        let region = y.wrapping_add(early).wrapping_shr(each);
        let region = region.min(self.all.len().saturating_sub(1));
        let Some(own) = self.all.get(region) else { return &[] };
        let first = region.wrapping_shl(each).saturating_sub(early);
        let from = y.wrapping_sub(first).wrapping_mul(wide);
        own.made.wait().get(plane).and_then(|own| own.get(from..)).unwrap_or_default()
    }

    /// How many samples a row of a plane has.
    pub(crate) fn wide(&self, plane: usize) -> usize {
        self.shape.wide.get(plane).copied().unwrap_or(0)
    }

    /// The first so many columns and rows of a plane, by themselves.
    pub(crate) fn copy(&self, plane: usize, (wide, high): (usize, usize)) -> Result<Plane, Error> {
        let mut samples = many(wide.checked_mul(high).ok_or(Error::OutOfMemory)?, 0)?;
        for (to, y) in samples.chunks_exact_mut(wide.max(1)).zip(0..high) {
            to.iter_mut().zip(self.row(plane, y)).for_each(|(slot, v)| *slot = *v);
        }
        Ok(Plane { samples, stride: wide, before: 0, wide, high })
    }

    /// The planes, if they are whole: of one region.
    pub(crate) fn into_planes(self) -> Option<[Plane; 3]> {
        let Shape { wide, high, .. } = self.shape;
        let mut all = self.all.into_iter();
        let (Some(own), None) = (all.next(), all.next()) else { return None };
        let [a, b, c] = own.made.into_inner()?;
        let one = |samples: Vec<u16>, stride: usize, high: usize| Plane {
            samples,
            stride,
            before: 0,
            wide: stride,
            high,
        };
        Some([one(a, wide[0], high[0]), one(b, wide[1], high[1]), one(c, wide[2], high[2])])
    }
}
