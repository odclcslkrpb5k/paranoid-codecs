//! Pictures as they are kept, and the making of one out of its data.

use crate::head::{Head, Kind, Pieces, Setup, blocks};
use crate::moved::View;
use crate::piece::{Reader, Task, What, is_small};
use crate::smooth::{self, Block, Blocks};
use crate::{Error, many};
use std::sync::atomic::{AtomicBool, Ordering};

/// What a sample is where nothing is known of it.
const GREY: u8 = 128;

/// What a macroblock was made of, for pictures that lie before this one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Was {
    /// Of no motion, or nothing else.
    #[default]
    Still,
    One,
    /// Of several.
    Parts,
}

/// A picture as it is made and referred to: whole macroblocks.
#[derive(Debug)]
pub(crate) struct Frame {
    /// How many macroblocks a row has, and how many rows there are.
    pub(crate) across: usize,
    pub(crate) down: usize,
    pub(crate) planes: [Vec<u8>; 3],
    /// Motions in the picture before, one for each 8 by 8 samples of brightness.
    pub(crate) motions: Vec<[i16; 2]>,
    /// Of a picture that others can be between; of all others there are none.
    pub(crate) was: Vec<Was>,
}

impl Frame {
    fn new((across, down): (usize, usize)) -> Result<Self, Error> {
        let all = across.saturating_mul(down);
        let plane = |size: usize| many(all.saturating_mul(size), GREY);
        Ok(Self {
            across,
            down,
            planes: [plane(256)?, plane(64)?, plane(64)?],
            motions: many(all.saturating_mul(4), [0; 2])?,
            was: Vec::new(),
        })
    }

    /// How many samples a row of a plane has, and how many rows there are.
    pub(crate) fn plane(&self, plane: usize) -> (usize, usize) {
        let size = if plane == 0 { 16usize } else { 8 };
        (self.across.saturating_mul(size), self.down.saturating_mul(size))
    }

    #[inline]
    pub(crate) fn view(&self, plane: usize) -> Option<View<'_>> {
        let (width, height) = self.plane(plane);
        Some(View { data: self.planes.get(plane)?, width, height })
    }

    /// The samples from some place on, and how far a row is from the next.
    #[inline]
    pub(crate) fn at(&mut self, plane: usize, x: usize, y: usize) -> (&mut [u8], usize) {
        let (step, _) = self.plane(plane);
        let first = y.saturating_mul(step).saturating_add(x);
        let own = self.planes.get_mut(plane).and_then(|own| own.get_mut(first..));
        (own.unwrap_or_default(), step)
    }

    /// Puts something where macroblocks are missing: what an earlier picture has there; or the last line above.
    fn mend(&mut self, whats: &[Option<What>], past: Option<&Self>) {
        for plane in 0..3 {
            let size = if plane == 0 { 16usize } else { 8 };
            let (step, _) = self.plane(plane);
            let past = past.and_then(|own| own.view(plane));
            for (at, _) in (0..usize::MAX).zip(whats).filter(|own| own.1.is_none()) {
                let (x, y) = (at.checked_rem(self.across), at.checked_div(self.across));
                let left = x.unwrap_or(0).saturating_mul(size);
                let top = y.unwrap_or(0).saturating_mul(size);
                let mut above = [GREY; 16];
                if let Some(line) = top.checked_sub(1).filter(|_| past.is_none()) {
                    let (own, _) = self.at(plane, left, line);
                    for (to, own) in above.iter_mut().zip(own) {
                        *to = *own;
                    }
                }
                let (to, _) = self.at(plane, left, top);
                for (line, y) in to.chunks_mut(step.max(1)).take(size).zip(top..usize::MAX) {
                    let start = y.saturating_mul(step).saturating_add(left);
                    let own = past.and_then(|view| view.data.get(start..));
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

/// The other pictures that one is made of, and how far it is from each, of 16384 between both.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Others<'a> {
    pub(crate) past: Option<&'a Frame>,
    pub(crate) next: Option<&'a Frame>,
    pub(crate) apart: [i32; 2],
}

/// A picture out of its sample, whose first piece says `head`.
pub(crate) fn make(
    setup: &Setup,
    head: &Head,
    sample: &[u8],
    others: Others<'_>,
    stop: &AtomicBool,
) -> Result<(Frame, Made), Error> {
    let shape = blocks(head.size);
    let all = shape.0.saturating_mul(shape.1);
    let mut frame = Frame::new(shape)?;
    let mut whats = many(all, None)?;
    let mut marks = many(all, Block::default())?;
    let is_between = head.kind == Kind::Between;
    let mut after = many(if is_between { all } else { 0 }, [0; 2])?;
    let mut above = many(shape.0.saturating_mul(4), None)?;
    let task = Task {
        version: setup.version,
        kind: head.kind,
        past: others.past,
        next: others.next,
        apart: others.apart,
    };
    let pieces = Pieces::new(sample).ok_or(Error::Truncated)?;
    let mut is_sound = true;
    let mut lacks = false;
    let read = |number: usize, to: usize| {
        let (own, bits) = setup.piece(pieces.get(number, to)?, head.size).ok()?;
        (own.kind == head.kind && own.size == head.size).then_some((own, bits))
    };
    let mut next = 0;
    while next < pieces.len() {
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        // (Some are cut within a macroblock, and what comes next has no head then: it goes on there.)
        let number = next;
        let mut after_it = None;
        next = next.saturating_add(1);
        while next < pieces.len() && after_it.is_none() {
            after_it = read(next, pieces.len());
            if after_it.is_none() {
                next = next.saturating_add(1);
            }
        }
        let Some((own, bits)) = read(number, next) else {
            is_sound = false;
            continue;
        };
        let end = after_it.map_or(all, |own| own.0.first);
        let mut reader = Reader {
            task: &task,
            bits,
            frame: &mut frame,
            blocks: &mut marks,
            whats: &mut whats,
            after: &mut after,
            above: &mut above,
            left: [None; 4],
            scale: 0,
            codes: 0,
            first: 0,
            skips: 0,
            lacks: false,
            stop,
        };
        is_sound &= reader.piece(&own, end);
        lacks |= reader.lacks;
    }
    let whole = is_sound && whats.iter().all(Option::is_some);
    if whats.iter().any(Option::is_none) {
        frame.mend(&whats, others.past.filter(|_| head.kind != Kind::Alone));
    }
    let own = Blocks { all: &marks, across: shape.0 };
    for y in 0..shape.1 {
        smooth::row(&mut frame.planes, own, setup.version, y, is_small(head.size));
    }
    if is_between {
        frame.motions = Vec::new();
    } else {
        frame.was = many(all, Was::Still)?;
        for (to, own) in frame.was.iter_mut().zip(&whats) {
            *to = match own {
                Some(What::One | What::Mixed) => Was::One,
                Some(What::Four | What::Rows | What::Columns) => Was::Parts,
                _ => Was::Still,
            };
        }
    }
    Ok((frame, Made { whole, lacks }))
}
