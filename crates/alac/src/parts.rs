//! What is stored of a channel: how much each sample is off its prediction, and how it is predicted.

use crate::bits::{Bits, ONES};

/// How the numbers are stored, as the file says for all frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Pace {
    /// How fast the mean follows what is read, in 512ths (times a factor of each channel, in quarters).
    pub(crate) follow: u32,
    /// What the mean is at the start.
    pub(crate) start: u32,
    /// The most low bits that a number has.
    pub(crate) low: u32,
}

/// The mean is held in 512ths.
const PART: u32 = 9;
/// The mean is no more than this after a number that is more.
const MOST: u32 = 0xFFFF;

/// Reads how much each sample is off, each a number whose length hangs on the mean of those before it. `depth` is how many bits one has that is too
/// large for that. `None` if there is less than that, or more.
pub(crate) fn read(bits: &mut Bits<'_>, pace: Pace, depth: u32, to: &mut [i32]) -> Option<()> {
    let mut mean = pace.start;
    // After a run of zeros the next is not 0, so that it is stored as one less.
    let mut more = 0u32;
    let mut rest = to.iter_mut();
    while let Some(slot) = rest.next() {
        let low = mean.wrapping_shr(PART).wrapping_add(3).ilog2().min(pace.low);
        let own = number(bits, low, u32::MAX, depth);
        let all = own.wrapping_add(more);
        // (Its lowest bit is its sign.)
        *slot = all.wrapping_shr(1).cast_signed() ^ (all & 1).cast_signed().wrapping_neg();
        mean = pace
            .follow
            .wrapping_mul(all)
            .wrapping_add(mean)
            .wrapping_sub(pace.follow.wrapping_mul(mean).wrapping_shr(PART));
        if own > MOST {
            mean = MOST;
        }
        more = 0;
        if mean < 128 && rest.len() > 0 {
            // So low a mean: how many zeros come next.
            let low = mean
                .leading_zeros()
                .wrapping_sub(24)
                .wrapping_add(mean.wrapping_add(16).wrapping_shr(6));
            let mask = 1u32.wrapping_shl(pace.low).wrapping_sub(1);
            let count = number(bits, low, mask, 16);
            let count = usize::try_from(count).ok()?;
            for _ in 0..count {
                *rest.next()? = 0;
            }
            more = u32::from(count < 65535);
            mean = 0;
        }
        if bits.is_over() {
            return None;
        }
    }
    Some(())
}

/// One number: ones, each of which is worth all that `low` bits can say (as far as `mask` has them), and those bits. (Two of what they can say are
/// one bit shorter.) After nine ones comes the number as it is, in `long` bits.
#[inline]
fn number(bits: &mut Bits<'_>, low: u32, mask: u32, long: u32) -> u32 {
    let ones = bits.ones();
    if ones == ONES {
        return bits.get(long);
    }
    let each = 1u32.wrapping_shl(low).wrapping_sub(1) & mask;
    let high = ones.wrapping_mul(each);
    if low < 2 && mask == u32::MAX {
        return ones;
    }
    let own = u32::try_from(bits.peek(low)).unwrap_or(0);
    if own < 2 {
        bits.skip(usize::try_from(low.wrapping_sub(1)).unwrap_or(0));
        return high;
    }
    bits.skip(usize::try_from(low).unwrap_or(0));
    high.wrapping_add(own).wrapping_sub(1)
}

/// The most samples that one is predicted from, but for one of a kind of its own: [`EACH`].
pub(crate) const ORDER: usize = 32;
/// Each is only how much it is off the last.
pub(crate) const EACH: usize = 31;

/// How a channel is predicted.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Guess {
    /// It is stored as how much each is off the last, and that is what is predicted.
    pub(crate) is_twice: bool,
    pub(crate) shift: u32,
    pub(crate) order: usize,
    /// How much each sample before it counts, the last one last.
    pub(crate) by: [i16; ORDER],
}

/// A number of so many bits with its sign, of which only the lowest are right.
#[inline]
fn cut(own: i32, up: u32) -> i32 {
    own.wrapping_shl(up).wrapping_shr(up)
}

/// Makes samples of `depth` bits of how much each is off.
pub(crate) fn guess(own: &Guess, depth: u32, all: &mut [i32]) {
    let up = 32u32.saturating_sub(depth);
    if own.is_twice {
        each(all, up);
    }
    match own.order {
        0 => {}
        EACH => each(all, up),
        4 => follow::<4>(own, up, all),
        8 => follow::<8>(own, up, all),
        _ => any(own, up, all),
    }
}

fn each(all: &mut [i32], up: u32) {
    let mut last = None;
    for own in all {
        let now = last.map_or(*own, |last| cut(own.wrapping_add(last), up));
        *own = now;
        last = Some(now);
    }
}

/// Of `N` before it, as most are.
fn follow<const N: usize>(guess: &Guess, up: u32, all: &mut [i32]) {
    let Some(first) = all.get_mut(..N.saturating_add(1).min(all.len())) else { return };
    each(first, up);
    let Some((own, rest)) = all.split_first_chunk_mut::<N>() else { return };
    let mut by = [0i16; N];
    for (to, own) in by.iter_mut().zip(guess.by.iter().skip(ORDER.saturating_sub(N))) {
        *to = *own;
    }
    // (The oldest is what the others are counted from.)
    let mut top = own.first().copied().unwrap_or(0);
    let mut past = *own;
    past.rotate_left(1);
    let mut rest = rest.iter_mut();
    let Some(first) = rest.next() else { return };
    if let Some(slot) = past.last_mut() {
        *slot = *first;
    }
    for own in rest {
        *own = step(&mut by, &past, top, guess.shift, up, *own);
        top = past.first().copied().unwrap_or(0);
        past.rotate_left(1);
        if let Some(slot) = past.last_mut() {
            *slot = *own;
        }
    }
}

/// Of any number before it.
fn any(guess: &Guess, up: u32, all: &mut [i32]) {
    let order = guess.order;
    let Some(first) = all.get_mut(..order.saturating_add(1).min(all.len())) else { return };
    each(first, up);
    let mut by = guess.by;
    let Some(by) = by.get_mut(ORDER.saturating_sub(order)..) else { return };
    for at in order.saturating_add(1)..all.len() {
        let Some((past, [own, ..])) = all.split_at_mut_checked(at) else { return };
        let from = past.len().saturating_sub(order).saturating_sub(1);
        let Some([top, past @ ..]) = past.get(from..) else { return };
        *own = step(by, past, *top, guess.shift, up, *own);
    }
}

/// One sample from those before it, after which each of these counts a little more or less.
#[inline]
fn step(by: &mut [i16], past: &[i32], top: i32, shift: u32, up: u32, left: i32) -> i32 {
    let sum = by.iter().zip(past).fold(0i32, |sum, (by, own)| {
        sum.wrapping_add(i32::from(*by).wrapping_mul(own.wrapping_sub(top)))
    });
    let half = 1i32.wrapping_shl(shift).wrapping_shr(1);
    let guess = top.wrapping_add(sum.wrapping_add(half).wrapping_shr(shift));
    if left != 0 {
        let way = left.signum();
        let mut rest = left;
        for ((by, own), weight) in by.iter_mut().zip(past).zip(1i32..=32) {
            let off = top.wrapping_sub(*own);
            let sign = off.signum().wrapping_mul(way);
            *by = by.wrapping_sub(i16::try_from(sign).unwrap_or(0));
            rest =
                rest.wrapping_sub(weight.wrapping_mul(sign.wrapping_mul(off).wrapping_shr(shift)));
            if rest.wrapping_mul(way) <= 0 {
                break;
            }
        }
    }
    cut(left.wrapping_add(guess), up)
}
