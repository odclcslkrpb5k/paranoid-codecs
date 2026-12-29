//! What makes a channel's samples from the numbers that are stored: up to three long filters, then a short one, that looks at the other channel too, and
//! at last one that never changes.

use crate::Error;
use crate::filter::{Filter, Way, low};

/// By how much each of the last samples counts at first.
const FIRST: [i64; 4] = [360, 317, -109, 98];

#[derive(Clone, Debug)]
pub(crate) struct Channel {
    /// In the order in which they are used.
    filters: Vec<Filter>,
    /// Version 3.95 or later.
    is_new: bool,
    /// Of this channel: the last sample, and the last three steps; and of the other. By how much each counts.
    own: [i64; 4],
    other: [i64; 5],
    by_own: [i64; 4],
    by_other: [i64; 5],
    /// What the short filter made last; the last sample; and the other channel's.
    made: i64,
    last: i32,
    last_other: i32,
}

/// Which way a number is.
fn way_of(own: i64) -> i64 {
    // (As in the filters: bit 31.)
    if own.wrapping_shr(31) & 1 == 1 { 1 } else { -1 }
}

/// Most of the last sample.
fn most(last: i32, way: Way) -> i64 {
    way.fit(i64::from(last).wrapping_mul(31)).wrapping_shr(5)
}

fn sum(all: &[i64], by: &[i64]) -> i64 {
    all.iter().zip(by).fold(0i64, |sum, (own, by)| sum.wrapping_add(own.wrapping_mul(*by)))
}

impl Channel {
    pub(crate) fn new(version: u16, level: u16, is_wide: bool) -> Result<Self, Error> {
        let all: &[(usize, u32)] = match level {
            1000 => &[],
            2000 => &[(16, 11)],
            3000 => &[(64, 11)],
            4000 => &[(32, 10), (256, 13)],
            5000 => &[(16, 11), (256, 13), (1280, 15)],
            _ => return Err(Error::Unknown),
        };
        let mut filters = Vec::new();
        filters.try_reserve_exact(all.len()).map_err(|_unavailable| Error::OutOfMemory)?;
        for (order, shift) in all {
            filters.push(Filter::new(*order, *shift, is_wide, version >= 3980)?);
        }
        Ok(Self {
            filters,
            is_new: version >= 3950,
            own: [0; 4],
            other: [0; 5],
            by_own: FIRST,
            by_other: [0; 5],
            made: 0,
            last: 0,
            last_other: 0,
        })
    }

    pub(crate) fn clear(&mut self) {
        for own in &mut self.filters {
            own.clear();
        }
        (self.own, self.other) = ([0; 4], [0; 5]);
        (self.by_own, self.by_other) = (FIRST, [0; 5]);
        (self.made, self.last, self.last_other) = (0, 0, 0);
    }

    /// The next sample, of the number that is stored and the other channel's sample. The other value is as [`Filter::next`] has it.
    #[inline]
    pub(crate) fn next(&mut self, number: i64, other: i32, way: Way) -> (i32, bool) {
        let mut left = way.fit(number);
        let mut is_apart = false;
        for own in &mut self.filters {
            let (made, apart) = own.next(left, way);
            left = made;
            is_apart |= apart;
        }
        let [last, a, b, _] = self.own;
        self.own = [self.made, way.fit(self.made.wrapping_sub(last)), a, b];
        let sum_own = sum(&self.own, &self.by_own);
        let direction = left.signum().wrapping_neg();
        let step = if self.is_new {
            let near = way.fit(i64::from(other).wrapping_sub(most(self.last_other, way)));
            self.last_other = other;
            let [last, a, b, c, _] = self.other;
            self.other = [near, way.fit(near.wrapping_sub(last)), a, b, c];
            let sum_other = sum(&self.other, &self.by_other);
            let both = sum_own.wrapping_add(sum_other.wrapping_shr(1));
            let cut =
                i64::from(low(sum_own)).wrapping_add(i64::from(low(sum_other)).wrapping_shr(1));
            let cut = i64::from(low(cut)).wrapping_shr(10);
            let both = both.wrapping_shr(10);
            is_apart |= way != Way::Wide && low(cut) != low(both);
            for (by, own) in self.by_other.iter_mut().zip(self.other) {
                let own = if own == 0 { 0 } else { way_of(own) };
                *by = by.wrapping_add(own.wrapping_mul(direction));
            }
            if way == Way::Narrow { cut } else { both }
        } else {
            way.fit(sum_own).wrapping_shr(9)
        };
        for (by, own) in self.by_own.iter_mut().zip(self.own) {
            let own = if own == 0 && self.is_new { 0 } else { way_of(own) };
            *by = by.wrapping_add(own.wrapping_mul(direction));
        }
        self.made = way.fit(left.wrapping_add(step));
        self.last = low(self.made.wrapping_add(most(self.last, way)));
        (self.last, is_apart)
    }
}
