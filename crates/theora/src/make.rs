//! Samples from what was read (7.9.4), and how edges of blocks are smoothed (7.10).

use crate::frame::{Frame, MIDDLE, Plane};
use crate::layout;
use crate::read::{ALONE, GOLDEN, Move, Read, STAYS};
use crate::setup::Setup;
use crate::turn::turned;
use crate::{Error, low};
use std::sync::atomic::{AtomicBool, Ordering};

/// A frame that is made, and what of.
pub(crate) struct Whole<'a> {
    pub(crate) setup: &'a Setup,
    pub(crate) planes: &'a [layout::Plane; 3],
    /// The frame before, and the last one that began anew.
    pub(crate) before: Option<&'a Frame>,
    pub(crate) golden: Option<&'a Frame>,
    pub(crate) stop: &'a AtomicBool,
}

/// Makes the samples of a frame. What was read of it is gone then.
pub(crate) fn make(to: &mut Frame, read: &mut Read, whole: &Whole<'_>) -> Result<(), Error> {
    let Some(front) = read.front.take() else { return Err(crate::MISSING) };
    let first = front.degrees[0];
    let smooth = whole.setup.smooth.get(usize::from(first)).copied().unwrap_or(0);
    for ((to, plane), number) in to.planes.iter_mut().zip(whole.planes).zip(0..3) {
        let from = [whole.before, whole.golden].map(|own| own?.planes.get(number));
        for row in 0..=plane.high {
            if whole.stop.load(Ordering::Relaxed) {
                return Err(Error::Stopped);
            }
            let blocks = plane.from.wrapping_add(row.wrapping_mul(plane.wide));
            if row < plane.high {
                blocks_of(to, read, (whole.setup, front.degrees), (*plane, number, row), from);
            }
            // Edges a row behind, as those of a row go on into the next.
            if let Some(under) = row.checked_sub(1)
                && smooth > 0
            {
                let sources = |from: usize| read.sources.get(from..).unwrap_or_default();
                let own = sources(blocks.wrapping_sub(plane.wide));
                let above = if row < plane.high { sources(blocks) } else { &[] };
                edges(to, (own, above), under, smooth);
            }
        }
    }
    Ok(())
}

/// A row of blocks.
fn blocks_of(
    to: &mut Plane,
    read: &mut Read,
    (setup, degrees): (&Setup, [u8; 3]),
    (plane, number, row): (layout::Plane, usize, usize),
    [before, golden]: [Option<&Plane>; 2],
) {
    let from = plane.from.wrapping_add(row.wrapping_mul(plane.wide));
    let end = from.wrapping_add(plane.wide);
    let start = row.wrapping_mul(8).wrapping_mul(to.wide);
    let long = to.wide.wrapping_mul(8);
    let Some(samples) = to.samples.get_mut(start..start.wrapping_add(long)) else { return };
    // All as it was: then what is told of it goes on top.
    let was = before.and_then(|own| own.samples.get(start..start.wrapping_add(long)));
    match was {
        Some(was) if was.len() == samples.len() => samples.copy_from_slice(was),
        _ => samples.fill(MIDDLE),
    }
    let Some(sources) = read.sources.get(from..end) else { return };
    let Some(moves) = read.moves.get(from..end) else { return };
    let kinds = read.degrees.get(from..end).unwrap_or_default();
    let counts = read.counts.get(from..end).unwrap_or_default();
    let Some(levels) = read.levels.get_mut(from..end) else { return };
    let told = sources.iter().zip(moves).zip(kinds.iter().zip(counts)).zip(levels);
    for ((((source, place), (kind, count)), levels), column) in told.zip(0usize..) {
        if *source == STAYS {
            continue;
        }
        let is_made_of_others = *source != ALONE;
        let at = (column.wrapping_mul(8), row.wrapping_mul(8));
        let guess = if is_made_of_others {
            let from = if *source == GOLDEN { golden } else { before };
            from.map_or([[MIDDLE; 8]; 8], |own| guessed(own, at, *place, plane.halves))
        } else {
            [[MIDDLE; 8]; 8]
        };
        let more = if *count < 2 {
            let by = setup.table(number, is_made_of_others, degrees[0])[0];
            let own = i32::from(levels[0]).wrapping_mul(by.into()).wrapping_add(15);
            [[low(own.wrapping_shr(5)); 8]; 8]
        } else {
            let degree = degrees.get(usize::from(*kind)).copied().unwrap_or(0);
            let mut table = *setup.table(number, is_made_of_others, degree);
            table[0] = setup.table(number, is_made_of_others, degrees[0])[0];
            turned(levels, &table)
        };
        *levels = [0; 64];
        for ((line, guess), more) in samples.chunks_mut(to.wide.max(1)).zip(&guess).zip(&more) {
            let line = line.get_mut(at.0..).and_then(<[u8]>::first_chunk_mut::<8>);
            let Some(line) = line else { continue };
            for ((to, guess), more) in line.iter_mut().zip(guess).zip(more) {
                let own = i16::from(*guess).saturating_add(*more);
                *to = u8::try_from(own.clamp(0, 255)).unwrap_or(0);
            }
        }
    }
}

/// What a block is taken to be by another frame: a copy, or the mean of two that are a sample apart (7.9.1).
#[inline]
fn guessed(
    from: &Plane,
    (column, row): (usize, usize),
    own: Move,
    halves: (bool, bool),
) -> [[u8; 8]; 8] {
    let axis = |at: usize, own: i8, is_half: bool| -> [isize; 2] {
        let at = isize::try_from(at).unwrap_or(0);
        let (whole, rest) = if is_half { (own / 4, own % 4) } else { (own / 2, own % 2) };
        let more = rest.signum();
        let first = at.wrapping_add(whole.into());
        [first, first.wrapping_add(more.into())]
    };
    let (x, y) = (axis(column, own[0], halves.0), axis(row, own[1], halves.1));
    let mut one = from.block(x[0], y[0]);
    if x[0] != x[1] || y[0] != y[1] {
        let other = from.block(x[1], y[1]);
        for (to, other) in one.as_flattened_mut().iter_mut().zip(other.as_flattened()) {
            let sum = u16::from(*to).wrapping_add((*other).into());
            *to = u8::try_from(sum.wrapping_shr(1)).unwrap_or(0);
        }
    }
    one
}

/// How much two samples beside an edge are brought together, by the two to each side of it.
#[inline]
fn step(own: [u8; 4], most: i16) -> [u8; 2] {
    let [a, b, c, d] = own.map(i16::from);
    let far = a.wrapping_sub(d).wrapping_add(c.wrapping_sub(b).wrapping_mul(3));
    let far = far.wrapping_add(4).wrapping_shr(3);
    // (As much as they are apart, up to a limit; from there on less again, as it is then no fault but the picture.)
    let size = far.wrapping_abs();
    let size = size.min(most.wrapping_mul(2).wrapping_sub(size).max(0));
    let by = if far < 0 { size.wrapping_neg() } else { size };
    [b.wrapping_add(by), c.wrapping_sub(by)].map(|own| u8::try_from(own.clamp(0, 255)).unwrap_or(0))
}

/// Smooths the edges of a row of blocks: those to the left and below of each of which something was told; and to the right and above where nothing was
/// told of the one there, as that would do it itself.
fn edges(to: &mut Plane, (own, above): (&[u8], &[u8]), row: usize, most: i16) {
    let wide = to.wide;
    let start = row.wrapping_mul(8).wrapping_mul(wide);
    let blocks = wide / 8;
    for (column, source) in (0..blocks).zip(own) {
        if *source == STAYS {
            continue;
        }
        let at = start.wrapping_add(column.wrapping_mul(8));
        if column > 0 {
            across(to, at.wrapping_sub(2), most);
        }
        if row > 0 {
            upwards(to, at.wrapping_sub(wide.wrapping_mul(2)), most);
        }
        if column.wrapping_add(1) < blocks && own.get(column.wrapping_add(1)) == Some(&STAYS) {
            across(to, at.wrapping_add(6), most);
        }
        if above.get(column) == Some(&STAYS) {
            upwards(to, at.wrapping_add(wide.wrapping_mul(6)), most);
        }
    }
}

/// An edge between columns, from two samples before it.
fn across(to: &mut Plane, at: usize, most: i16) {
    let rows = to.samples.get_mut(at..).unwrap_or_default().chunks_mut(to.wide.max(1));
    for line in rows.take(8) {
        if let Some(line) = line.first_chunk_mut::<4>() {
            [line[1], line[2]] = step(*line, most);
        }
    }
}

/// One between rows, from two rows below it.
fn upwards(to: &mut Plane, at: usize, most: i16) {
    let rows = to.samples.get(at..).unwrap_or_default();
    let mut four = [[0u8; 8]; 4];
    for (to, line) in four.iter_mut().zip(rows.chunks(to.wide.max(1))) {
        *to = line.first_chunk().copied().unwrap_or(*to);
    }
    let [one, mut two, mut three, four] = four;
    for (((one, two), three), four) in one.iter().zip(&mut two).zip(&mut three).zip(four) {
        [*two, *three] = step([*one, *two, *three, four], most);
    }
    let rows = to.samples.get_mut(at..).unwrap_or_default().chunks_mut(to.wide.max(1));
    for (line, own) in rows.skip(1).zip([two, three]) {
        if let Some(line) = line.first_chunk_mut::<8>() {
            *line = own;
        }
    }
}
