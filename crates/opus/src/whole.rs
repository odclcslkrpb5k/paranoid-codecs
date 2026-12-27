//! Whole numbers as speech reckons with them: 32 bits that wrap, and products of which the upper bits are kept.
//!
//! Every decoder makes the same samples of speech, so each step is as the reference has it.

/// The first of two, or the second.
pub(crate) fn either<T>(is_second: bool, own: &[T; 2]) -> &T {
    let [first, second] = own;
    if is_second { second } else { first }
}

/// The lower 32 bits.
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "wraps, as is meant")]
pub(crate) const fn low(own: i64) -> i32 {
    own as i32
}

/// The lower 16 bits, with their sign.
pub(crate) const fn half(own: i32) -> i32 {
    own.wrapping_shl(16).wrapping_shr(16)
}

/// To 16 bits, as near as they can be.
pub(crate) fn clip(own: i32) -> i32 {
    own.clamp(-32_768, 32_767)
}

pub(crate) fn long(one: i32, other: i32) -> i64 {
    i64::from(one).wrapping_mul(i64::from(other))
}

/// `one * other / 65536`, of `other` 16 bits.
pub(crate) fn times_half(one: i32, other: i32) -> i32 {
    low(long(one, half(other)) >> 16)
}

/// `one * other / 65536`.
pub(crate) fn times(one: i32, other: i32) -> i32 {
    low(long(one, other) >> 16)
}

/// The upper 32 bits of the product.
pub(crate) fn upper(one: i32, other: i32) -> i32 {
    low(long(one, other) >> 32)
}

/// Divided by 2 to the `bits` (of 1 to 31), to the nearest.
pub(crate) fn round(own: i32, bits: u32) -> i32 {
    own.wrapping_shr(bits.wrapping_sub(1)).wrapping_add(1).wrapping_shr(1)
}

pub(crate) fn round_long(own: i64, bits: u32) -> i64 {
    own.wrapping_shr(bits.wrapping_sub(1)).wrapping_add(1).wrapping_shr(1)
}

/// Times 2 to the `bits`, or as large as can be.
pub(crate) fn raise(own: i32, bits: u32) -> i32 {
    let bits = bits.min(31);
    own.clamp(i32::MIN.wrapping_shr(bits), i32::MAX.wrapping_shr(bits)).wrapping_shl(bits)
}

/// The next of numbers by lot.
pub(crate) fn lot(own: i32) -> i32 {
    own.wrapping_mul(196_314_165).wrapping_add(907_633_515)
}

/// Bits by which a number can be shifted up.
fn room(own: i32) -> u32 {
    own.unsigned_abs().leading_zeros().saturating_sub(1)
}

fn shift(own: i32, bits: i32) -> i32 {
    let count = bits.unsigned_abs();
    if bits <= 0 {
        raise(own, count)
    } else if count < 32 {
        own.wrapping_shr(count)
    } else {
        0
    }
}

/// `one * 2 to the bits / other`, nearly.
pub(crate) fn ratio(one: i32, other: i32, bits: i32) -> i32 {
    let (above, below) = (room(one), room(other));
    let (one, other) = (one.wrapping_shl(above), other.wrapping_shl(below));
    let part = (i32::MAX >> 2).checked_div(other >> 16).unwrap_or(0);
    let own = times_half(one, part);
    let rest = one.wrapping_sub(upper(other, own).wrapping_shl(3));
    let own = own.wrapping_add(times_half(rest, part));
    let up = above.cast_signed().wrapping_sub(below.cast_signed());
    shift(own, up.wrapping_add(29).wrapping_sub(bits))
}

/// `2 to the bits / own`, nearly.
pub(crate) fn inverse(own: i32, bits: i32) -> i32 {
    let below = room(own);
    let other = own.wrapping_shl(below);
    let part = (i32::MAX >> 2).checked_div(other >> 16).unwrap_or(0);
    let rest = (1i32 << 29).wrapping_sub(times_half(other, part)).wrapping_shl(3);
    let own = part.wrapping_shl(16).wrapping_add(times(rest, part));
    shift(own, 61i32.wrapping_sub(below.cast_signed()).wrapping_sub(bits))
}

/// 2 to the power of `own / 128`.
pub(crate) fn power(own: i32) -> i32 {
    /// From this on it is more than 31 bits hold.
    const TOP: i32 = 3967;
    if own < 0 {
        return 0;
    }
    if own >= TOP {
        return i32::MAX;
    }
    let whole = 1i32.wrapping_shl((own >> 7).cast_unsigned());
    let part = own & 127;
    let bent = part.wrapping_add(times_half(part.wrapping_mul(128i32.wrapping_sub(part)), -174));
    if own < 2048 {
        whole.wrapping_add(whole.wrapping_mul(bent) >> 7)
    } else {
        whole.wrapping_add((whole >> 7).wrapping_mul(bent))
    }
}

/// The square root, nearly.
pub(crate) fn root(own: i32) -> i32 {
    if own <= 0 {
        return 0;
    }
    let empty = own.leading_zeros();
    let part = own.cast_unsigned().rotate_right(24u32.wrapping_sub(empty) & 31) & 127;
    let first = if empty & 1 == 1 { 32_768 } else { 46_214i32 };
    let first = first.wrapping_shr(empty >> 1);
    first.wrapping_add(times_half(first, part.cast_signed().wrapping_mul(213)))
}

/// How loud samples of 16 bits are: the sum of their squares, divided by 2 to the second number.
pub(crate) fn loud(samples: &[i32]) -> (i32, u32) {
    let count = u32::try_from(samples.len()).unwrap_or(0);
    let sum = |from: u32, bits: u32| {
        samples.chunks(2).fold(from, |all, own| {
            let two = own
                .iter()
                .fold(0u32, |all, own| all.wrapping_add(own.wrapping_mul(*own).cast_unsigned()));
            all.wrapping_add(two.wrapping_shr(bits))
        })
    };
    let bits = 31u32.saturating_sub(count.leading_zeros());
    let first = sum(count, bits);
    let bits = bits.saturating_add(3).saturating_sub(first.leading_zeros());
    (sum(0, bits).cast_signed(), bits)
}
