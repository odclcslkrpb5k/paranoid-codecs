//! Which group of slices each macroblock of a picture is in (§8.2.2).

use crate::header::{Lines, Slice};
use crate::sets::{Groups, Sequence};
use crate::split;
use crate::{Error, many};

/// The group of each macroblock, or of each pair of them that may be of a field each; `None` if there is one only.
pub(crate) fn groups(
    own: &Groups,
    sequence: &Sequence,
    slice: &Slice,
) -> Result<Option<Vec<u8>>, Error> {
    let size = |own: u32| usize::try_from(own).unwrap_or(0);
    let across = size(sequence.across).max(1);
    let rows = size(sequence.down);
    let units = if sequence.is_whole { rows } else { rows.wrapping_div(2) };
    let count = across.saturating_mul(units);
    if *own == Groups::One {
        return Ok(None);
    }
    let all = units_of(own, (across, units), size(slice.growth).min(count))?;
    // What is told is of two rows, where there are fields: of a picture that is not of one, both are so.
    if sequence.is_whole || sequence.is_mixed || slice.lines != Lines::All {
        return Ok(Some(all));
    }
    let mut each = many(count.saturating_mul(2), 0u8)?;
    for (two, row) in each.chunks_mut(across.saturating_mul(2)).zip(all.chunks(across)) {
        for (to, from) in two.iter_mut().zip(row.iter().chain(row)) {
            *to = *from;
        }
    }
    Ok(Some(each))
}

fn units_of(own: &Groups, (across, down): (usize, usize), grown: usize) -> Result<Vec<u8>, Error> {
    let count = across.saturating_mul(down);
    let mut all = many(count, 0u8)?;
    let place = |at: usize| split(at, across);
    match own {
        Groups::One => {}
        Groups::Turns { runs, count } => {
            let mut rest = &mut all[..];
            while !rest.is_empty() {
                for (run, group) in runs.iter().take(*count).zip(0u8..) {
                    let long = usize::try_from(*run).unwrap_or(1).max(1).min(rest.len());
                    let (now, after) = rest.split_at_mut_checked(long).unwrap_or_default();
                    now.fill(group);
                    rest = after;
                }
            }
        }
        Groups::Scattered { count } => {
            let count = usize::try_from(*count).unwrap_or(1).max(1);
            for (to, at) in all.iter_mut().zip(0..) {
                let (x, y) = place(at);
                let own = y.wrapping_mul(count).wrapping_div(2).wrapping_add(x);
                *to = u8::try_from(split(own, count).0).unwrap_or(0);
            }
        }
        Groups::Squares { corners, count } => {
            let last = count.saturating_sub(1);
            all.fill(u8::try_from(last).unwrap_or(0));
            for ((from, to), group) in corners.iter().zip(0u8..8).take(last).rev() {
                let corner = |own: u32| place(usize::try_from(own).unwrap_or(0));
                let (first, second) = (corner(*from), corner(*to));
                for (own, at) in all.iter_mut().zip(0..) {
                    let (x, y) = place(at);
                    if (first.0..=second.0).contains(&x) && (first.1..=second.1).contains(&y) {
                        *own = group;
                    }
                }
            }
        }
        Groups::Growing { how: 3, is_back, .. } => grow((across, down), grown, *is_back, &mut all),
        Groups::Growing { how, is_back, .. } => {
            let (first, other) =
                if *is_back { (count.saturating_sub(grown), 1) } else { (grown, 0) };
            for (own, at) in all.iter_mut().zip(0usize..) {
                let (x, y) = place(at);
                // (By rows, or by columns.)
                let turn = if *how == 4 { at } else { x.wrapping_mul(down).wrapping_add(y) };
                *own = if turn < first { other } else { 1u8.wrapping_sub(other) };
            }
        }
        Groups::Each(own) => {
            for (to, from) in all.iter_mut().zip(own) {
                *to = *from;
            }
        }
    }
    Ok(all)
}

/// A box that grows from the middle, round and round (§8.2.2.4).
fn grow((across, down): (usize, usize), grown: usize, is_back: bool, all: &mut [u8]) {
    all.fill(1);
    let signed = |own: usize| i64::try_from(own).unwrap_or(0);
    let (wide, high) = (signed(across), signed(down));
    let back = i64::from(is_back);
    let (mut x, mut y) =
        (wide.wrapping_sub(back).wrapping_shr(1), high.wrapping_sub(back).wrapping_shr(1));
    let (mut left, mut right, mut top, mut bottom) = (x, x, y, y);
    let (mut over, mut down) = (back.wrapping_sub(1), back);
    let turn = back.wrapping_mul(2).wrapping_sub(1);
    let mut left_over = grown;
    // (Each turn is of one unit; those that were there before are not counted, of which there are no more than so many.)
    for _ in 0..all.len().saturating_mul(4) {
        if left_over == 0 {
            return;
        }
        let at = y.wrapping_mul(wide).wrapping_add(x);
        if let Some(own) = usize::try_from(at).ok().and_then(|at| all.get_mut(at))
            && *own == 1
        {
            *own = 0;
            left_over = left_over.wrapping_sub(1);
        }
        if over == -1 && x == left {
            left = left.wrapping_sub(1).max(0);
            x = left;
            (over, down) = (0, turn);
        } else if over == 1 && x == right {
            right = right.wrapping_add(1).min(wide.wrapping_sub(1));
            x = right;
            (over, down) = (0, turn.wrapping_neg());
        } else if down == -1 && y == top {
            top = top.wrapping_sub(1).max(0);
            y = top;
            (over, down) = (turn.wrapping_neg(), 0);
        } else if down == 1 && y == bottom {
            bottom = bottom.wrapping_add(1).min(high.wrapping_sub(1));
            y = bottom;
            (over, down) = (turn, 0);
        } else {
            x = x.wrapping_add(over);
            y = y.wrapping_add(down);
        }
    }
}
