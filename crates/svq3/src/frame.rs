//! Pictures as they are kept, and the making of one out of its data.

use crate::bits::Bits;
use crate::head::{Head, Kind, Setup, blocks, piece};
use crate::moved::View;
use crate::piece::{Reader, Task};
use crate::{Error, many};
use std::sync::atomic::{AtomicBool, Ordering};

/// What a sample is where nothing is known of it.
const GREY: u8 = 128;

/// A picture as it is made and referred to: whole macroblocks.
#[derive(Debug)]
pub(crate) struct Frame {
    /// How many macroblocks a row has, and how many rows there are.
    pub(crate) across: usize,
    pub(crate) down: usize,
    pub(crate) planes: [Vec<u8>; 3],
    /// Motions in the picture before, in sixths of samples, one for each 4 by 4 of brightness; without any there are none.
    pub(crate) motions: Vec<[i16; 2]>,
}

impl Frame {
    fn new((across, down): (usize, usize), has_motions: bool) -> Result<Self, Error> {
        let all = across.saturating_mul(down);
        let plane = |size: usize| many(all.saturating_mul(size), GREY);
        Ok(Self {
            across,
            down,
            planes: [plane(256)?, plane(64)?, plane(64)?],
            motions: many(if has_motions { all.saturating_mul(16) } else { 0 }, [0; 2])?,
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
    fn mend(&mut self, done: &[bool], past: Option<&Self>) {
        for plane in 0..3 {
            let size = if plane == 0 { 16usize } else { 8 };
            let (step, _) = self.plane(plane);
            let past = past.and_then(|own| own.view(plane));
            for (at, _) in (0..usize::MAX).zip(done).filter(|own| !own.1) {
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

/// So many samples of a row.
#[inline]
pub(crate) fn across<const N: usize>(from: View<'_>, x: usize, y: usize) -> Option<&[u8; N]> {
    from.data.get(y.saturating_mul(from.width).saturating_add(x)..)?.first_chunk()
}

/// So many samples one below the other.
#[inline]
pub(crate) fn down<const N: usize>(from: View<'_>, x: usize, y: usize) -> Option<[u8; N]> {
    let rows = from.data.get(y.saturating_mul(from.width).saturating_add(x)..)?;
    let mut to = [0; N];
    for (to, row) in to.iter_mut().zip(rows.chunks(from.width.max(1))) {
        *to = *row.first()?;
    }
    Some(to)
}

/// A picture out of its sample. `of` is what it is made of, and how far it is from each.
pub(crate) fn make(
    setup: &Setup,
    head: &Head,
    sample: &[u8],
    (past, next, apart): (Option<&Frame>, Option<&Frame>, [i32; 2]),
    stop: &AtomicBool,
) -> Result<(Frame, Made), Error> {
    let shape = blocks(setup.size);
    let all = shape.0.saturating_mul(shape.1);
    let (kind, blocks) = (head.kind, all.saturating_mul(16));
    let mut frame = Frame::new(shape, kind != Kind::Alone)?;
    let mut done = many(all, false)?;
    let mut known = many(if kind == Kind::Alone { 0 } else { blocks }, false)?;
    let mut after = many(if kind == Kind::Between { blocks } else { 0 }, [0; 2])?;
    let mut above = many(shape.0.saturating_mul(4), 0)?;
    let task = Task { setup, kind, past, next, apart };
    let mut reader = Reader {
        task: &task,
        frame: &mut frame,
        done: &mut done,
        known: &mut known,
        after: &mut after,
        above: &mut above,
        left: [0; 4],
        scale: 0,
        has_scales: false,
        lacks: false,
        stop,
    };
    let mut rest = sample;
    let mut is_sound = true;
    // (Where one begins that does not say so.)
    let mut at = Some(0);
    while let Some(own) = piece(&mut rest) {
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let Ok(own) = own else {
            is_sound = false;
            break;
        };
        let data = own.open(setup, usize::MAX)?;
        let mut bits = Bits::new(&data);
        let head = own.head(setup, &mut bits).ok().filter(|own| own.kind == kind);
        let first = head.and_then(|own| own.first).or(at);
        at = head.zip(first).and_then(|(head, first)| reader.piece(&head, &mut bits, first));
        is_sound &= at.is_some();
    }
    let lacks = reader.lacks;
    let is_whole = done.iter().all(|own| *own);
    if !is_whole {
        frame.mend(&done, past.filter(|_| kind != Kind::Alone));
    }
    if kind == Kind::Between {
        frame.motions = Vec::new();
    }
    Ok((frame, Made { whole: is_sound && is_whole, lacks }))
}
