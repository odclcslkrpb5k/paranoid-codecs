//! Pictures as they are kept, and the making of one out of its data.

use crate::bits::Bits;
use crate::blocks::{Reader, Said, Side, Task};
use crate::header::{Head, Kind, Sequence};
use crate::motion::View;
use crate::moves::{Shift, place_of};
use crate::real::Real;
use crate::real_blocks::{More, colour_scale};
use crate::{Error, many};
use paranoid_dct as dct;
use std::sync::atomic::AtomicBool;

/// What a sample is where nothing is known of it.
pub(crate) const GREY: u8 = 128;

/// How many macroblocks a row has, and how many rows there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    pub(crate) across: usize,
    pub(crate) down: usize,
}

impl Shape {
    pub(crate) fn of(film: &Sequence) -> Self {
        let (across, down) = film.blocks();
        Self { across, down }
    }

    /// How wide and high a macroblock is in a plane.
    #[inline]
    pub(crate) fn block(plane: usize) -> usize {
        if plane == 0 { 16 } else { 8 }
    }

    /// How many samples a row of a plane has, and how many rows there are.
    pub(crate) fn plane(self, plane: usize) -> (usize, usize) {
        let size = Self::block(plane);
        (self.across.saturating_mul(size), self.down.saturating_mul(size))
    }
}

/// What a macroblock was made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum What {
    /// Of the same place, and nothing was told of it.
    #[default]
    Still,
    /// All of it of one place, or of those that the whole picture is turned to.
    Moved,
    /// Each of its blocks of a place of its own.
    Four,
    /// Each of its fields.
    Fields,
    /// Nothing else.
    Intra,
}

/// The motions that a macroblock has, for those beside it and for the pictures before this one.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Was {
    pub(crate) what: What,
    /// Those of its four blocks; if each field has one, the mean of both.
    pub(crate) vectors: [[i16; 2]; 4],
    /// Those of its fields, in their own lines, and whether they are made of the lower one.
    pub(crate) fields: [[i16; 2]; 2],
    pub(crate) refs: [bool; 2],
}

/// A picture as it is made and referred to: whole macroblocks.
#[derive(Debug)]
pub(crate) struct Frame {
    pub(crate) shape: Shape,
    pub(crate) planes: [Vec<u8>; 3],
    /// Of a picture that others can be between; of all others there are none.
    pub(crate) was: Vec<Was>,
}

/// Another picture that one is made of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Other<'a> {
    pub(crate) frame: &'a Frame,
    pub(crate) kind: Kind,
}

impl Frame {
    fn new(shape: Shape, has_motions: bool) -> Result<Self, Error> {
        let plane = |plane| {
            let (wide, high) = shape.plane(plane);
            many(wide.saturating_mul(high), GREY)
        };
        let all = if has_motions { shape.across.saturating_mul(shape.down) } else { 0 };
        Ok(Self {
            shape,
            planes: [plane(0)?, plane(1)?, plane(2)?],
            was: many(all, Was::default())?,
        })
    }

    /// All lines of a plane; or those of one field, from its first on.
    #[inline]
    pub(crate) fn view(&self, plane: usize, field: Option<usize>) -> Option<View<'_>> {
        let (width, height) = self.shape.plane(plane);
        let data = self.planes.get(plane)?;
        let (first, skip) = field.map_or((0, 1), |first| (first, 2));
        Some(View { data, width, height, first, skip })
    }

    /// The samples from some line of a macroblock on, and how far a line is from the next.
    #[inline]
    pub(crate) fn at(&mut self, plane: usize, at: usize, line: usize) -> (&mut [u8], usize) {
        let (x, y) = place_of(at, self.shape.across);
        let size = Shape::block(plane);
        let (step, _) = self.shape.plane(plane);
        let first = y.saturating_mul(size).saturating_add(line).saturating_mul(step);
        let first = first.saturating_add(x.saturating_mul(size));
        let own = self.planes.get_mut(plane).and_then(|own| own.get_mut(first..));
        (own.unwrap_or_default(), step)
    }

    /// Puts what a block's numbers are where it belongs; or adds it to what is there.
    #[inline]
    pub(crate) fn put(
        &mut self,
        (at, block): (usize, usize),
        by_field: bool,
        (all, is_flat): (&[i16; 64], bool),
        is_new: bool,
    ) {
        let [first, ..] = all;
        let samples = if is_flat { dct::flat(*first) } else { dct::samples(all) };
        let (plane, x, y) = match block {
            0..=3 => (0, (block & 1).wrapping_mul(8), block.wrapping_shr(1)),
            _ => (block.wrapping_sub(3), 0, 0),
        };
        let is_half = by_field && plane == 0;
        let (to, step) = self.at(plane, at, if is_half { y } else { y.wrapping_mul(8) });
        let to = to.get_mut(x..).unwrap_or_default();
        let step = if is_half { step.saturating_mul(2) } else { step };
        if is_new {
            dct::put(&samples, to, step);
        } else {
            dct::add(&samples, to, step);
        }
    }

    /// Puts something where macroblocks are missing: what an earlier picture has there; or the last line above.
    fn mend(&mut self, done: &[bool], past: Option<&Self>) {
        for plane in 0..3 {
            let size = Shape::block(plane);
            for (at, _) in (0..usize::MAX).zip(done).filter(|own| !own.1) {
                let (x, y) = place_of(at, self.shape.across);
                let from = past.and_then(|own| own.view(plane, None));
                let left = x.saturating_mul(size);
                let mut above = [GREY; 16];
                if let Some(line) = y.saturating_mul(size).checked_sub(1).filter(|_| from.is_none())
                {
                    let (step, _) = self.shape.plane(plane);
                    let start = line.saturating_mul(step).saturating_add(left);
                    let own = self.planes.get(plane).and_then(|own| own.get(start..));
                    for (to, own) in above.iter_mut().zip(own.unwrap_or_default()) {
                        *to = *own;
                    }
                }
                let top = y.saturating_mul(size);
                let (to, step) = self.at(plane, at, 0);
                for (line, y) in to.chunks_mut(step.max(1)).take(size).zip(top..usize::MAX) {
                    let start = |view: View<'_>| y.saturating_mul(view.width).saturating_add(left);
                    let own = from.and_then(|view| view.data.get(start(view)..));
                    for (to, own) in line.iter_mut().take(size).zip(own.unwrap_or(&above)) {
                        *to = *own;
                    }
                }
            }
        }
    }
}

/// What came of the data of a picture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Made {
    /// All macroblocks were there and could be read.
    pub(crate) whole: bool,
    /// Something was made of another picture that was not given.
    pub(crate) lacks: bool,
}

/// The other pictures that one is made of.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Others<'a> {
    pub(crate) past: Option<Other<'a>>,
    pub(crate) next: Option<Other<'a>>,
}

/// A picture out of its data, which begins after its start code.
pub(crate) fn make(
    film: &Sequence,
    head: &Head,
    data: &[u8],
    others: Others<'_>,
    stop: &AtomicBool,
) -> Result<(Frame, Made), Error> {
    let shape = Shape::of(film);
    let all = shape.across.saturating_mul(shape.down);
    let mut weights = [[0; 64]; 2];
    for (to, own) in weights.iter_mut().zip(film.weights.unwrap_or([[0; 64]; 2])) {
        // Columns for rows.
        for (to, column) in to.as_chunks_mut::<8>().0.iter_mut().zip(0..8) {
            for (to, row) in to.iter_mut().zip(own.as_chunks::<8>().0) {
                *to = row.get(column).copied().unwrap_or(0).into();
            }
        }
    }
    let task = Task {
        film,
        head,
        past: others.past,
        next: others.next,
        weights: &weights,
        shift: Shift::new(film, head),
        stop,
    };
    let mut frame = Frame::new(shape, head.kind != Kind::Both)?;
    let mut done = many(all, false)?;
    let mut sides = [many(shape.across, Side::default())?, many(shape.across, Side::default())?];
    let mut said = many(if film.is_apart { all } else { 0 }, Said::default())?;
    let is_second = film.real.is_some_and(Real::is_second);
    let mut scales = many(if is_second { all } else { 0 }, 0)?;
    let is_between = film.real.is_some() && head.kind == Kind::Both;
    let mut both = many(if is_between { all } else { 0 }, [[0; 2]; 2])?;
    let mut bits = Bits::new(data);
    bits.skip(head.data_at);
    let mut reader = Reader {
        task: &task,
        bits,
        frame: &mut frame,
        done: &mut done,
        sides: sides.each_mut().map(Vec::as_mut_slice),
        said: &mut said,
        first: 0,
        scale: head.scale,
        last: Default::default(),
        lacks: false,
        real: More { scales: &mut scales, both: &mut both, ..More::default() },
    };
    let is_whole = if film.real.is_some() { reader.real(data) } else { reader.read() };
    let lacks = reader.lacks;
    let whole = is_whole && done.iter().all(|own| *own);
    if !whole {
        let past = others.past.filter(|_| head.kind != Kind::Intra);
        frame.mend(&done, past.map(|own| own.frame));
    }
    if is_second {
        dct::edges::smooth(&mut frame.planes, shape.across, &scales, colour_scale);
    }
    Ok((frame, Made { whole, lacks }))
}
