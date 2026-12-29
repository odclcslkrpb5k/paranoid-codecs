//! Frames of version 8.

use crate::codes::{BANDS_8, FINE_8, HIGH_8, LEVELS_8, LINES_8, ONES_8, PARTS_8};
use crate::seven::read;
use crate::sound::{Side, high};
use crate::{BANDS, Decoder, TIMES};
use paranoid_mpa::parts::{Bits, Book, Codes};

/// All codes, in the order of the numbers below.
pub(crate) const BOOKS: &[&[Codes]] =
    &[&PARTS_8, &LEVELS_8, &[BANDS_8], &FINE_8, &[ONES_8, HIGH_8], &LINES_8];
/// Where each begins. Of parts and levels there are two, of how fine bands are as well.
const OF_PARTS: usize = 0;
const OF_LEVELS: usize = 2;
const OF_BANDS: usize = 4;
const OF_FINE: usize = 5;
const OF_ONES: usize = 7;
const OF_HIGH: usize = 8;
/// Fineness 2 has two, 3 and 4 have one, and 5 to 8 have two.
const OF_LINES: usize = 9;

/// One of so many numbers that are all as likely: the first of them have a bit less.
fn among(bits: &mut Bits<'_>, count: u32) -> u32 {
    /// Of 32 things taken 16 at a time there are so many ways. The table of Musepack's own program lacks how many of them have a bit less, so that none
    /// has, and its encoder has the same table.
    const ALL: u32 = 601_080_390;
    let Some(most) = count.checked_sub(1).filter(|own| *own > 0) else { return 0 };
    let long = 32u32.saturating_sub(most.leading_zeros());
    let less = if count == ALL { 0 } else { 1u32.wrapping_shl(long).wrapping_sub(count) };
    let mut own = many(bits, long.saturating_sub(1));
    if own >= less {
        own = (own.wrapping_shl(1) | many(bits, 1)).wrapping_sub(less);
    }
    own
}

/// The number that the next bits are, up to 31 of them.
fn many(bits: &mut Bits<'_>, count: u32) -> u32 {
    let low = count.min(15);
    let mut read = |own: u32| u32::from(bits.read(u8::try_from(own).unwrap_or(0)));
    let high = read(count.saturating_sub(low).min(16));
    high.wrapping_shl(low) | read(low)
}

/// Which of `all` things are taken, as bits, where `count` are: one number for all ways to do that.
fn choice(bits: &mut Bits<'_>, count: u32, all: u32) -> u32 {
    let is_more = count.saturating_mul(2) > all;
    let mut left = u64::from(if is_more { all.saturating_sub(count) } else { count });
    // In how many ways so many things can be taken out of all, and then out of those that are left. (Always a whole number: of what is made of a product, no more
    // than 2^30 times 32.)
    let part = |ways: u64, by: u64, of: u64| ways.saturating_mul(by).checked_div(of).unwrap_or(0);
    let mut ways = (0..left)
        .fold(1, |ways, at| part(ways, u64::from(all).saturating_sub(at), at.saturating_add(1)));
    let mut code = u64::from(among(bits, u32::try_from(ways).unwrap_or(0)));
    let mut own = 0;
    for at in (0..all).rev() {
        if left == 0 {
            break;
        }
        let of = u64::from(at).saturating_add(1);
        let without = part(ways, of.saturating_sub(left), of);
        if code >= without {
            own |= 1u32.wrapping_shl(at);
            code = code.saturating_sub(without);
            ways = part(ways, left, of);
            left = left.saturating_sub(1);
        } else {
            ways = without;
        }
    }
    if is_more { !own } else { own }
}

/// How much a level is above another, of 128 in a ring: with 25 more, as it is told.
fn turned(before: i32, by: i32) -> i32 {
    (before.wrapping_sub(25).wrapping_add(by) & 127).wrapping_sub(6)
}

impl Decoder {
    /// Reads the next frame of a packet. `None` if it makes no sense.
    pub(crate) fn eight(&mut self, bits: &mut Bits<'_>, is_first: bool) -> Option<()> {
        if is_first {
            self.sides.iter_mut().for_each(|own| own.is_told = [false; BANDS]);
            let count = u32::try_from(self.info.bands).ok()?.saturating_add(1);
            self.known = usize::try_from(among(bits, count)).ok()?;
        } else {
            let by = read(&self.books, OF_BANDS, bits)?.unsigned_abs();
            let own = self.known.saturating_add(by.into());
            self.known = if own > BANDS { own.saturating_sub(BANDS + 1) } else { own };
        }
        let used = self.known;
        self.fine(bits, used)?;
        let mut parts = [[0u8; BANDS]; 2];
        for band in 0..used {
            let [one, other] = &self.sides;
            let is_one = *one.fine.get(band)? != 0;
            let is_other = *other.fine.get(band)? != 0;
            if !is_one && !is_other {
                continue;
            }
            let which = OF_PARTS.wrapping_add(usize::from(is_one && is_other));
            let own = read(&self.books, which, bits)?.unsigned_abs();
            let [one, other] = &mut parts;
            *one.get_mut(band)? = if is_other { own.wrapping_shr(2) } else { own };
            *other.get_mut(band)? = own;
        }
        for band in 0..used {
            for (side, parts) in self.sides.iter_mut().zip(&parts) {
                if *side.fine.get(band)? != 0 {
                    levels(side, band, *parts.get(band)?, &self.books, bits)?;
                }
            }
        }
        for band in 0..used {
            for side in &mut self.sides {
                lines(side, band, &self.books, bits, || self.noise.next())?;
            }
        }
        // (Up to a whole byte there may be more, but not after the last of a whole packet.)
        Some(())
    }

    /// Reads how fine bands are, from the highest down, and which of them are sums and differences.
    fn fine(&mut self, bits: &mut Bits<'_>, used: usize) -> Option<()> {
        self.sides.iter_mut().for_each(Side::hush);
        let mut above = [0i8; 2];
        let mut count = 0u32;
        for band in (0..used).rev() {
            let mut is_any = false;
            for (side, above) in self.sides.iter_mut().zip(&mut above) {
                let which = OF_FINE.wrapping_add(usize::from(*above > 2));
                let own = read(&self.books, which, bits)?.saturating_add(*above);
                *above = if own > 15 { own.saturating_sub(17) } else { own };
                *side.fine.get_mut(band)? = *above;
                is_any |= *above != 0;
            }
            count = count.saturating_add(is_any.into());
        }
        self.is_joint = [false; BANDS];
        if self.info.is_joint {
            let taken = among(bits, count.saturating_add(1));
            let mut own = choice(bits, taken, count);
            // (The lowest bit is of the highest band.)
            let [one, other] = &self.sides;
            let bands = self.is_joint.iter_mut().zip(one.fine.iter().zip(&other.fine)).take(used);
            for (to, _) in bands.rev().filter(|(_, (one, other))| **one != 0 || **other != 0) {
                *to = own & 1 == 1;
                own = own.wrapping_shr(1);
            }
        }
        Some(())
    }
}

/// Reads the levels of a band.
fn levels(
    side: &mut Side,
    band: usize,
    parts: u8,
    books: &[Book],
    bits: &mut Bits<'_>,
) -> Option<()> {
    let (levels, is_told) = (side.levels.get_mut(band)?, side.is_told.get_mut(band)?);
    let one = if std::mem::replace(is_told, true) {
        let by = i32::from(read(books, OF_LEVELS.wrapping_add(1), bits)?);
        turned(levels[2], if by == 64 { by.wrapping_add(bits.read(6).into()) } else { by })
    } else {
        i32::from(bits.read(7)).wrapping_sub(6)
    };
    let mut next = |before: i32, is_same: bool| {
        if is_same {
            return Some(before);
        }
        let by = i32::from(read(books, OF_LEVELS, bits)?);
        Some(turned(before, if by == 31 { i32::from(bits.read(6)).wrapping_add(64) } else { by }))
    };
    let two = next(one, parts & 2 != 0)?;
    let three = next(two, parts & 1 != 0)?;
    *levels = [one, two, three];
    Some(())
}

/// Reads the lines of a band.
fn lines(
    side: &mut Side,
    band: usize,
    books: &[Book],
    bits: &mut Bits<'_>,
    mut noise: impl FnMut() -> i16,
) -> Option<()> {
    let (fine, to) = (*side.fine.get(band)?, side.lines.get_mut(band)?);
    // Of what was read last, each time half of it and how much is new; and above what the second table is used, as all is loud.
    let of_loud = |most: u32| (most.wrapping_mul(2), most);
    match fine {
        0 => {}
        1 => {
            for to in to.as_chunks_mut::<{ TIMES / 2 }>().0 {
                let count = read(books, OF_ONES, bits)?.unsigned_abs();
                let own = choice(bits, count.into(), 18);
                for (to, at) in to.iter_mut().rev().zip(0u32..) {
                    *to = i16::from(own.wrapping_shr(at) & 1 == 1);
                }
                for to in to.iter_mut().filter(|own| **own != 0) {
                    *to = if bits.flag() { 1 } else { -1 };
                }
            }
        }
        2 => {
            let (mut last, most) = of_loud(3);
            for to in to.as_chunks_mut::<3>().0 {
                let own = read(books, OF_LINES.wrapping_add((last > most).into()), bits)?;
                let digit = |by: i8| {
                    let own = own.checked_div(by).and_then(|own| own.checked_rem(5)).unwrap_or(0);
                    i16::from(own).wrapping_sub(2)
                };
                *to = [digit(1), digit(5), digit(25)];
                last = to.iter().fold(last.wrapping_shr(1), |sum, own| {
                    sum.wrapping_add(own.unsigned_abs().into())
                });
            }
        }
        3 | 4 => {
            let which = OF_LINES.wrapping_add(usize::from(fine.unsigned_abs()).wrapping_sub(1));
            for to in to.as_chunks_mut::<2>().0 {
                // (Four bits each, the first in the lower ones.)
                let own = i16::from(read(books, which, bits)?);
                *to = [own.wrapping_shl(12).wrapping_shr(12), own.wrapping_shr(4)];
            }
        }
        5..=8 => {
            /// From where on it is loud, for fineness 5 to 8.
            const MOST: [u32; 4] = [1, 3, 4, 8];
            let own = usize::from(fine.unsigned_abs()).wrapping_sub(5);
            let (mut last, most) = of_loud(MOST.get(own).copied().unwrap_or(0));
            let which = OF_LINES.wrapping_add(4).wrapping_add(own.wrapping_mul(2));
            for to in to {
                *to = read(books, which.wrapping_add((last > most).into()), bits)?.into();
                last = last.wrapping_shr(1).wrapping_add(to.unsigned_abs().into());
            }
        }
        9.. => {
            let (count, high) = (fine.unsigned_abs().wrapping_sub(9), high(fine));
            for to in to {
                let own = i32::from(read(books, OF_HIGH, bits)?.cast_unsigned());
                let own = own.wrapping_shl(count.into()) | i32::from(bits.read(count));
                *to = i16::try_from(own.wrapping_sub(high)).unwrap_or(i16::MAX);
            }
        }
        _ => to.iter_mut().for_each(|to| *to = noise()),
    }
    Some(())
}
