//! Samples that are guessed from those above and to the left (12).

use crate::at;
use crate::squares::{
    DOWN_EAST, DOWN_LEFT, DOWN_RIGHT, Guess, LEFT_DOWN, RIGHT_DOWN, SMALL_ABOVE, SMALL_LEFT,
    SMALL_MEAN, SMALL_SLOPE,
};

/// Samples of a line while a square is made: some that are left of it, itself, and some after it.
pub(crate) const LINE: usize = 32;
/// Where the square begins in it.
pub(crate) const START: usize = 8;
/// A line above a square of light, and its own.
pub(crate) const LIGHT_LINES: usize = 17;
/// The same of a colour.
pub(crate) const COLOUR_LINES: usize = 9;
/// What there is above a frame, and to the left of one (12.2).
pub(crate) const ABOVE: u8 = 127;
pub(crate) const BEFORE: u8 = 129;

pub(crate) fn held(own: i16) -> u8 {
    own.clamp(0, 255).to_le_bytes()[0]
}

/// `N` samples of a line, from the square's first or so many after it.
fn some<const N: usize>(line: &[u8; LINE], from: usize) -> [u8; N] {
    let own = line.get(START.wrapping_add(from)..).and_then(<[u8]>::first_chunk::<N>);
    own.copied().unwrap_or([0; N])
}

fn put<const N: usize>(line: &mut [u8; LINE], from: usize, own: [u8; N]) {
    let to = line.get_mut(START.wrapping_add(from)..).and_then(<[u8]>::first_chunk_mut::<N>);
    if let Some(to) = to {
        *to = own;
    }
}

/// Guesses a square of `N` by `N`. The first line is the one above. `is_there` says whether the frame goes on above it, and to the left.
pub(crate) fn guess<const N: usize>(
    lines: &mut [[u8; LINE]],
    guess: Guess,
    is_there: (bool, bool),
) {
    let Some((first, own)) = lines.split_first_mut() else { return };
    let above: [u8; N] = some(first, 0);
    let corner = i16::from(first[START - 1]);
    let sum = |all: &[u8; N]| all.iter().fold(0u32, |sum, own| sum.wrapping_add((*own).into()));
    let mut mean = 128;
    if guess == Guess::Mean {
        let mut left = [0u8; N];
        for (to, line) in left.iter_mut().zip(&*own) {
            *to = line[START - 1];
        }
        let bits = N.trailing_zeros();
        let (all, bits) = match is_there {
            (true, true) => (sum(&above).wrapping_add(sum(&left)), bits.wrapping_add(1)),
            (true, false) => (sum(&above), bits),
            (false, true) => (sum(&left), bits),
            // (As if all were 128.)
            (false, false) => (256, 1),
        };
        let half = 1u32.wrapping_shl(bits).wrapping_shr(1);
        mean = all.wrapping_add(half).wrapping_shr(bits).to_le_bytes()[0];
    }
    for line in own.iter_mut().take(N) {
        let left = line[START - 1];
        let row = match guess {
            Guess::Mean => [mean; N],
            Guess::Above => above,
            Guess::Left => [left; N],
            Guess::Slope => {
                let more = i16::from(left).wrapping_sub(corner);
                above.map(|own| held(i16::from(own).wrapping_add(more)))
            }
        };
        put(line, 0, row);
    }
}

/// Guesses the small block that begins so many samples from the square's first, and so many lines (12.3). What is above and to the right of it has to be there.
#[expect(clippy::too_many_lines, reason = "ten kinds, each a few lines")]
pub(crate) fn guess_small(
    lines: &mut [[u8; LINE]; LIGHT_LINES],
    (col, row): (usize, usize),
    guess: u8,
) {
    let Some(lines) = lines.get_mut(row..).and_then(<[_]>::first_chunk_mut::<5>) else { return };
    let [a0, a1, a2, a3, a4, a5, a6, a7] = some(&lines[0], col);
    let [corner, l0, l1, l2, l3] =
        lines.each_ref().map(|line| at(line, col.wrapping_add(START - 1)));
    let two = |a: u8, b: u8| {
        let sum = u16::from(a).wrapping_add(u16::from(b)).wrapping_add(1);
        sum.wrapping_shr(1).to_le_bytes()[0]
    };
    let three = |a: u8, b: u8, c: u8| {
        let ends = u16::from(a).wrapping_add(u16::from(c)).wrapping_add(2);
        let sum = u16::from(b).wrapping_mul(2).wrapping_add(ends);
        sum.wrapping_shr(2).to_le_bytes()[0]
    };
    let block: [[u8; 4]; 4] = match guess {
        SMALL_MEAN => {
            let sum = [a0, a1, a2, a3, l0, l1, l2, l3]
                .iter()
                .fold(4u16, |sum, &own| sum.wrapping_add(own.into()));
            [[sum.wrapping_shr(3).to_le_bytes()[0]; 4]; 4]
        }
        SMALL_SLOPE => [l0, l1, l2, l3].map(|left| {
            let more = i16::from(left).wrapping_sub(i16::from(corner));
            [a0, a1, a2, a3].map(|above| held(i16::from(above).wrapping_add(more)))
        }),
        SMALL_ABOVE => {
            [[three(corner, a0, a1), three(a0, a1, a2), three(a1, a2, a3), three(a2, a3, a4)]; 4]
        }
        SMALL_LEFT => [
            [three(corner, l0, l1); 4],
            [three(l0, l1, l2); 4],
            [three(l1, l2, l3); 4],
            [three(l2, l3, l3); 4],
        ],
        DOWN_LEFT => {
            let v = [
                three(a0, a1, a2),
                three(a1, a2, a3),
                three(a2, a3, a4),
                three(a3, a4, a5),
                three(a4, a5, a6),
                three(a5, a6, a7),
                three(a6, a7, a7),
            ];
            [
                [v[0], v[1], v[2], v[3]],
                [v[1], v[2], v[3], v[4]],
                [v[2], v[3], v[4], v[5]],
                [v[3], v[4], v[5], v[6]],
            ]
        }
        DOWN_RIGHT => {
            let v = [
                three(l3, l2, l1),
                three(l2, l1, l0),
                three(l1, l0, corner),
                three(l0, corner, a0),
                three(corner, a0, a1),
                three(a0, a1, a2),
                three(a1, a2, a3),
            ];
            [
                [v[3], v[4], v[5], v[6]],
                [v[2], v[3], v[4], v[5]],
                [v[1], v[2], v[3], v[4]],
                [v[0], v[1], v[2], v[3]],
            ]
        }
        RIGHT_DOWN => {
            let (first, second) = (
                [two(corner, a0), two(a0, a1), two(a1, a2), two(a2, a3)],
                [
                    three(l0, corner, a0),
                    three(corner, a0, a1),
                    three(a0, a1, a2),
                    three(a1, a2, a3),
                ],
            );
            [
                first,
                second,
                [three(l1, l0, corner), first[0], first[1], first[2]],
                [three(l2, l1, l0), second[0], second[1], second[2]],
            ]
        }
        LEFT_DOWN => {
            let (first, second) = (
                [two(a0, a1), two(a1, a2), two(a2, a3), two(a3, a4)],
                [three(a0, a1, a2), three(a1, a2, a3), three(a2, a3, a4), three(a3, a4, a5)],
            );
            [
                first,
                second,
                [first[1], first[2], first[3], three(a4, a5, a6)],
                [second[1], second[2], second[3], three(a5, a6, a7)],
            ]
        }
        DOWN_EAST => {
            let v = [
                two(l3, l2),
                three(l3, l2, l1),
                two(l2, l1),
                three(l2, l1, l0),
                two(l1, l0),
                three(l1, l0, corner),
                two(l0, corner),
                three(l0, corner, a0),
                three(corner, a0, a1),
                three(a0, a1, a2),
            ];
            [
                [v[6], v[7], v[8], v[9]],
                [v[4], v[5], v[6], v[7]],
                [v[2], v[3], v[4], v[5]],
                [v[0], v[1], v[2], v[3]],
            ]
        }
        _ => {
            let v = [
                two(l0, l1),
                three(l0, l1, l2),
                two(l1, l2),
                three(l1, l2, l3),
                two(l2, l3),
                three(l2, l3, l3),
            ];
            [[v[0], v[1], v[2], v[3]], [v[2], v[3], v[4], v[5]], [v[4], v[5], l3, l3], [l3; 4]]
        }
    };
    for (line, own) in lines.iter_mut().skip(1).zip(block) {
        put(line, col, own);
    }
}

/// Adds what is left to a small block. The first line is its own.
#[inline]
pub(crate) fn add(lines: &mut [[u8; LINE]], col: usize, more: &[[i16; 4]; 4]) {
    for (line, more) in lines.iter_mut().zip(more) {
        let mut own: [u8; 4] = some(line, col);
        for (own, more) in own.iter_mut().zip(more) {
            *own = held(i16::from(*own).saturating_add(*more));
        }
        put(line, col, own);
    }
}
