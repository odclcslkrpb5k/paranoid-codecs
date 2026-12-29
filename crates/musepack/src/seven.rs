//! Frames of version 7.

use crate::codes::{HEAD, LEVELS, LINES, PARTS};
use crate::sound::{Side, high, more};
use crate::{BANDS, Decoder};
use paranoid_mpa::parts::{Bits, Book, Codes};

/// All codes, in the order of the numbers below.
pub(crate) const BOOKS: &[&[Codes]] = &[&[HEAD, PARTS, LEVELS], &LINES];
/// Where the first three are, and those of lines begin.
const OF_HEAD: usize = 0;
const OF_PARTS: usize = 1;
const OF_LEVELS: usize = 2;
const OF_LINES: usize = 3;

/// The next number of a book, of -128 to 127.
#[inline]
pub(crate) fn read(books: &[Book], which: usize, bits: &mut Bits<'_>) -> Option<i8> {
    Some(books.get(which)?.read(bits).cast_signed())
}

/// A level: how much it is above the one before, or itself.
fn level(books: &[Book], bits: &mut Bits<'_>, before: i32) -> Option<i32> {
    let by = read(books, OF_LEVELS, bits)?;
    Some(if by == 8 { bits.read(6).into() } else { more(before, by.into()) })
}

impl Decoder {
    /// Reads a frame. Its packet has a byte before it that says how many bits of the next are not of it. `None` if it makes no sense.
    pub(crate) fn seven(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        let skip = bits.count(8);
        bits.at = bits.at.saturating_add(skip);
        // (How many bits it has after these.)
        let long = bits.count(10).wrapping_shl(10) | bits.count(10);
        let end = bits.at.saturating_add(long);
        let used = self.finenesses(bits)?;
        let mut parts = [[0u8; BANDS]; 2];
        for band in 0..used {
            for (side, parts) in self.sides.iter().zip(&mut parts) {
                if *side.fine.get(band)? != 0 {
                    *parts.get_mut(band)? = read(&self.books, OF_PARTS, bits)?.unsigned_abs();
                }
            }
        }
        for band in 0..used {
            for (side, parts) in self.sides.iter_mut().zip(&parts) {
                if *side.fine.get(band)? == 0 {
                    continue;
                }
                let (levels, parts) = (side.levels.get_mut(band)?, parts.get(band)?);
                let one = level(&self.books, bits, levels[2])?;
                let two = if parts & 2 == 0 { level(&self.books, bits, one)? } else { one };
                let three = if parts & 1 == 0 { level(&self.books, bits, two)? } else { two };
                *levels = [one, two, three];
            }
        }
        for band in 0..used {
            for side in &mut self.sides {
                lines(side, band, &self.books, bits, || self.noise.next())?;
            }
        }
        (bits.at == end).then_some(())
    }

    /// Reads how fine bands are, and returns how many there are that have something.
    fn finenesses(&mut self, bits: &mut Bits<'_>) -> Option<usize> {
        let mut used = 0;
        let mut before = [None; 2];
        self.sides.iter_mut().for_each(Side::hush);
        for (is_joint, band) in self.is_joint.iter_mut().zip(0usize..).take(self.info.bands) {
            let mut is_any = false;
            for (side, before) in self.sides.iter_mut().zip(&mut before) {
                let by = if before.is_some() { read(&self.books, OF_HEAD, bits)? } else { 4 };
                let own = match *before {
                    Some(before) if by != 4 => by.saturating_add(before),
                    _ => i8::try_from(bits.read(4)).ok()?,
                };
                (-1..=17).contains(&own).then_some(())?;
                *before = Some(own);
                *side.fine.get_mut(band)? = own;
                is_any |= own != 0;
            }
            if is_any {
                *is_joint = self.info.is_joint && bits.flag();
                used = band.saturating_add(1);
            }
        }
        Some(used)
    }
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
    if fine == 0 {
        return Some(());
    }
    if fine < 0 {
        for to in to {
            *to = noise();
        }
        return Some(());
    }
    if fine > 7 {
        let (count, high) = (fine.unsigned_abs().wrapping_sub(1), high(fine));
        for to in to {
            // (Nothing writes the highest of 65536, that would not fit.)
            *to = i16::try_from(i32::from(bits.read(count)).wrapping_sub(high)).unwrap_or(i16::MAX);
        }
        return Some(());
    }
    // (Two tables for each, and one bit that says which.)
    let pair = usize::from(fine.unsigned_abs()).wrapping_sub(1).wrapping_mul(2);
    let which = OF_LINES.wrapping_add(pair).wrapping_add(bits.count(1));
    let digit = |own: i8, by: i8, of: i8, less: i16| {
        i16::from(own.checked_div(by).and_then(|own| own.checked_rem(of)).unwrap_or(0))
            .wrapping_sub(less)
    };
    match fine {
        1 => {
            for to in to.as_chunks_mut::<3>().0 {
                let own = read(books, which, bits)?;
                *to = [digit(own, 1, 3, 1), digit(own, 3, 3, 1), digit(own, 9, 3, 1)];
            }
        }
        2 => {
            for to in to.as_chunks_mut::<2>().0 {
                let own = read(books, which, bits)?;
                *to = [digit(own, 1, 5, 2), digit(own, 5, 5, 2)];
            }
        }
        _ => {
            for to in to {
                *to = read(books, which, bits)?.into();
            }
        }
    }
    Some(())
}
