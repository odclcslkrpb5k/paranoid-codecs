//! The rows of a picture, and where each goes.

use crate::header::{Header, Part, SIDE};
use crate::rows::{self, Goal};
use crate::{Chroma, Error, Plane, parallel};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

/// A row of macroblocks of a picture, or one of each field: its lines of each plane.
#[derive(Debug)]
struct Band<'a> {
    row: usize,
    planes: [&'a mut [u16]; 3],
    alpha: Option<&'a mut [u16]>,
}

/// What a picture is made of.
#[derive(Debug)]
pub(crate) struct Made {
    pub(crate) planes: [Plane; 3],
    pub(crate) alpha: Option<Plane>,
    pub(crate) is_whole: bool,
}

/// The planes of a picture that is wanted no more, for those of another.
#[derive(Debug, Default)]
pub(crate) struct Room {
    pub(crate) planes: [Plane; 3],
    pub(crate) alpha: Option<Plane>,
}

/// A picture of all its bytes, whose header was read.
pub(crate) fn make(
    header: &Header<'_>,
    (sample, room): (&[u8], Room),
    threads: usize,
    stop: &AtomicBool,
) -> Result<Made, Error> {
    let (width, height) = header.size();
    let is_halves = header.part != Part::Whole;
    let other = header.other(sample);
    let mut is_whole = !is_halves || other.is_some();
    let [light, blue, red] = room.planes;
    let (across, down) = match header.chroma {
        Chroma::Quarter => (width.div_ceil(2), height.div_ceil(2)),
        Chroma::Half => (width.div_ceil(2), height),
        Chroma::Full => (width, height),
    };
    let mut planes =
        [light.again(width, height)?, blue.again(across, down)?, red.again(across, down)?];
    let mut alpha = match (header.alpha, room.alpha) {
        (None, _) => None,
        (_, own) => Some(own.unwrap_or_default().again(width, height)?),
    };
    // Of a row of macroblocks, or of one in each field.
    let lines = if is_halves { 2 * SIDE } else { SIDE };
    let colour_lines = if header.chroma == Chroma::Quarter { lines / 2 } else { lines };
    let sizes = (width, across);
    let size = width.saturating_mul(lines).max(1);
    let colour_size = across.saturating_mul(colour_lines).max(1);
    let [light, blue, red] = &mut planes;
    let mut alphas = alpha.as_mut().map(|own| own.samples.chunks_mut(size));
    let light = light.samples.chunks_mut(size);
    let colours = blue.samples.chunks_mut(colour_size).zip(red.samples.chunks_mut(colour_size));
    let bands = light.zip(colours).zip(0..usize::MAX).map(|((light, (blue, red)), row)| Band {
        row,
        planes: [light, blue, red],
        alpha: alphas.as_mut().and_then(Iterator::next),
    });
    // (Each thread takes the next that nobody has: so none waits long for another, and what a thread that was not to be had would have done is
    // done by the others.)
    let bands = Mutex::new(bands);
    let next = || bands.lock().unwrap_or_else(PoisonError::into_inner).next();
    let one = |is_whole: &mut bool| {
        while !stop.load(Ordering::Relaxed) {
            let Some(mut band) = next() else { return };
            let row = band.row;
            *is_whole &= lay(header, (header.part, header.row(row)), &mut band, sizes);
            if is_halves {
                // (A field that is not there is as one without rows.)
                let (own, data) = match &other {
                    Some(own) => (own, own.row(row)),
                    None => (header, &[][..]),
                };
                let part = if header.part == Part::Upper { Part::Lower } else { Part::Upper };
                *is_whole &= lay(own, (part, data), &mut band, sizes);
            }
        }
    };
    let mut jobs = Vec::new();
    let count = height.div_ceil(lines).min(threads).max(1);
    jobs.try_reserve_exact(count).map_err(|_e| Error::OutOfMemory)?;
    jobs.resize(count, is_whole);
    parallel::run(&mut jobs, one);
    // (Where there was no room for threads, not even this one has begun.)
    one(&mut is_whole);
    if stop.load(Ordering::Relaxed) {
        return Err(Error::Stopped);
    }
    is_whole &= jobs.iter().all(|own| *own);
    Ok(Made { planes, alpha, is_whole })
}

/// The row of a picture, or of one of its fields, that a band is for: whether it is whole. The sizes are how wide light is, and colours.
fn lay(
    header: &Header<'_>,
    (part, data): (Part, &[u8]),
    band: &mut Band<'_>,
    (width, across): (usize, usize),
) -> bool {
    // (A field has every other line.)
    let lines = match part {
        Part::Whole => (0, 1),
        Part::Upper => (0, 2),
        Part::Lower => (1, 2),
    };
    let [light, blue, red] = &mut band.planes;
    let mut planes =
        [goal(light, width, lines), goal(blue, across, lines), goal(red, across, lines)];
    let mut alpha = band.alpha.as_mut().map(|own| goal(own, width, lines));
    rows::row(header, data, &mut planes, alpha.as_mut())
}

/// Where lines go: the first of them, and every so many of a plane.
fn goal(samples: &mut [u16], wide: usize, (first, apart): (usize, usize)) -> Goal<'_> {
    let high = samples.len().checked_div(wide).unwrap_or(0).saturating_sub(first);
    Goal {
        samples: samples.get_mut(first.saturating_mul(wide)..).unwrap_or_default(),
        step: wide.saturating_mul(apart),
        wide,
        high: if apart > 1 { high.div_ceil(2) } else { high },
    }
}
