//! What a block is guessed to be by one of another frame (11.3 and 11.4).

use crate::at;
use crate::frame::Plane;
use crate::header::{Between, Mean};
use crate::squares::Vector;
use crate::tables::FOUR;

/// How all blocks of a frame are guessed.
#[derive(Clone, Copy)]
pub(crate) struct How {
    pub(crate) between: Between,
    /// How much edges of blocks are smoothed in what is taken, at the most; 0, if they are not.
    pub(crate) smooth: i16,
}

/// A block and what is around it: two samples before, and two after.
type Field = [[u8; 12]; 12];
type Block = [[u8; 8]; 8];

/// How many whole samples a part of a vector has, cut off towards 0.
#[inline]
fn whole(own: i16, is_light: bool) -> i16 {
    if is_light { own / 4 } else { own / 8 }
}

/// A block of a plane, by one that lies `vector` from it: in quarters of a sample, or in eighths for colours. For `step` 2 it has every second row: how many
/// rows of the plane a vector goes down stays the same, but what is between two samples is between two rows of a field.
pub(crate) fn guess(
    from: &Plane,
    (x, y, step): (usize, usize, usize),
    vector: Vector,
    how: &How,
    is_light: bool,
) -> Block {
    let start = |at: usize, by: i16| {
        isize::try_from(at).unwrap_or(0).wrapping_add(whole(by, is_light).into())
    };
    let (x, y) = (start(x, vector[0]), start(y, vector[1]));
    // (How far each goes on after that; and where the next edge between blocks is, if one is within.)
    let rest = vector.map(|own| own & if is_light { 3 } else { 7 });
    let edge = vector.map(|own| usize::try_from(whole(own, is_light) & 7).unwrap_or(0));
    let is_smooth = how.smooth > 0 && edge != [0, 0];
    if rest == [0, 0] && !is_smooth {
        return from.some(x, y, step);
    }
    let mut field: Field =
        from.some(x.wrapping_sub(2), y.wrapping_sub_unsigned(step.wrapping_mul(2)), step);
    if is_smooth {
        smooth(&mut field, edge, how.smooth);
    }
    // (Where a vector goes back, and not by whole samples, the sample before is the first.)
    let first = |rest: i16, by: i16| if rest != 0 && by < 0 { 1usize } else { 2 };
    let begin = (first(rest[0], vector[0]), first(rest[1], vector[1]));
    if rest == [0, 0] {
        return cut(&field, begin);
    }
    let is_four = is_light
        && match how.between.mean {
            Mean::Two => false,
            Mean::Four => true,
            Mean::Either { longest, least } => {
                vector.iter().all(|own| own.wrapping_abs() <= longest)
                    && (least == 0 || differ(&cut(&field, (2, 2))) >= least)
            }
        };
    let [across, down] = rest.map(|own| {
        let eighths =
            usize::try_from(if is_light { own.wrapping_mul(2) } else { own }).unwrap_or(0);
        if is_four {
            at(&at(&FOUR, how.between.sharp.into()), eighths)
        } else {
            let more = i16::try_from(eighths).unwrap_or(0).wrapping_mul(16);
            [0, 128i16.wrapping_sub(more), more, 0]
        }
    });
    // Across, for all rows that are needed to go down; and then down.
    let mut lines = [[0u8; 8]; 12];
    for (to, line) in lines.iter_mut().zip(&field) {
        let own = [0usize, 1, 2, 3].map(|more| {
            let from = begin.0.wrapping_add(more).wrapping_sub(1);
            line.get(from..).and_then(<[u8]>::first_chunk::<8>).copied().unwrap_or_default()
        });
        *to = if rest[0] == 0 { own[1] } else { mixed(&own, across) };
    }
    let mut own = [[0; 8]; 8];
    for (to, row) in own.iter_mut().zip(begin.1..12) {
        let line = |more: usize| at(&lines, row.wrapping_add(more).wrapping_sub(1));
        *to =
            if rest[1] == 0 { line(1) } else { mixed(&[line(0), line(1), line(2), line(3)], down) };
    }
    own
}

/// Eight samples, each of the four around its place.
#[inline]
fn mixed(own: &[[u8; 8]; 4], by: [i16; 4]) -> [u8; 8] {
    let [a, b, c, d] = own;
    let mut to = [0; 8];
    for ((((to, a), b), c), d) in to.iter_mut().zip(a).zip(b).zip(c).zip(d) {
        // (With 16 bits the sum could be too much: 255 times 166.)
        let sum = i32::from(*a)
            .wrapping_mul(by[0].into())
            .wrapping_add(i32::from(*b).wrapping_mul(by[1].into()))
            .wrapping_add(i32::from(*c).wrapping_mul(by[2].into()))
            .wrapping_add(i32::from(*d).wrapping_mul(by[3].into()));
        *to = u8::try_from(sum.wrapping_add(64).wrapping_shr(7).clamp(0, 255)).unwrap_or(0);
    }
    to
}

/// A block out of a field.
#[inline]
fn cut(from: &Field, (x, y): (usize, usize)) -> Block {
    let mut own = [[0; 8]; 8];
    for (to, line) in own.iter_mut().zip(from.iter().skip(y)) {
        *to = line.get(x..).and_then(<[u8]>::first_chunk).copied().unwrap_or(*to);
    }
    own
}

/// How much a block's samples differ, by every second one of every second row.
fn differ(own: &Block) -> i32 {
    let (mut sum, mut squares) = (0i32, 0i32);
    for row in own.iter().step_by(2) {
        for one in row.iter().step_by(2) {
            let one = i32::from(*one);
            sum = sum.wrapping_add(one);
            squares = squares.wrapping_add(one.wrapping_mul(one));
        }
    }
    squares.wrapping_mul(16).wrapping_sub(sum.wrapping_mul(sum)).wrapping_shr(8)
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

/// Smooths the edges within a field, whose block begins so many samples after one.
fn smooth(field: &mut Field, [across, down]: [usize; 2], most: i16) {
    if across > 0 {
        for line in field.iter_mut() {
            let own = line.get_mut(8usize.wrapping_sub(across)..);
            if let Some(own) = own.and_then(<[u8]>::first_chunk_mut::<4>) {
                [own[1], own[2]] = step(*own, most);
            }
        }
    }
    if down > 0
        && let Some(rows) = field.get_mut(8usize.wrapping_sub(down)..)
        && let Some([a, b, c, d]) = rows.first_chunk_mut::<4>()
    {
        for (((a, b), c), d) in a.iter().zip(b).zip(c).zip(d.iter()) {
            [*b, *c] = step([*a, *b, *c, *d], most);
        }
    }
}
