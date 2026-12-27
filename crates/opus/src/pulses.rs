//! Pulses of a band of music: which of all ways to put so many into so many lines it is (RFC 6716, 4.3.4.2).

use crate::range::Range;
use crate::{OutOfMemory, grow};

/// Lines of a band at the most.
pub(crate) const LINES: usize = 176;
/// The smaller of lines and pulses is less than this, or there are more ways than 32 bits can number.
const ROWS: usize = 15;
/// The larger is less than this.
const WIDE: usize = LINES + 2;

/// How many ways there are, for each number of lines and pulses.
#[derive(Clone, Debug)]
pub(crate) struct Ways {
    rows: Vec<u32>,
}

impl Ways {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let mut rows = Vec::new();
        grow(&mut rows, ROWS * WIDE, 0u32)?;
        if let Some(first) = rows.first_mut() {
            *first = 1;
        }
        for row in 1..ROWS {
            let (before, own) =
                rows.split_at_mut_checked(row.wrapping_mul(WIDE)).unwrap_or_default();
            let before = before.as_chunks::<WIDE>().0.last().map_or(&[][..], |own| &own[..]);
            let mut last = 0u32;
            for (to, two) in own.iter_mut().skip(1).zip(before.windows(2)) {
                last = two.iter().fold(last, |all, own| all.saturating_add(*own));
                *to = last;
            }
        }
        Ok(Self { rows })
    }

    /// Ways to put pulses into lines of which the first has none that is below 0.
    #[inline]
    fn get(&self, lines: usize, pulses: usize) -> u32 {
        let row = lines.min(pulses).wrapping_mul(WIDE);
        self.rows.get(row.saturating_add(lines.max(pulses))).copied().unwrap_or(u32::MAX)
    }

    /// Reads where the pulses are, and returns the sum of their squares.
    pub(crate) fn read(&self, range: &mut Range<'_>, pulses: usize, to: &mut [i32]) -> i32 {
        let lines = to.len();
        let all = self.get(lines, pulses).saturating_add(self.get(lines, pulses.saturating_add(1)));
        let mut own = range.even(all);
        let mut left = pulses;
        let mut squares = 0i32;
        for (lines, to) in (1..=lines).rev().zip(to) {
            let below = self.get(lines, left.saturating_add(1));
            let is_below = own >= below;
            if is_below {
                own = own.wrapping_sub(below);
            }
            let before = left;
            let mut ways = self.get(lines, left);
            while ways > own && left > 0 {
                left = left.wrapping_sub(1);
                ways = self.get(lines, left);
            }
            own = own.wrapping_sub(ways);
            let count = i32::try_from(before.wrapping_sub(left)).unwrap_or(0);
            *to = if is_below { count.wrapping_neg() } else { count };
            squares = squares.wrapping_add(count.wrapping_mul(count));
        }
        squares
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ways_are_as_many_as_can_be_counted() {
        /// Counts them one by one.
        fn count(lines: usize, pulses: usize) -> u32 {
            if lines == 0 {
                return u32::from(pulses == 0);
            }
            (0..=pulses).fold(0, |all, own| {
                let rest = count(lines.wrapping_sub(1), pulses.wrapping_sub(own));
                all.wrapping_add(rest.wrapping_mul(if own == 0 { 1 } else { 2 }))
            })
        }
        let ways = Ways::new().unwrap();
        for lines in 1..7usize {
            for pulses in 1..7usize {
                let own =
                    ways.get(lines, pulses).wrapping_add(ways.get(lines, pulses.wrapping_add(1)));
                assert_eq!(own, count(lines, pulses), "{lines} {pulses}");
            }
        }
    }
}
