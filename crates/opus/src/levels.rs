//! How loud the bands of music are, as logarithms to the base 2 (RFC 6716, 4.3.2).

use crate::numbers::LEVELS;
use crate::range::Range;
use crate::shares::{BANDS, FINE, Form, Shares};
use crate::waves::single;
use crate::whole::either;

/// Bands that are nothing are so loud.
pub(crate) const NOTHING: f32 = -28.0;

/// The loudness of each band, of both channels.
pub(crate) type Levels = [[f32; BANDS]; 2];

/// Both channels' levels, or the first one's.
fn channels<'a>(own: &'a mut Levels, form: &Form) -> impl Iterator<Item = &'a mut [f32; BANDS]> {
    own.iter_mut().take(if form.is_pair { 2 } else { 1 })
}

/// Reads whole steps: by how much each differs from what the same band before and the one below foretell.
pub(crate) fn read(range: &mut Range<'_>, form: &Form, is_alone: bool, own: &mut Levels) {
    /// How much of a band's own past is in it, by the length of a block; and how much of the step below is not.
    const PAST: [f32; 4] = [0.898_437_5, 0.796_875, 0.648_437_5, 0.5];
    const BELOW: [f32; 4] = [0.920_013_4, 0.679_992_7, 0.369_995_12, 0.200_012_2];
    /// The latter of a frame that is told from nothing.
    const BELOW_ALONE: f32 = 0.149_993_9;
    let length = usize::try_from(form.length).unwrap_or(0);
    let (past, below) = if is_alone {
        (0.0, BELOW_ALONE)
    } else {
        (PAST.get(length).copied().unwrap_or(0.0), BELOW.get(length).copied().unwrap_or(0.0))
    };
    let odds = LEVELS.get(length).map(|own| either(is_alone, own));
    let odds = odds.unwrap_or(&[0; 2 * BANDS]).as_chunks::<2>().0;
    let all = range.bits_of_all();
    let mut lower = [0.0f32; 2];

    for (band, [zero, fall]) in (0..form.to).zip(odds).skip(form.from) {
        for (own, lower) in channels(own, form).zip(&mut lower) {
            let left = all.saturating_sub(range.told());
            let step = if left >= 15 {
                step(range, u32::from(*zero) << 7, u32::from(*fall) << 6)
            } else if left >= 2 {
                [0, -1, 1].get(range.pick(&[2, 1, 0], 2)).copied().unwrap_or(0)
            } else if left >= 1 {
                if range.chance(1) { -1 } else { 0 }
            } else {
                -1
            };
            let step = single(f64::from(step));
            if let Some(to) = own.get_mut(band) {
                *to = past * to.max(-9.0) + *lower + step;
            }
            *lower += step - below * step;
        }
    }
}

/// Reads a step: 0 is likeliest, and others the less so, the further they are from it.
fn step(range: &mut Range<'_>, zero: u32, fall: u32) -> i32 {
    /// All parts of the odds, and those that any step has at least.
    const BITS: u32 = 15;
    const ALL: u32 = 1 << BITS;
    const LEAST: u32 = 1;
    /// So many steps of each sign have these.
    const COUNT: u32 = 16;
    let place = range.place_of(BITS);
    let (mut own, mut from, mut parts) = (0i32, 0u32, zero);
    if place >= zero {
        own = 1;
        from = zero;
        let rest = ALL.wrapping_sub(LEAST * 2 * COUNT).wrapping_sub(zero);
        parts = (rest.wrapping_mul(16_384u32.wrapping_sub(fall)) >> 15).wrapping_add(LEAST);
        while parts > LEAST && place >= from.wrapping_add(parts.wrapping_mul(2)) {
            parts = parts.wrapping_mul(2);
            from = from.wrapping_add(parts);
            parts = (parts.wrapping_sub(2 * LEAST).wrapping_mul(fall) >> 15).wrapping_add(LEAST);
            own = own.wrapping_add(1);
        }
        if parts <= LEAST {
            let more = place.wrapping_sub(from) >> 1;
            own = own.wrapping_add(more.cast_signed());
            from = from.wrapping_add(more.wrapping_mul(2));
        }
        if place < from.wrapping_add(parts) {
            own = own.wrapping_neg();
        } else {
            from = from.wrapping_add(parts);
        }
    }
    range.take(from, from.wrapping_add(parts).min(ALL), ALL);
    own
}

/// Half of what `bits` leave open.
fn half(bits: i32) -> f32 {
    let parts = 1u16.wrapping_shl(bits.cast_unsigned().saturating_add(1));
    1.0 / f32::from(parts)
}

/// Reads parts of steps.
pub(crate) fn read_fine(range: &mut Range<'_>, form: &Form, shares: &Shares, own: &mut Levels) {
    for (band, bits) in (0..form.to).zip(shares.fine).skip(form.from).filter(|own| own.1 > 0) {
        for own in channels(own, form) {
            let part = range.bits(bits.cast_unsigned());
            let part = f32::from(u16::try_from(part).unwrap_or(0)) * 2.0 + 1.0;
            if let Some(to) = own.get_mut(band) {
                *to += part * half(bits) - 0.5;
            }
        }
    }
}

/// Reads another part of those that are first, and then of others, as long as there are bits.
pub(crate) fn read_last(range: &mut Range<'_>, form: &Form, shares: &Shares, own: &mut Levels) {
    let mut left = range.bits_of_all().saturating_sub(range.told());
    let count = if form.is_pair { 2 } else { 1u32 };
    for is_later in [false, true] {
        let bands = (0..form.to).zip(shares.fine.iter().zip(shares.is_later)).skip(form.from);
        for (band, (bits, _)) in bands.filter(|own| *own.1.0 < FINE && own.1.1 == is_later) {
            if left < count {
                return;
            }
            left = left.saturating_sub(count);
            for own in channels(own, form) {
                let part = if range.bits(1) == 1 { 0.5 } else { -0.5 };
                if let Some(to) = own.get_mut(band) {
                    *to += part * 2.0 * half(bits.saturating_add(1));
                }
            }
        }
    }
}
