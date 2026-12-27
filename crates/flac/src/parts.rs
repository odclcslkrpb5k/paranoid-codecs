//! The samples of a channel in a frame (RFC 9639, 9.2).

use crate::bits::Bits;

/// A sample while it is made: of 32 bits, or of 64 for how two channels of 32 differ, which takes 33.
pub(crate) trait Sample: Copy + Default {
    fn of(own: i64) -> Self;
    fn wide(self) -> i64;
    fn plus(self, other: Self) -> Self;
    fn minus(self, other: Self) -> Self;
    fn up(self, bits: u32) -> Self;
    /// Half of it, or half of one less.
    fn half(self) -> Self;
    /// Its lowest 32 bits.
    fn low(self) -> i32;
}

impl Sample for i32 {
    /// (The lowest bits: more are only there in what is damaged.)
    #[inline]
    fn of(own: i64) -> Self {
        let [a, b, c, d, ..] = own.to_le_bytes();
        Self::from_le_bytes([a, b, c, d])
    }

    #[inline]
    fn wide(self) -> i64 {
        self.into()
    }

    #[inline]
    fn plus(self, other: Self) -> Self {
        self.wrapping_add(other)
    }

    #[inline]
    fn minus(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }

    #[inline]
    fn up(self, bits: u32) -> Self {
        self.wrapping_shl(bits)
    }

    #[inline]
    fn half(self) -> Self {
        self.wrapping_shr(1)
    }

    #[inline]
    fn low(self) -> i32 {
        self
    }
}

impl Sample for i64 {
    #[inline]
    fn of(own: i64) -> Self {
        own
    }

    #[inline]
    fn wide(self) -> i64 {
        self
    }

    #[inline]
    fn plus(self, other: Self) -> Self {
        self.wrapping_add(other)
    }

    #[inline]
    fn minus(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }

    #[inline]
    fn up(self, bits: u32) -> Self {
        self.wrapping_shl(bits)
    }

    #[inline]
    fn half(self) -> Self {
        self.wrapping_shr(1)
    }

    #[inline]
    fn low(self) -> i32 {
        i32::of(self)
    }
}

/// The most samples that one is predicted from.
const ORDER: usize = 32;

/// Reads the samples of one channel, of so many bits; `None` if they are not what there can be.
pub(crate) fn read<T: Sample>(bits: &mut Bits<'_>, depth: u32, to: &mut [T]) -> Option<()> {
    if bits.flag() {
        return None;
    }
    let kind = bits.get(6);
    let wasted = if bits.flag() { bits.zeros().checked_add(1)? } else { 0 };
    let depth = depth.checked_sub(wasted).filter(|own| *own > 0)?;
    match kind {
        0 => to.fill(T::of(bits.signed(depth))),
        1 => plain(bits, depth, to),
        8..=12 => fixed(bits, depth, usize::try_from(kind).ok()?.checked_sub(8)?, to)?,
        32.. => linear(bits, depth, usize::try_from(kind).ok()?.checked_sub(31)?, to)?,
        _ => return None,
    }
    if wasted > 0 {
        for own in to {
            *own = own.up(wasted);
        }
    }
    (!bits.is_over()).then_some(())
}

fn plain<T: Sample>(bits: &mut Bits<'_>, depth: u32, to: &mut [T]) {
    for own in to {
        *own = T::of(bits.signed(depth));
    }
}

/// Each from up to four before it, as a line or curve through these goes on (9.2.5).
fn fixed<T: Sample>(bits: &mut Bits<'_>, depth: u32, order: usize, to: &mut [T]) -> Option<()> {
    let (first, rest) = to.split_at_mut_checked(order)?;
    plain(bits, depth, first);
    // The last, and how much it, its change and so on changed.
    let mut last = [T::default(); 4];
    let mut row = [T::default(); 4];
    for (to, own) in row.iter_mut().zip(first.iter()) {
        *to = *own;
    }
    for turn in 0..order {
        // (What is left of the row after so many differences: its last is what is wanted.)
        let end = order.wrapping_sub(turn).wrapping_sub(1);
        if let Some(slot) = last.get_mut(turn) {
            *slot = row.get(end).copied().unwrap_or_default();
        }
        for i in 0..end {
            let next = row.get(i.wrapping_add(1)).copied().unwrap_or_default();
            if let Some(slot) = row.get_mut(i) {
                *slot = next.minus(*slot);
            }
        }
    }
    let [mut a, mut b, mut c, mut d] = last;
    left(bits, order, rest)?;
    match order {
        0 => {}
        1 => {
            for own in rest {
                a = a.plus(*own);
                *own = a;
            }
        }
        2 => {
            for own in rest {
                b = b.plus(*own);
                a = a.plus(b);
                *own = a;
            }
        }
        3 => {
            for own in rest {
                c = c.plus(*own);
                b = b.plus(c);
                a = a.plus(b);
                *own = a;
            }
        }
        _ => {
            for own in rest {
                d = d.plus(*own);
                c = c.plus(d);
                b = b.plus(c);
                a = a.plus(b);
                *own = a;
            }
        }
    }
    Some(())
}

/// Each as a sum of those before it, each times a number of its own (9.2.6).
fn linear<T: Sample>(bits: &mut Bits<'_>, depth: u32, order: usize, to: &mut [T]) -> Option<()> {
    let (first, rest) = to.split_at_mut_checked(order)?;
    plain(bits, depth, first);
    let precision = bits.get(4).wrapping_add(1);
    // (16 is not to be, and neither is a shift to the left.)
    let shift = u32::try_from(bits.signed(5)).ok().filter(|_| precision < 16)?;
    // The first is for the last sample: so they are turned round, to be in the samples' order, with none before them.
    let mut by = [0i32; ORDER];
    for slot in by.iter_mut().rev().take(order) {
        *slot = i32::of(bits.signed(precision));
    }
    left(bits, order, rest)?;
    // Whether no sum can be more than 32 bits have. (So many numbers add as many bits as the number of the last one has.)
    let most = depth
        .wrapping_add(precision)
        .wrapping_add(usize::BITS.wrapping_sub(order.wrapping_sub(1).leading_zeros()));
    let is_small = most <= 32;
    match order {
        0..=4 => run::<T, 4>(&by, shift, is_small, order, to),
        5..=8 => run::<T, 8>(&by, shift, is_small, order, to),
        9..=12 => run::<T, 12>(&by, shift, is_small, order, to),
        13..=16 => run::<T, 16>(&by, shift, is_small, order, to),
        _ => run::<T, ORDER>(&by, shift, is_small, order, to),
    }
    Some(())
}

/// Predicts all after the first `order`, from `N` samples each: those that there are more than the order have nothing to do with it.
fn run<T: Sample, const N: usize>(
    by: &[i32; ORDER],
    shift: u32,
    is_small: bool,
    order: usize,
    to: &mut [T],
) {
    let Some(by) = by.last_chunk::<N>() else { return };
    let mut past = [T::default(); N];
    for (slot, own) in past.iter_mut().rev().zip(to.iter().take(order).rev()) {
        *slot = *own;
    }
    for own in to.iter_mut().skip(order) {
        let next = if is_small {
            let sum = past.iter().zip(by).fold(0i32, |sum, (own, by)| {
                sum.wrapping_add(i32::of(own.wide()).wrapping_mul(*by))
            });
            i64::from(sum.wrapping_shr(shift))
        } else {
            let sum = past.iter().zip(by).fold(0i64, |sum, (own, by)| {
                sum.wrapping_add(own.wide().wrapping_mul(i64::from(*by)))
            });
            sum.wrapping_shr(shift)
        };
        *own = own.plus(T::of(next));
        past.rotate_left(1);
        if let Some(slot) = past.last_mut() {
            *slot = *own;
        }
    }
}

/// What is left of each sample after its prediction (9.2.7).
fn left<T: Sample>(bits: &mut Bits<'_>, order: usize, to: &mut [T]) -> Option<()> {
    let (wide, escape) = match bits.get(2) {
        0 => (4, 15),
        1 => (5, 31),
        _ => return None,
    };
    let parts = bits.get(4);
    let all = to.len().wrapping_add(order);
    let long = all.wrapping_shr(parts);
    // (Each part has as many samples, but for the first, that has fewer by those which are not predicted.)
    if long.wrapping_shl(parts) != all || long < order {
        return None;
    }
    let mut rest = to;
    for part in 0..1u32.wrapping_shl(parts) {
        let count = if part > 0 { long } else { long.wrapping_sub(order) };
        let (own, after) = rest.split_at_mut_checked(count)?;
        rest = after;
        let low = bits.get(wide);
        if low == escape {
            let depth = bits.get(5);
            plain(bits, depth, own);
        } else {
            for own in own {
                *own = T::of(bits.rice(low).into());
            }
        }
        if bits.is_over() {
            return None;
        }
    }
    Some(())
}
