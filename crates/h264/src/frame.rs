//! Frames as they are made: samples, and the vectors that later ones take from them.

use crate::grid::Motion;
use crate::header::Lines;
use crate::sets::Sequence;
use crate::{Error, many};
use std::sync::{Mutex, OnceLock, PoisonError};

/// The lowest 16 bits.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
pub(crate) fn short(own: i32) -> u16 {
    let [low, high, ..] = own.to_le_bytes();
    u16::from_le_bytes([low, high])
}

/// Each of some values, turned into another. (Not by the `map` of arrays: that reads them as one number, which it then takes to
/// pieces, where this becomes one instruction for all.)
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
pub(crate) fn each<A: Copy, B: Copy + Default, const N: usize>(
    from: &[A; N],
    by: impl Fn(A) -> B,
) -> [B; N] {
    let mut to = [B::default(); N];
    for (to, from) in to.iter_mut().zip(from) {
        *to = by(*from);
    }
    to
}

/// Rows of a square in a plane, the first at `at` and each of the others `step` further; `None` if they are not all there. (`chunks` would divide for each square, to
/// know how many there are: that takes as long as all else here. And this and [`lay`] are not made part of what calls them: with rows to put back, what is done with many
/// samples at once was taken apart into single ones.)
#[inline(never)]
pub(crate) fn taken<T: Copy + Default, const W: usize, const H: usize>(
    all: &[T],
    mut at: usize,
    step: usize,
) -> Option<[[T; W]; H]> {
    let mut rows = [[T::default(); W]; H];
    for row in &mut rows {
        *row = *all.get(at..at.wrapping_add(W))?.first_chunk::<W>()?;
        at = at.wrapping_add(step);
    }
    Some(rows)
}

/// Puts them back, as far as they fit.
#[inline(never)]
pub(crate) fn lay<T: Copy, const W: usize>(
    all: &mut [T],
    mut at: usize,
    step: usize,
    rows: &[[T; W]],
) {
    for row in rows {
        let to = all.get_mut(at..at.wrapping_add(W)).and_then(|own| own.first_chunk_mut::<W>());
        let Some(to) = to else { return };
        *to = *row;
        at = at.wrapping_add(step);
    }
}

/// A sample: of 8 bits, or of up to 14 in 16.
pub(crate) trait Sample:
    Copy + Default + Into<i32> + PartialEq + Send + Sync + 'static
{
    /// The nearest there is, `most` being the largest.
    fn near(own: i32, most: i32) -> Self;
    /// As it is, in 16 bits; and back.
    fn wide(self) -> u16;
    fn narrow(own: u16) -> Self;
    /// The lines of a frame, if their samples are of this kind.
    fn sheets(own: &Planes) -> Option<&Sheets<Self>>;
}

impl Sample for u8 {
    #[inline]
    fn near(own: i32, _: i32) -> Self {
        // (To a byte it is cut in one step.)
        own.clamp(0, 255).to_le_bytes()[0]
    }

    #[inline]
    fn wide(self) -> u16 {
        self.into()
    }

    #[inline]
    fn narrow(own: u16) -> Self {
        own.to_le_bytes()[0]
    }

    fn sheets(own: &Planes) -> Option<&Sheets<Self>> {
        if let Planes::Narrow(own) = own { Some(own) } else { None }
    }
}

impl Sample for u16 {
    #[inline]
    fn near(own: i32, most: i32) -> Self {
        let [low, high, ..] = own.clamp(0, most).to_le_bytes();
        Self::from_le_bytes([low, high])
    }

    #[inline]
    fn wide(self) -> u16 {
        self
    }

    #[inline]
    fn narrow(own: u16) -> Self {
        own
    }

    fn sheets(own: &Planes) -> Option<&Sheets<Self>> {
        if let Planes::Wide(own) = own { Some(own) } else { None }
    }
}

/// How large the planes of a frame are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Shape {
    /// In macroblocks.
    pub(crate) across: usize,
    pub(crate) down: usize,
    /// As [`Sequence::colours`]: 0 for those that are stored apart too, of which there are three planes all the same.
    pub(crate) colours: u8,
    pub(crate) is_apart: bool,
    pub(crate) depths: [u8; 2],
}

impl Shape {
    pub(crate) fn of(own: &Sequence) -> Self {
        let size = |own: u32| usize::try_from(own).unwrap_or(0);
        Self {
            across: size(own.across),
            down: size(own.down),
            colours: own.colours(),
            is_apart: own.is_apart,
            depths: own.depths,
        }
    }

    /// How many samples a macroblock has across and down in a plane.
    pub(crate) fn block(&self, plane: usize) -> (usize, usize) {
        match (plane, self.is_apart, self.colours) {
            (0, ..) | (_, true, _) | (_, _, 3) => (16, 16),
            (_, _, 1) => (8, 8),
            (_, _, 2) => (8, 16),
            _ => (0, 0),
        }
    }

    pub(crate) fn plane(&self, plane: usize) -> (usize, usize) {
        let (wide, high) = self.block(plane);
        (wide.saturating_mul(self.across), high.saturating_mul(self.down))
    }

    /// The largest value of a sample.
    pub(crate) fn most(&self, plane: usize) -> i32 {
        let depth = if plane == 0 || self.is_apart { self.depths[0] } else { self.depths[1] };
        1i32.wrapping_shl(depth.into()).wrapping_sub(1)
    }

    /// How many pictures of one plane it is read as.
    pub(crate) fn apart(&self) -> usize {
        if self.is_apart { 3 } else { 1 }
    }

    pub(crate) fn is_wide(&self) -> bool {
        self.depths[0] > 8 || self.depths[1] > 8
    }
}

/// Lines of all planes.
pub(crate) type Three<T> = [Vec<T>; 3];

/// How the lines of a frame are stored.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Way {
    /// One after the other; and so are they made, a row of macroblocks at a time.
    #[default]
    Whole,
    /// The same, but two rows at a time, as pairs of macroblocks share their lines (MBAFF).
    Pairs,
    /// Those of each field apart, which are pictures of their own.
    Fields,
}

impl Way {
    /// How many rows of macroblocks are made at a time.
    pub(crate) fn pair(self) -> usize {
        if self == Self::Pairs { 2 } else { 1 }
    }
}

/// How many lines of a row the smoothing of the next one reads (and changes, all but the first): of the same field, where a macroblock can have
/// the lines of one.
const SMOOTHED: usize = 4;

/// How many lines of a row are written with the next one, if it has so many rows of macroblocks.
pub(crate) fn late(pair: usize) -> usize {
    SMOOTHED.wrapping_mul(pair)
}

/// Lines of a picture, which are written all at once: others that are made of them at the same time wait for them.
#[derive(Debug)]
struct Band<T> {
    /// Memory for them, until they are written.
    room: Mutex<Three<T>>,
    made: OnceLock<Three<T>>,
}

/// The lines of a frame, or of one field of it: a band is what is written with a row, which is from so many lines before it on as the next row
/// still changes.
#[derive(Debug)]
pub(crate) struct Bands<T> {
    /// (Before the first line of the picture there are [`Self::late`] that mean nothing.)
    all: Vec<Band<T>>,
    /// How many samples a line of each plane has.
    wide: [usize; 3],
    /// How many lines a band has of each plane, as a power of two.
    high: [u32; 3],
    pub(crate) late: usize,
}

impl<T: Sample> Bands<T> {
    /// Of so many rows of macroblocks, which are made `pair` at a time.
    fn new(shape: &Shape, down: usize, pair: usize) -> Result<Self, Error> {
        let late = late(pair);
        let count = down.div_ceil(pair.max(1));
        let wide = [0, 1, 2].map(|plane| shape.plane(plane).0);
        let lines = [0, 1, 2].map(|plane| shape.block(plane).1.wrapping_mul(pair));
        let mut all = Vec::new();
        all.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
        for band in 0..count {
            // (The last one goes on to the end.)
            let more = if band.wrapping_add(1) == count { late } else { 0 };
            let one = |plane: usize| {
                let [wide, lines] = [&wide, &lines].map(|own| own.get(plane).copied().unwrap_or(0));
                many(wide.saturating_mul(lines.saturating_add(more)), T::default())
            };
            all.push(Band { room: Mutex::new([one(0)?, one(1)?, one(2)?]), made: OnceLock::new() });
        }
        Ok(Self { all, wide, high: lines.map(usize::trailing_zeros).map(|own| own & 31), late })
    }

    /// Memory for a band, for whoever writes it.
    pub(crate) fn room(&self, band: usize) -> Three<T> {
        let Some(own) = self.all.get(band) else { return Three::default() };
        std::mem::take(&mut *own.room.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// A band is written: now others can be made of it.
    pub(crate) fn put(&self, band: usize, lines: Three<T>) {
        if let Some(own) = self.all.get(band) {
            // (Each is written once.)
            let _it_is_empty = own.made.set(lines);
        }
    }

    /// All lines of a band; this waits for them.
    pub(crate) fn band(&self, band: usize) -> Option<&Three<T>> {
        self.all.get(band).map(|own| own.made.wait())
    }

    /// Lines of a plane from one on, to the end of its band; this waits for them.
    #[inline]
    pub(crate) fn lines(&self, plane: usize, y: usize) -> &[T] {
        let (Some(&high), Some(&wide)) = (self.high.get(plane), self.wide.get(plane)) else {
            return &[];
        };
        let y = y.wrapping_add(self.late);
        let band = y.wrapping_shr(high).min(self.all.len().saturating_sub(1));
        let Some(own) = self.all.get(band) else { return &[] };
        let from = y.wrapping_sub(band.wrapping_shl(high)).wrapping_mul(wide);
        own.made.wait().get(plane).and_then(|own| own.get(from..)).unwrap_or_default()
    }

    /// All bands can be written again.
    fn clear(&mut self) {
        for own in &mut self.all {
            if let Some(lines) = own.made.take() {
                *own.room.get_mut().unwrap_or_else(PoisonError::into_inner) = lines;
            }
        }
    }
}

/// The lines of a frame.
#[derive(Debug)]
pub(crate) enum Sheets<T> {
    Whole(Bands<T>),
    /// The upper field, and the lower one.
    Fields([Bands<T>; 2]),
}

impl<T: Sample> Sheets<T> {
    fn new(shape: &Shape, way: Way) -> Result<Self, Error> {
        if way != Way::Fields {
            return Ok(Self::Whole(Bands::new(shape, shape.down, way.pair())?));
        }
        let down = shape.down.wrapping_div(2);
        Ok(Self::Fields([Bands::new(shape, down, 1)?, Bands::new(shape, down, 1)?]))
    }

    /// Those that a picture of these lines is written to.
    pub(crate) fn of(&self, lines: Lines) -> &Bands<T> {
        match (self, lines) {
            (Self::Whole(own), _)
            | (Self::Fields([own, _]), Lines::All | Lines::Upper)
            | (Self::Fields([_, own]), Lines::Lower) => own,
        }
    }

    /// Where one field is missing, its lines are those of the other. This waits for them.
    pub(crate) fn double(&self, band: usize, first: Lines) {
        let to = self.of(first.other());
        let mut lines = to.room(band);
        for (to, from) in lines.iter_mut().zip(self.of(first).band(band).into_iter().flatten()) {
            for (to, from) in to.iter_mut().zip(from) {
                *to = *from;
            }
        }
        to.put(band, lines);
    }

    fn clear(&mut self) {
        match self {
            Self::Whole(own) => own.clear(),
            Self::Fields(own) => own.iter_mut().for_each(Bands::clear),
        }
    }
}

/// The planes of a frame.
#[derive(Debug)]
pub(crate) enum Planes {
    Narrow(Sheets<u8>),
    Wide(Sheets<u16>),
}

/// Vectors of all planes, or of each if they are stored apart.
pub(crate) type Motions = [Vec<Motion>; 3];

#[derive(Debug)]
pub(crate) struct Frame {
    pub(crate) shape: Shape,
    pub(crate) way: Way,
    pub(crate) planes: Planes,
    /// Once all of it is read.
    pub(crate) motion: OnceLock<Motions>,
    /// Memory for that.
    pub(crate) room: Mutex<Motions>,
    /// Once it is made: all of it was there, and all that it is made of.
    pub(crate) is_whole: OnceLock<bool>,
}

impl Frame {
    /// One that is still to be made: in the memory of another, if there is one that is like it.
    pub(crate) fn new(shape: Shape, way: Way, spare: Option<Self>) -> Result<Self, Error> {
        if let Some(mut own) = spare.filter(|own| own.shape == shape && own.way == way) {
            match &mut own.planes {
                Planes::Narrow(own) => own.clear(),
                Planes::Wide(own) => own.clear(),
            }
            own.is_whole = OnceLock::new();
            if let Some(motion) = own.motion.take() {
                *own.room.get_mut().unwrap_or_else(PoisonError::into_inner) = motion;
            }
            return Ok(own);
        }
        let planes = if shape.is_wide() {
            Planes::Wide(Sheets::new(&shape, way)?)
        } else {
            Planes::Narrow(Sheets::new(&shape, way)?)
        };
        let (motion, room) = (OnceLock::new(), Mutex::default());
        Ok(Self { shape, way, planes, motion, room, is_whole: OnceLock::new() })
    }
}
