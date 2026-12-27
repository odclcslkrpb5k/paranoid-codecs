//! Books of codes, and the values that some codes stand for (3).

use crate::bits::Bits;
use crate::{Error, grow, room};

/// Codes of so many bits are found in one step.
const QUICK: u32 = 10;
/// The longest code.
const LONGEST: usize = 32;
/// The first bits of a book (`codebook sync pattern`): "BCV".
const NAME: u32 = 0x0056_4342;

/// A code: what it stands for, and how many bits it has. None has no bits.
type Code = (u32, u8);

#[derive(Clone, Debug)]
pub(crate) struct Book {
    /// How many values a code stands for.
    pub(crate) wide: usize,
    /// How many codes there may be, used or not.
    pub(crate) count: usize,
    /// By the next bits: the code, if it is no longer than these.
    quick: Vec<Code>,
    /// All codes, in the order of what they are if their first bit is the highest.
    starts: Vec<u32>,
    codes: Vec<Code>,
    /// The values of all codes, one after the other; or nothing.
    values: Vec<f32>,
}

/// What stands for a number with 21 bits, a sign, and by how much it is moved (`float32_unpack`).
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
fn unpack(own: u32) -> f32 {
    /// Bits of the number, and by how much the exponent is more than it is to be.
    const BITS: u32 = 21;
    const MORE: i32 = 788;
    let number = f64::from(own & 1u32.wrapping_shl(BITS).wrapping_sub(1));
    let by = (own.wrapping_shr(BITS) & 0x3ff).cast_signed().wrapping_sub(MORE);
    let own = if own >> 31 == 1 { -number } else { number };
    (own * 2f64.powi(by)) as f32
}

/// The largest number that is no more than `count` if it is multiplied by itself so many times (`lookup1_values`).
fn root(count: usize, times: usize) -> usize {
    let times = u32::try_from(times).unwrap_or(u32::MAX);
    let (mut low, mut high) = (0usize, count.saturating_add(1));
    while high.saturating_sub(low) > 1 {
        let middle = low.midpoint(high);
        if middle.checked_pow(times).is_some_and(|own| own <= count) {
            low = middle;
        } else {
            high = middle;
        }
    }
    low
}

/// How long each code is; 0 is not used.
fn lengths(bits: &mut Bits<'_>, count: usize) -> Result<Vec<u8>, Error> {
    let mut own = Vec::new();
    grow(&mut own, count, 0u8)?;
    let long = |bits: &mut Bits<'_>| u8::try_from(bits.get(5)).unwrap_or(0).wrapping_add(1);
    if bits.flag() {
        let mut rest = own.as_mut_slice();
        let mut now = long(bits);
        while !rest.is_empty() {
            let count = bits.place(crate::bits::length(rest.len()));
            if usize::from(now) > LONGEST || bits.is_over() {
                return Err(Error::Unknown);
            }
            let (these, after) = rest.split_at_mut_checked(count).ok_or(Error::Unknown)?;
            these.fill(now);
            rest = after;
            now = now.wrapping_add(1);
        }
    } else {
        let is_sparse = bits.flag();
        for own in &mut own {
            if !is_sparse || bits.flag() {
                *own = long(bits);
            }
        }
    }
    Ok(own)
}

/// Gives each code the lowest number that is left (3.2.1). They have to be all that there can be, but for one code alone.
fn numbers(lengths: &[u8], mut each: impl FnMut(u32, Code)) -> Result<(), Error> {
    // What is left: never more than one of each length, the longest of which is the lowest.
    let mut left = [None; LONGEST + 1];
    left[0] = Some(0u32);
    let mut count = 0usize;
    let mut last = 0u8;
    for (own, entry) in lengths.iter().zip(0..u32::MAX) {
        if *own == 0 {
            continue;
        }
        (count, last) = (count.saturating_add(1), *own);
        let some = left.get_mut(..=usize::from(*own)).unwrap_or_default();
        let (from, start) = some
            .iter()
            .zip(0..u8::MAX)
            .filter_map(|(own, at)| own.map(|own| (at, own)))
            .fold(None, |_, own| Some(own))
            .ok_or(Error::Unknown)?;
        for (slot, at) in some.iter_mut().zip(0..u8::MAX) {
            if at == from {
                *slot = None;
            } else if at > from {
                *slot = Some(start.wrapping_add(1u32.wrapping_shl(32u32.wrapping_sub(at.into()))));
            }
        }
        each(start, (entry, *own));
    }
    let is_whole = left.iter().all(Option::is_none);
    if is_whole || count == 0 || (count == 1 && last == 1) { Ok(()) } else { Err(Error::Unknown) }
}

impl Book {
    /// Reads one; `left` is how many values all books together may still have.
    pub(crate) fn read(bits: &mut Bits<'_>, left: &mut usize) -> Result<Self, Error> {
        if bits.get(24) != NAME {
            return Err(Error::Unknown);
        }
        let (wide, count) = (bits.place(16), bits.place(24));
        let all = wide.saturating_mul(count);
        if wide == 0 {
            return Err(Error::Unknown);
        }
        *left = left.checked_sub(all).ok_or(Error::TooLarge)?;
        let lengths = lengths(bits, count)?;
        let mut own = Self {
            wide,
            count,
            quick: Vec::new(),
            starts: Vec::new(),
            codes: Vec::new(),
            values: Vec::new(),
        };
        own.set(&lengths)?;
        own.values(bits, all)?;
        if bits.is_over() { Err(Error::Unknown) } else { Ok(own) }
    }

    fn set(&mut self, lengths: &[u8]) -> Result<(), Error> {
        let used = lengths.iter().fold(0usize, |all, own| all.wrapping_add(usize::from(*own > 0)));
        let mut sorted = Vec::new();
        room(&mut sorted, used)?;
        numbers(lengths, |start, code| sorted.push((start, code)))?;
        sorted.sort_unstable_by_key(|own| own.0);
        room(&mut self.starts, used)?;
        self.starts.extend(sorted.iter().map(|own| own.0));
        room(&mut self.codes, used)?;
        self.codes.extend(sorted.iter().map(|own| own.1));
        grow(&mut self.quick, 1usize.wrapping_shl(QUICK), (0, 0))?;
        for (start, code) in &sorted {
            let long = u32::from(code.1);
            if long <= QUICK {
                let first = usize::try_from(start.reverse_bits()).unwrap_or(usize::MAX);
                let every = 1usize.wrapping_shl(long);
                for to in self.quick.iter_mut().skip(first).step_by(every.max(1)) {
                    *to = *code;
                }
            }
        }
        // (One code alone is meant with either bit.)
        if let [one] = self.codes.as_slice() {
            self.quick.fill(*one);
        }
        Ok(())
    }

    fn values(&mut self, bits: &mut Bits<'_>, all: usize) -> Result<(), Error> {
        let kind = bits.get(4);
        if kind == 0 {
            return Ok(());
        }
        let (least, step) = (unpack(bits.get(32)), unpack(bits.get(32)));
        let long = bits.get(4).wrapping_add(1);
        let is_sum = bits.flag();
        let count = match kind {
            1 => root(self.count, self.wide),
            2 => all,
            _ => return Err(Error::Unknown),
        };
        let mut list = Vec::new();
        grow(&mut list, count, 0u16)?;
        for own in &mut list {
            *own = u16::try_from(bits.get(long)).unwrap_or(0);
        }
        grow(&mut self.values, all, 0.0)?;
        for (values, at) in self.values.chunks_exact_mut(self.wide.max(1)).zip(0..usize::MAX) {
            let mut sum = 0.0;
            let mut by = at;
            let first = at.wrapping_mul(self.wide);
            for (own, further) in values.iter_mut().zip(0..usize::MAX) {
                let place = if kind == 1 {
                    let place = by.checked_rem(count).unwrap_or(0);
                    by = by.checked_div(count).unwrap_or(0);
                    place
                } else {
                    first.wrapping_add(further)
                };
                let many = f32::from(list.get(place).copied().unwrap_or(0));
                *own = many * step + least + sum;
                if is_sum {
                    sum = *own;
                }
            }
        }
        Ok(())
    }

    /// Whether its codes stand for values.
    pub(crate) fn has_values(&self) -> bool {
        !self.values.is_empty()
    }

    /// Reads a code. `None` if there is none, or it goes beyond the end.
    #[inline]
    pub(crate) fn code(&self, bits: &mut Bits<'_>) -> Option<usize> {
        /// Which of the bits are looked up.
        const LOW: u32 = (1 << QUICK) - 1;
        let next = bits.peek();
        let quick = self.quick.get(usize::try_from(next & LOW).ok()?)?;
        let (own, long) = if quick.1 > 0 {
            *quick
        } else {
            let next = next.reverse_bits();
            let at = self.starts.partition_point(|own| *own <= next).checked_sub(1)?;
            *self.codes.get(at)?
        };
        bits.drop(long.into());
        if bits.is_over() { None } else { usize::try_from(own).ok() }
    }

    /// Reads a code, and gives its values.
    #[inline]
    pub(crate) fn some(&self, bits: &mut Bits<'_>) -> Option<&[f32]> {
        let from = self.code(bits)?.wrapping_mul(self.wide);
        self.values.get(from..)?.get(..self.wide)
    }
}

#[cfg(test)]
mod tests {

    use super::*;

    fn all(lengths: &[u8]) -> Result<Vec<(u32, Code)>, Error> {
        let mut own = Vec::new();
        numbers(lengths, |start, code| own.push((start, code)))?;
        Ok(own)
    }

    /// The example of the specification (3.2.1).
    #[test]
    fn codes_have_the_numbers_of_the_specification() {
        let own = all(&[2, 4, 4, 4, 4, 2, 3, 3]).unwrap();
        let own: Vec<u32> = own.iter().map(|(own, code)| own >> (32 - u32::from(code.1))).collect();
        assert_eq!(own, [0b00, 0b0100, 0b0101, 0b0110, 0b0111, 0b10, 0b110, 0b111]);
    }

    #[test]
    fn codes_are_all_that_there_can_be() {
        assert!(all(&[1, 1]).is_ok() && all(&[0, 1, 0]).is_ok() && all(&[0, 0]).is_ok());
        assert!(all(&[32; 3]).is_err() && all(&[1, 1, 1]).is_err() && all(&[2]).is_err());
        assert!(all(&[2, 4, 4, 4, 4, 2, 3]).is_err());
    }

    #[test]
    fn roots_and_numbers() {
        assert_eq!((root(81, 4), root(80, 4), root(7, 1), root(1, 9), root(0, 2)), (3, 2, 7, 1, 0));
        assert_eq!(unpack(788 << 21 | 5), 5.0);
        assert_eq!(unpack(1 << 31 | 787 << 21 | 5), -2.5);
    }
}
