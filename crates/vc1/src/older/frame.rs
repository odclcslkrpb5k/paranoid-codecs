//! Pictures as they are kept, and the making of one out of its data.

use super::Version;
use super::blocks::{Edge, Reader};
use super::head::{Film, Head, Lasting};
use crate::bits::Bits;
use crate::motion::View;
use crate::{Error, many};
use paranoid_dct as dct;
use std::sync::atomic::AtomicBool;

/// What a sample is where nothing is known of it.
const GREY: u8 = 128;

/// In small pictures of films with up to so many thousand bits a second first numbers can be told as differences to samples.
const SLOW: u32 = 128;

/// Films of fewer pixels are small, for which WMV1 has a way of its own.
const SMALL: u64 = 320 * 240;

/// How many macroblocks a row has, and how many rows there are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Shape {
    pub(super) across: usize,
    pub(super) down: usize,
}

impl Shape {
    pub(super) fn of((width, height): (u32, u32)) -> Self {
        let blocks = |own: u32| usize::try_from(own.div_ceil(16)).unwrap_or(0);
        Self { across: blocks(width), down: blocks(height) }
    }

    pub(super) fn all(self) -> usize {
        self.across.saturating_mul(self.down)
    }

    /// How wide and high a macroblock is in a plane.
    #[inline]
    pub(super) fn block(plane: usize) -> usize {
        if plane == 0 { 16 } else { 8 }
    }

    /// How many samples a row of a plane has, and how many rows there are.
    pub(super) fn plane(self, plane: usize) -> (usize, usize) {
        let size = Self::block(plane);
        (self.across.saturating_mul(size), self.down.saturating_mul(size))
    }
}

/// A picture as it is made and referred to: whole macroblocks.
#[derive(Debug)]
pub(super) struct Frame {
    pub(super) shape: Shape,
    pub(super) planes: [Vec<u8>; 3],
    pub(super) lasting: Lasting,
    /// Means were made less by a half before they were cut off.
    pub(super) is_less: bool,
}

impl Frame {
    /// All of a plane.
    #[inline]
    pub(super) fn view(&self, plane: usize) -> View<'_> {
        let (width, height) = self.shape.plane(plane);
        let data = self.planes.get(plane).map_or(&[][..], Vec::as_slice);
        View { data, step: width, width, height, by_lines: false, field: None, light: [None; 2] }
    }

    /// The samples from some place of a plane on, and how far a line is from the next.
    #[inline]
    pub(super) fn at(&mut self, plane: usize, (x, y): (usize, usize)) -> (&mut [u8], usize) {
        let (step, _) = self.shape.plane(plane);
        let first = y.saturating_mul(step).saturating_add(x);
        let own = self.planes.get_mut(plane).and_then(|own| own.get_mut(first..));
        (own.unwrap_or_default(), step)
    }

    /// Puts what the last picture has where macroblocks are missing, from one on.
    fn mend(&mut self, first: usize, past: Option<&Self>) {
        let across = self.shape.across;
        let Some(past) = past else { return };
        for at in first..self.shape.all() {
            let (Some(y), Some(x)) = (at.checked_div(across), at.checked_rem(across)) else {
                return;
            };
            self.copy((x, y), past);
        }
    }

    /// A macroblock as it was.
    pub(super) fn copy(&mut self, (x, y): (usize, usize), past: &Self) {
        for plane in 0..3 {
            let size = Shape::block(plane);
            let (x, y) = (x.saturating_mul(size), y.saturating_mul(size));
            let (to, step) = self.at(plane, (x, y));
            let first = y.saturating_mul(step).saturating_add(x);
            let from = past.planes.get(plane).and_then(|own| own.get(first..)).unwrap_or_default();
            let lines = to.chunks_mut(step.max(1)).zip(from.chunks(step.max(1)));
            for (to, from) in lines.take(size) {
                for (to, from) in to.iter_mut().take(size).zip(from) {
                    *to = *from;
                }
            }
        }
    }
}

/// A picture out of its data, and whether all of it was there. `past` is the one it is made of, if it is not made of nothing else.
pub(super) fn make(
    (version, film): (Version, &Film),
    size: (u32, u32),

    data: &[u8],
    past: Option<&Frame>,
    stop: &AtomicBool,
) -> Result<(Frame, bool), Error> {
    let shape = Shape::of(size);
    let (width, height) = size;
    let is_small = u64::from(width).saturating_mul(height.into()) < SMALL;
    let whole = |own: u32| usize::try_from(own).unwrap_or(0);
    let mut bits = Bits::new(data);
    let lasting = past.map(|own| own.lasting).unwrap_or_default();
    let head = Head::read(version, &mut bits, film, lasting, (shape.across, shape.down))?;
    let plane = |plane| {
        let (wide, high) = shape.plane(plane);
        many(wide.saturating_mul(high), GREY)
    };
    let is_less = !head.is_alone && head.lasting.alternates && past.is_some_and(|own| !own.is_less);
    let mut frame = Frame {
        shape,
        planes: [plane(0)?, plane(1)?, plane(2)?],
        lasting: head.lasting,
        is_less: is_less || head.is_alone,
    };
    let (lights, moves) = if head.is_alone { (shape.all(), 0) } else { (0, shape.all()) };
    let mut edges = many(shape.all(), [None::<Edge>; 6])?;
    let mut moves = many(moves, [0i16; 2])?;
    let mut scales = many(if film.is_smoothed { shape.all() } else { 0 }, 0u8)?;
    let mut lights = many(lights, [false; 4])?;
    let is_alone = head.is_alone;
    let has_samples =
        version == Version::Seven && !head.is_alone && is_small && head.lasting.rate <= SLOW;
    let mut reader = Reader {
        has_choice: film.has_choice,
        size: (whole(width), whole(height)),

        version,
        head,
        bits,
        frame: &mut frame,
        past: past.filter(|_| !is_alone),
        edges: &mut edges,
        moves: &mut moves,
        lights: &mut lights,
        scales: &mut scales,

        top: 0,
        lengths: None,
        lasts: [None; 3],
        has_samples,
    };
    let read = reader.read(stop);
    let mut is_whole = read == shape.all();
    if is_alone {
        if is_whole && version < Version::Seven {
            let mut bits = reader.bits;
            frame.lasting.read(version, &mut bits);
            // (Without it, all is as if it said 0.)
            if bits.is_over() {
                (frame.lasting.rate, frame.lasting.alternates) = (0, false);
            }
        }
    } else {
        is_whole &= past.is_some();
    }
    if !is_whole {
        frame.mend(read, past);
    }
    if film.is_smoothed {
        dct::edges::smooth(&mut frame.planes, shape.across, &scales, |own| own);
    }

    Ok((frame, is_whole))
}
