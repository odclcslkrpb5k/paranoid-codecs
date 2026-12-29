//! A long filter, that learns: it says what a sample will be from up to 1,280 before it.

use crate::Error;

/// So many samples are read before those that are still needed are moved to the front.
const ROOM: usize = 512;

/// How exactly it is to be counted: what does not fit is cut off, and so all have to do the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// In 32 bits.
    Narrow,
    /// Files of 24 bits, of versions 5.01 to 8.50 of the program: some sums in 64.
    Between,
    /// Samples of 32 bits.
    Wide,
}

impl Way {
    /// What is kept of a number.
    #[inline]
    pub(crate) fn fit(self, own: i64) -> i64 {
        if self == Self::Wide { own } else { low(own).into() }
    }
}

/// The lowest 32 bits.
#[inline]
pub(crate) fn low(own: i64) -> i32 {
    let [a, b, c, d, ..] = own.to_le_bytes();
    i32::from_le_bytes([a, b, c, d])
}

/// By how much each sample counts: 16 bits, or 32.
trait By: Copy + Default {
    fn sum(own: &[Self], past: &[i16]) -> i64;
    fn add(self, step: i16) -> Self;
}

impl By for i16 {
    #[inline]
    fn sum(own: &[Self], past: &[i16]) -> i64 {
        let one = |sum: i32, (by, past): (&i16, &i16)| {
            sum.wrapping_add(i32::from(*by).wrapping_mul(i32::from(*past)))
        };
        own.iter().zip(past).fold(0, one).into()
    }

    #[inline]
    fn add(self, step: i16) -> Self {
        self.wrapping_add(step)
    }
}

impl By for i32 {
    #[inline]
    fn sum(own: &[Self], past: &[i16]) -> i64 {
        let one = |sum: i64, (by, past): (&i32, &i16)| {
            sum.wrapping_add(by.wrapping_mul(i32::from(*past)).into())
        };
        own.iter().zip(past).fold(0, one)
    }

    #[inline]
    fn add(self, step: i16) -> Self {
        self.wrapping_add(step.into())
    }
}

/// Learns, in the direction that what was left has.
#[inline]
fn learn<B: By>(by: &mut [B], steps: &[i16], left: i64) {
    if left < 0 {
        for (by, step) in by.iter_mut().zip(steps) {
            *by = by.add(*step);
        }
    } else if left > 0 {
        for (by, step) in by.iter_mut().zip(steps) {
            *by = by.add(step.wrapping_neg());
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Filter {
    shift: u32,
    /// From version 3.98 on it learns more from samples that are louder than those of late.
    is_new: bool,
    /// Of these one is empty.
    by: Vec<i16>,
    wide: Vec<i32>,
    /// The last samples, and how each is to be learned from: from `at` on so many as count now.
    past: Vec<i16>,
    steps: Vec<i16>,
    at: usize,
    /// How loud samples were of late.
    mean: i64,
}

fn zeros<T: Copy + Default>(count: usize) -> Result<Vec<T>, Error> {
    let mut own = Vec::new();
    own.try_reserve_exact(count).map_err(|_unavailable| Error::OutOfMemory)?;
    own.resize(count, T::default());
    Ok(own)
}

impl Filter {
    pub(crate) fn new(
        order: usize,
        shift: u32,
        is_wide: bool,
        is_new: bool,
    ) -> Result<Self, Error> {
        let all = order.saturating_add(ROOM);
        Ok(Self {
            shift,
            is_new,
            by: zeros(if is_wide { 0 } else { order })?,
            wide: zeros(if is_wide { order } else { 0 })?,
            past: zeros(all)?,
            steps: zeros(all)?,
            at: 0,
            mean: 0,
        })
    }

    pub(crate) fn clear(&mut self) {
        self.by.fill(0);
        self.wide.fill(0);
        self.past.fill(0);
        self.steps.fill(0);
        (self.at, self.mean) = (0, 0);
    }

    /// Makes a sample from what was left of it. The other value says that another way of 32 bits would have made another.
    #[inline]
    pub(crate) fn next(&mut self, left: i64, way: Way) -> (i64, bool) {
        let order = self.by.len().max(self.wide.len());
        let past = self.past.get(self.at..).unwrap_or_default();
        let steps = self.steps.get(self.at..).unwrap_or_default();
        let sum = if way == Way::Wide {
            let sum = i32::sum(&self.wide, past);
            learn(&mut self.wide, steps, left);
            sum
        } else {
            let sum = i16::sum(&self.by, past);
            learn(&mut self.by, steps, left);
            sum
        };
        let sum = sum.wrapping_add(1i64.wrapping_shl(self.shift.wrapping_sub(1)));
        let cut = i64::from(low(sum));
        let is_apart = way != Way::Wide && cut != sum;
        let sum = if way == Way::Narrow { cut } else { sum };
        let own = way.fit(left.wrapping_add(sum.wrapping_shr(self.shift)));
        self.keep(own, way, order);
        (own, is_apart)
    }

    /// How to learn from this sample, and what is learned from some before it.
    #[inline]
    fn keep(&mut self, own: i64, way: Way, order: usize) {
        let end = self.at.wrapping_add(order);
        // (Bit 31 is the sign of all but what is too large, of samples of 32 bits.)
        let sign =
            |step: i16| if own.wrapping_shr(31) & 1 == 1 { step } else { step.wrapping_neg() };
        let step = if self.is_new {
            let loud = way.fit(own.wrapping_abs());
            let mean = self.mean;
            self.mean = mean.wrapping_add(loud.wrapping_sub(mean).wrapping_div(16));
            if loud > way.fit(mean.wrapping_mul(3)) {
                sign(32)
            } else if loud > way.fit(mean.wrapping_mul(4)).wrapping_div(3) {
                sign(16)
            } else if loud > 0 {
                sign(8)
            } else {
                0
            }
        } else if own == 0 {
            0
        } else {
            sign(4)
        };
        if let Some(to) = self.past.get_mut(end) {
            let most = if own < 0 { i16::MIN } else { i16::MAX };
            *to = i16::try_from(own).unwrap_or(most);
        }
        if let Some(to) = self.steps.get_mut(end) {
            *to = step;
        }
        for back in if self.is_new { [1, 2, 8] } else { [4, 8, usize::MAX] } {
            if let Some(own) = end.checked_sub(back).and_then(|at| self.steps.get_mut(at)) {
                *own = own.wrapping_shr(1);
            }
        }
        self.at = self.at.wrapping_add(1);
        if self.at >= ROOM {
            for all in [&mut self.past, &mut self.steps] {
                // (At most 1,280 at the front, and 512 after them: they may lie in both.)
                for to in 0..order {
                    let own = all.get(to.wrapping_add(ROOM)).copied().unwrap_or(0);
                    if let Some(to) = all.get_mut(to) {
                        *to = own;
                    }
                }
            }
            self.at = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What is added to round a sum does not fit in 32 bits any more: only one of the two ways goes on as if it did.
    #[test]
    fn a_sum_at_its_limit() {
        let mut filter = Filter::new(16, 11, false, true).unwrap();
        filter.by[..4].copy_from_slice(&[i16::MAX, i16::MAX, 4, 1]);
        filter.past[..4].copy_from_slice(&[i16::MAX, i16::MAX, i16::MAX, 1]);
        assert_eq!(i16::sum(&filter.by, &filter.past), i32::MAX.into());
        assert_eq!(filter.clone().next(5, Way::Between), ((1 << 20) + 5, true));
        assert_eq!(filter.next(5, Way::Narrow), (5 - (1 << 20), true));
    }
}
