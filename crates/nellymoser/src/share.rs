//! How many bits each line has: nobody writes that down, as it follows from how loud the bands are. The louder ones get more, and all
//! together as many as there are.
//!
//! Copied from <https://github.com/ffmpeg/ffmpeg/blob/894da5ca7d742e4429ffb2af534fcda0103ef593/libavcodec/nellymoser.c>, step by step, as each rounds in
//! its own way: its licence is in `tables.rs`.

use crate::LINES;

/// Bits that the lines of half a block have together.
pub(crate) const ALL: i32 = 198;
/// The most of one line.
const MOST: i32 = 6;
/// One part of as many as there are lines, of 2^19: 2^19 / 124.
const PART: i32 = 4228;
const PART_BITS: i32 = 19;
/// So often a level is tried.
const TRIES: u32 = 20;

/// How far a number can be shifted up until its highest bit is the 31st, and what it is then.
fn highest(own: i32) -> (i32, i32) {
    if own == 0 {
        return (31, 0);
    }
    let by = own.unsigned_abs().leading_zeros().saturating_sub(1);
    (i32::try_from(by).unwrap_or(0), own.wrapping_shl(by))
}

/// Shifted up, or down if that is less than 0.
fn shifted(own: i32, by: i32) -> i32 {
    let far = by.unsigned_abs();
    if by > 0 { own.checked_shl(far).unwrap_or(0) } else { own.wrapping_shr(far.min(31)) }
}

/// The lowest 16 bits, with a sign.
fn low(own: i32) -> i32 {
    own.wrapping_shl(16).wrapping_shr(16)
}

/// The bits of a line that is so loud, if those at this level have none.
fn bits(own: i32, shift: i32, level: i32) -> i32 {
    let above = own.wrapping_sub(level);
    let half = above.wrapping_shr(shift.saturating_sub(1).unsigned_abs()).wrapping_add(1);
    half.wrapping_shr(1).clamp(0, MOST)
}

fn sum(all: &[i32; LINES], shift: i32, level: i32) -> i32 {
    all.iter().fold(0i32, |sum, own| sum.wrapping_add(bits(*own, shift, low(level))))
}

/// The bits of each line, by how loud each is.
pub(crate) fn share(loud: &[i32; LINES]) -> [i32; LINES] {
    let most = loud.iter().fold(0, |most, own| (*own).max(most));
    let shift = highest(most).0.saturating_sub(16);
    let mut all = [0i32; LINES];
    let mut total = 0i32;
    for (to, own) in all.iter_mut().zip(loud) {
        // (What is too soft for 16 bits goes round, there as here.)
        *to = low(low(shifted(*own, shift)).wrapping_mul(3).wrapping_shr(2));
        total = total.wrapping_add(*to);
    }
    // From here on a bit is so much.
    let shift = shift.saturating_add(11);
    let (up, high) = highest(total.wrapping_sub(shifted(ALL, shift)));
    let level = PART.wrapping_mul(high.wrapping_shr(16)).wrapping_shr(15);
    // (The mean of what is too much: divided by how many lines there are.)
    let back = shift.wrapping_sub(PART_BITS.wrapping_add(shift).wrapping_add(up).wrapping_sub(31));
    let level = found(&all, shift, shifted(level, back));
    let mut own = all.map(|own| bits(own, shift, level));
    // What is too much is taken from the last.
    let mut left = ALL;
    for own in &mut own {
        *own = (*own).min(left);
        left = left.wrapping_sub(*own);
    }
    own
}

/// The level at which all bits are given away, or nearly so, from one that is near.
fn found(all: &[i32; LINES], shift: i32, first: i32) -> i32 {
    let mut level = first;
    let mut given = sum(all, shift, level);
    if given == ALL {
        return level;
    }
    let mut step = given.wrapping_sub(ALL);
    let mut up = 0i32;
    while step.wrapping_abs() <= 16383 {
        (step, up) = (step.wrapping_mul(2), up.wrapping_add(1));
    }
    let step = step.wrapping_mul(PART).wrapping_shr(15);
    let back = shift.wrapping_sub(PART_BITS.wrapping_add(up).wrapping_sub(15));
    let step = shifted(step, back);
    // By steps, until there are too few where there were too many, or the other way round.
    let mut before = (level, given);
    let mut tries = 1u32;
    while tries < TRIES {
        before = (level, given);
        level = level.wrapping_add(step);
        given = sum(all, shift, level);
        if given.wrapping_sub(ALL).wrapping_mul(before.1.wrapping_sub(ALL)) <= 0 {
            break;
        }
        tries = tries.wrapping_add(1);
    }
    // And then by halves.
    let (mut many, mut few) =
        if given > ALL { ((level, given), before) } else { (before, (level, given)) };
    while given != ALL && tries < TRIES {
        let middle = many.0.wrapping_add(few.0).wrapping_shr(1);
        given = sum(all, shift, middle);
        *(if given > ALL { &mut many } else { &mut few }) = (middle, given);
        tries = tries.wrapping_add(1);
    }
    let far = |own: (i32, i32)| own.1.wrapping_sub(ALL).wrapping_abs();
    if far(many) >= far(few) { few.0 } else { many.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tables::{BANDS, FIRST, NEXT};

    /// So many heads drawn by lot, and what the bits of all their lines make together in the program this was taken from. (For eight of them it gives
    /// out more than there are, and reads what is not of the block: what is too much was taken from the last there as well.)
    const HEADS: (u32, u32) = (20_000, 1_183_215_812);

    #[test]
    fn bits_are_given_out_as_there() {
        let mut lot = 1u32;
        let mut draw = |many: usize| {
            lot = lot.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            usize::try_from(lot >> 16).unwrap() % many
        };
        let mut sum = 0u32;
        for head in 0..HEADS.0 {
            let (mut loud, mut at) = ([0; LINES], 0);
            // (Of some only those that change little.)
            let few = if head % 2 == 0 { 32 } else { 12 };
            let mut own = FIRST[draw(64)];
            for (number, band) in BANDS.iter().enumerate() {
                if number > 0 {
                    own += NEXT[(32 - few) / 2 + draw(few)];
                }
                loud[at..at + band].fill(own);
                at += band;
            }
            let bits = share(&loud);
            assert!(bits.iter().sum::<i32>() <= ALL);
            for own in bits {
                sum = sum.wrapping_mul(31).wrapping_add(own.unsigned_abs());
            }
        }
        assert_eq!(sum, HEADS.1);
    }
}
