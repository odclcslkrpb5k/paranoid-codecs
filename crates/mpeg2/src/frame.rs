//! Pictures as they are kept, and the making of one out of its slices.

use crate::header::{Head, Kind, Sequence, Weights};
use crate::motion::View;
use crate::slice::{Band, Task};
use crate::tables::{SCANS, STEPS_ONE, STEPS_ZERO};
use crate::{Chroma, Error, many, parallel};
use std::sync::atomic::AtomicBool;

/// What a sample is where nothing is known of it.
pub(crate) const GREY: u8 = 128;
/// Bytes that a row of macroblocks takes as long as, at least, when rows are shared among threads.
const ROW_BYTES: usize = 1 << 9;

/// How many macroblocks there are, and how large they are in colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Shape {
    /// Macroblocks in a row, and rows.
    pub(crate) across: usize,
    pub(crate) down: usize,
    pub(crate) chroma: Chroma,
}

impl Shape {
    pub(crate) fn of(sequence: &Sequence) -> Self {
        let (across, down) = sequence.blocks();
        Self { across, down, chroma: sequence.chroma }
    }

    /// That of one of its two fields.
    fn field(self) -> Self {
        Self { down: self.down.wrapping_div(2), ..self }
    }

    /// How wide a macroblock is in a plane, and how high.
    #[inline]
    pub(crate) fn block(self, plane: usize) -> (usize, usize) {
        match (plane, self.chroma) {
            (0, _) | (_, Chroma::Full) => (16, 16),
            (_, Chroma::Half) => (8, 16),
            (_, Chroma::Quarter) => (8, 8),
        }
    }

    /// How many samples a row of a plane has, and how many rows there are.
    pub(crate) fn plane(self, plane: usize) -> (usize, usize) {
        let (wide, high) = self.block(plane);
        (self.across.saturating_mul(wide), self.down.saturating_mul(high))
    }
}

/// A picture as it is made and referred to: whole macroblocks.
#[derive(Debug)]
pub(crate) struct Frame {
    pub(crate) shape: Shape,
    pub(crate) planes: [Vec<u8>; 3],
}

impl Frame {
    fn new(shape: Shape) -> Result<Self, Error> {
        let plane = |plane| {
            let (wide, high) = shape.plane(plane);
            many(wide.saturating_mul(high), GREY)
        };
        Ok(Self { shape, planes: [plane(0)?, plane(1)?, plane(2)?] })
    }

    /// All lines of a plane; or those of one field, from its first on.
    #[inline]
    pub(crate) fn view(&self, plane: usize, field: Option<usize>) -> Option<View<'_>> {
        let (width, height) = self.shape.plane(plane);
        let data = self.planes.get(plane)?;
        Some(match field {
            None => View { data, step: width, width, height },
            Some(first) => View {
                data: data.get(first.saturating_mul(width)..)?,
                step: width.saturating_mul(2),
                width,
                height: height.wrapping_div(2),
            },
        })
    }

    /// Two fields put together: the one that has the first line comes first. One that is not there is as the other.
    fn woven(shape: Shape, fields: [Option<&Self>; 2]) -> Result<Self, Error> {
        let mut planes = [const { Vec::new() }; 3];
        for (plane, number) in planes.iter_mut().zip(0..usize::MAX) {
            let (wide, high) = shape.plane(number);
            plane.try_reserve_exact(wide.saturating_mul(high)).map_err(|_e| Error::OutOfMemory)?;
            let lines = |which: usize| {
                let own = fields.get(which).copied().flatten().or(fields
                    .iter()
                    .copied()
                    .flatten()
                    .next());
                own.and_then(|own| own.planes.get(number))
                    .map_or(&[][..], Vec::as_slice)
                    .chunks(wide.max(1))
            };
            for (first, second) in lines(0).zip(lines(1)) {
                plane.extend_from_slice(first);
                plane.extend_from_slice(second);
            }
        }
        Ok(Self { shape, planes })
    }
}

/// What came of the slices of a picture.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Made {
    /// All macroblocks were there and could be read.
    pub(crate) whole: bool,
    /// Something was made of an earlier or a later picture that was not given.
    pub(crate) lacks: bool,
}

/// The other pictures that one is made of.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Others<'a> {
    pub(crate) past: Option<&'a Frame>,
    pub(crate) next: Option<&'a Frame>,
    /// The first field of the same frame, for its second.
    pub(crate) first: Option<&'a Frame>,
}

/// The data of a picture or of a field: what it says of itself, its weights, and its slices, each with its row.
#[derive(Debug)]
pub(crate) struct Part<'a> {
    pub(crate) head: Head,
    pub(crate) weights: &'a Weights,
    pub(crate) slices: Vec<(usize, &'a [u8])>,
}

/// How a picture is to be made.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Ways<'a> {
    pub(crate) threads: usize,
    pub(crate) stop: &'a AtomicBool,
}

/// A frame out of its one or two parts.
pub(crate) fn make(
    sequence: &Sequence,
    parts: &[Option<Part<'_>>; 2],
    others: Others<'_>,
    ways: Ways<'_>,
) -> Result<(Frame, Made), Error> {
    let shape = Shape::of(sequence);
    let mut all = Made { whole: true, lacks: false };
    let mut add = |own: Made| {
        all = Made { whole: all.whole && own.whole, lacks: all.lacks || own.lacks };
    };
    let mut fields: [Option<Frame>; 2] = [None, None];
    for part in parts.iter().flatten() {
        let Some(which) = part.head.lines.first() else {
            let (frame, own) = picture(sequence, shape, part, others, ways)?;
            return Ok((frame, own));
        };
        let first = fields.iter().flatten().next();
        let (field, own) =
            picture(sequence, shape.field(), part, Others { first, ..others }, ways)?;
        add(own);
        if let Some(slot) = fields.get_mut(which) {
            *slot = Some(field);
        }
    }
    all.whole &= fields.iter().all(Option::is_some);
    let [top, bottom] = &fields;
    Ok((Frame::woven(shape, [top.as_ref(), bottom.as_ref()])?, all))
}

/// The picture of one part.
fn picture(
    sequence: &Sequence,
    shape: Shape,
    part: &Part<'_>,
    others: Others<'_>,
    ways: Ways<'_>,
) -> Result<(Frame, Made), Error> {
    let head = &part.head;
    let scan = SCANS.get(usize::from(head.other_scan)).unwrap_or(&[0; 64]);
    let weights = part
        .weights
        .map(|own| scan.map(|place| u16::from(own.get(usize::from(place)).copied().unwrap_or(0))));
    let task = Task {
        head,
        shape,
        is_two: sequence.is_two,
        is_tall: sequence.is_tall(),
        weights: &weights,
        scan,
        steps: if head.other_codes { &STEPS_ONE } else { &STEPS_ZERO },
        others,
        stop: ways.stop,
    };
    let mut frame = Frame::new(shape)?;
    let mut done = many(shape.across.saturating_mul(shape.down), false)?;
    let threads = if sequence.is_two { ways.threads.clamp(1, shape.down.max(1)) } else { 1 };
    let mut bands = bands(shape, &mut frame, &mut done, &rows_of(shape, &part.slices, threads)?)?;
    let read = |band: &mut Band<'_>| {
        for &(row, data) in &part.slices {
            if band.has(row) {
                band.is_broken |= task.slice(band, row, data).is_err();
            }
        }
        band.is_done = true;
    };
    parallel::run(&mut bands, read);
    // (Those that no thread could be had for.)
    bands.iter_mut().filter(|own| !own.is_done).for_each(read);
    let lacks = bands.iter().any(|own| own.lacks);
    let whole = !bands.iter().any(|own| own.is_broken) && done_all(&bands);
    drop(bands);
    if !whole {
        mend(&mut frame, &done, &task);
    }
    Ok((frame, Made { whole, lacks }))
}

fn done_all(bands: &[Band<'_>]) -> bool {
    bands.iter().all(|own| own.done.iter().all(|own| *own))
}

/// How many rows each thread is to do, so that all have about as much to read.
fn rows_of(shape: Shape, slices: &[(usize, &[u8])], threads: usize) -> Result<Vec<usize>, Error> {
    let mut sizes = many(shape.down, ROW_BYTES)?;
    for (at, (row, data)) in (1..usize::MAX).zip(slices) {
        // (Data goes on to the end of the sample: the next slice's begins where this one ends.)
        let long = data.len().saturating_sub(slices.get(at).map_or(0, |own| own.1.len()));
        if let Some(size) = sizes.get_mut(*row) {
            *size = size.saturating_add(long);
        }
    }
    let all = sizes.iter().fold(0usize, |sum, own| sum.saturating_add(*own));
    let each = all.div_ceil(threads.max(1)).max(1);
    let mut out = many(threads, 0usize)?;
    let mut sum = 0usize;
    for size in sizes {
        let which = sum.checked_div(each).unwrap_or(0);
        if let Some(rows) = out.get_mut(which) {
            *rows = rows.saturating_add(1);
        }
        sum = sum.saturating_add(size);
    }
    Ok(out)
}

/// The picture cut into rows, so many for each.
fn bands<'a>(
    shape: Shape,
    frame: &'a mut Frame,
    done: &'a mut [bool],
    rows: &[usize],
) -> Result<Vec<Band<'a>>, Error> {
    let mut all = Vec::new();
    all.try_reserve_exact(rows.len()).map_err(|_e| Error::OutOfMemory)?;
    let mut rest = frame.planes.each_mut().map(Vec::as_mut_slice);
    let (mut rest_done, mut first) = (done, 0usize);
    for &rows in rows {
        let mut planes: [&mut [u8]; 3] = [&mut [], &mut [], &mut []];
        for ((own, rest), number) in planes.iter_mut().zip(&mut rest).zip(0..usize::MAX) {
            let long = shape.plane(number).0.saturating_mul(shape.block(number).1);
            let cut = long.saturating_mul(rows).min(rest.len());
            *own = rest.split_off_mut(..cut).unwrap_or_default();
        }
        let cut = shape.across.saturating_mul(rows).min(rest_done.len());
        let done = rest_done.split_off_mut(..cut).unwrap_or_default();
        all.push(Band {
            planes,
            done,
            first,
            rows,
            lacks: false,
            is_broken: false,
            is_done: false,
        });
        first = first.saturating_add(rows);
    }
    Ok(all)
}

/// Puts something where macroblocks are missing: what an earlier picture has there; or, in one that is made of nothing else,
/// the last line above.
fn mend(frame: &mut Frame, done: &[bool], task: &Task<'_>) {
    let shape = frame.shape;
    let is_apart = matches!(task.head.kind, Kind::Intra | Kind::Rough);
    let past = task.others.past.filter(|_| !is_apart);
    for (plane, number) in frame.planes.iter_mut().zip(0..usize::MAX) {
        let (wide, high) = shape.block(number);
        let line = shape.plane(number).0;
        let view = past.and_then(|own| own.view(number, task.head.lines.first()));
        let mut above = &mut [][..];
        let rows = plane.chunks_mut(line.saturating_mul(high).max(1));
        for (row, (own, done)) in (0..usize::MAX).zip(rows.zip(done.chunks(shape.across.max(1)))) {
            let lost = (0..usize::MAX).zip(done).filter(|own| !own.1).map(|own| own.0);
            for x in lost.map(|at| at.saturating_mul(wide)) {
                let whose = x..x.saturating_add(wide);
                let top = row.saturating_mul(high);
                for (own, y) in own.chunks_mut(line.max(1)).zip(top..usize::MAX) {
                    let from = match view {
                        Some(view) => view.data.get(y.saturating_mul(view.step)..),
                        None => Some(&*above),
                    };
                    let from = from.and_then(|from| from.get(whose.clone()));
                    if let (Some(to), Some(from)) = (own.get_mut(whose.clone()), from) {
                        to.copy_from_slice(from);
                    }
                }
            }
            above = own.rchunks_mut(line.max(1)).next().unwrap_or_default();
        }
    }
}
