//! What a row is told by: itself, or how it differs from what is beside it and above (9).

use crate::{Effort, Error, reserve};

/// How many ways there are.
const WAYS: usize = 5;

/// Two rows, and the lower one in all ways that are tried.
pub(crate) struct Filters {
    /// Each with as many bytes before it as a pixel has, which are 0.
    above: Vec<u8>,
    own: Vec<u8>,
    /// How many that are.
    step: usize,
    /// Each with its number before it.
    tried: [Vec<u8>; WAYS],
    /// Only as it is.
    is_plain: bool,
    /// Only the three that are fast to make.
    is_fast: bool,
}

fn zeros(count: usize) -> Result<Vec<u8>, Error> {
    let mut own = Vec::new();
    reserve(&mut own, count)?;
    own.resize(count, 0);
    Ok(own)
}

/// Which of left, above and above the left is nearest to where they point, in this order if they are as near (9.4).
#[inline]
fn paeth(left: u8, above: u8, corner: u8) -> u8 {
    let [a, b, c] = [left, above, corner].map(i16::from);
    // (How far left is from left + above - corner, and so on.)
    let (one, two) = (b.wrapping_sub(c), a.wrapping_sub(c));
    let three = one.wrapping_add(two).wrapping_abs();
    let (one, two) = (one.wrapping_abs(), two.wrapping_abs());
    let other = if two <= three { above } else { corner };
    if one <= two && one <= three { left } else { other }
}

/// What a byte costs, about: how far it is from 0, up or down.
#[inline]
fn cost(own: &[u8]) -> u64 {
    // (Pieces whose sum has 16 bits at the most, which many are made of at once.)
    own.chunks(256).fold(0, |sum, own| {
        let piece = own
            .iter()
            .fold(0u16, |sum, own| sum.wrapping_add(own.cast_signed().unsigned_abs().into()));
        sum.saturating_add(piece.into())
    })
}

impl Filters {
    pub(crate) fn new(
        size: usize,
        step: usize,
        is_plain: bool,
        effort: Effort,
    ) -> Result<Self, Error> {
        let whole = size.checked_add(step).ok_or(Error::BadSize)?;
        let mut own = Self {
            above: zeros(whole)?,
            own: zeros(whole)?,
            step,
            tried: [const { Vec::new() }; WAYS],
            is_plain,
            is_fast: effort == Effort::Fast,
        };
        let count = if is_plain { 1 } else { WAYS };
        for ((to, number), _) in own.tried.iter_mut().zip(0u8..).zip(0..count) {
            *to = zeros(size.checked_add(1).ok_or(Error::BadSize)?)?;
            to.iter_mut().take(1).for_each(|to| *to = number);
        }
        Ok(own)
    }

    /// Where the next row is to be put.
    pub(crate) fn row(&mut self) -> &mut [u8] {
        self.own.get_mut(self.step..).unwrap_or_default()
    }

    /// The row in the way that is likely the smallest, its number first. The next one is below it.
    pub(crate) fn best(&mut self) -> &[u8] {
        let own = self.own.get(self.step..).unwrap_or_default();
        let above = self.above.get(self.step..).unwrap_or_default();
        let (left, corner) = (self.own.as_slice(), self.above.as_slice());
        let [plain, sub, up, half, near] = &mut self.tried;
        plain.iter_mut().skip(1).zip(own).for_each(|(to, own)| *to = *own);
        let mut best = 0usize;
        if !self.is_plain {
            let all = own.iter().zip(left);
            sub.iter_mut().skip(1).zip(all).for_each(|(to, (own, a))| *to = own.wrapping_sub(*a));
            let all = own.iter().zip(above);
            up.iter_mut().skip(1).zip(all).for_each(|(to, (own, b))| *to = own.wrapping_sub(*b));
            if !self.is_fast {
                let all = own.iter().zip(left).zip(above);
                for (to, ((own, a), b)) in half.iter_mut().skip(1).zip(all) {
                    *to = own.wrapping_sub(a.midpoint(*b));
                }
            }
            let all = own.iter().zip(left).zip(above).zip(corner);
            for (to, (((own, a), b), c)) in near.iter_mut().skip(1).zip(all) {
                *to = own.wrapping_sub(paeth(*a, *b, *c));
            }
            let mut least = u64::MAX;
            for (at, own) in (0..WAYS).zip(&self.tried) {
                if at == 3 && self.is_fast {
                    continue;
                }
                let cost = cost(own.get(1..).unwrap_or_default());
                if cost < least {
                    (best, least) = (at, cost);
                }
            }
        }
        std::mem::swap(&mut self.own, &mut self.above);
        self.tried.get(best).map(Vec::as_slice).unwrap_or_default()
    }
}
