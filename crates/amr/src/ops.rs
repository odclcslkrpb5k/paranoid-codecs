//! The steps on numbers of 16 and 32 bits that the standards are written in. What is too large stays at the largest number.

/// The upper half.
pub(crate) fn high(own: i32) -> i16 {
    let [_, _, one, other] = own.to_le_bytes();
    i16::from_le_bytes([one, other])
}

/// The lower half, whatever the upper one is.
pub(crate) fn low(own: i32) -> i16 {
    let [one, other, ..] = own.to_le_bytes();
    i16::from_le_bytes([one, other])
}

/// A number of 16 bits as the upper half of one of 32.
pub(crate) fn upper(own: i16) -> i32 {
    i32::from(own).wrapping_shl(16)
}

/// The nearest number of 16 bits, or the largest.
pub(crate) fn fit(own: i32) -> i16 {
    i16::try_from(own).unwrap_or(if own < 0 { i16::MIN } else { i16::MAX })
}

/// The product of two parts of 2^15, as a part of 2^15.
pub(crate) fn mult(a: i16, b: i16) -> i16 {
    fit(i32::from(a).wrapping_mul(b.into()).wrapping_shr(15))
}

/// The same to the nearest.
pub(crate) fn nearest(a: i16, b: i16) -> i16 {
    fit(i32::from(a).wrapping_mul(b.into()).wrapping_add(1 << 14).wrapping_shr(15))
}

/// Twice the product, which is a part of 2^31.
pub(crate) fn twice(a: i16, b: i16) -> i32 {
    i32::from(a).wrapping_mul(b.into()).saturating_mul(2)
}

/// Twice the product more.
pub(crate) fn more(to: i32, a: i16, b: i16) -> i32 {
    to.saturating_add(twice(a, b))
}

/// Twice the product less.
pub(crate) fn less(to: i32, a: i16, b: i16) -> i32 {
    to.saturating_sub(twice(a, b))
}

/// The upper half, to the nearest.
pub(crate) fn round(own: i32) -> i16 {
    high(own.saturating_add(1 << 15))
}

/// Up by so many bits, or down where it is less than none.
pub(crate) fn up(own: i16, by: i16) -> i16 {
    if by < 0 {
        return own.wrapping_shr(u32::from(by.unsigned_abs()).min(15));
    }
    fit(i32::from(own).saturating_mul(1i32.wrapping_shl(u32::from(by.unsigned_abs()).min(16))))
}

/// Down by so many bits, or up where it is less than none.
pub(crate) fn down(own: i16, by: i16) -> i16 {
    up(own, by.saturating_neg())
}

/// Up by so many bits, or down where it is less than none.
pub(crate) fn up32(own: i32, by: i16) -> i32 {
    let bits = u32::from(by.unsigned_abs());
    if by < 0 {
        return own.wrapping_shr(bits.min(31));
    }
    // (32 bits of 31 are more than a number has: it is the largest, or nothing.)
    own.saturating_mul(1i32.wrapping_shl(bits.min(16)))
        .saturating_mul(1i32.wrapping_shl(bits.saturating_sub(16).min(16)))
}

/// Down by so many bits, or up where it is less than none.
pub(crate) fn down32(own: i32, by: i16) -> i32 {
    up32(own, by.saturating_neg())
}

/// Down by so many bits, to the nearest.
pub(crate) fn nearest32(own: i32, by: i16) -> i32 {
    if by > 31 {
        return 0;
    }
    if by <= 0 {
        return down32(own, by);
    }
    let half = own.wrapping_shr(u32::from(by.unsigned_abs()).saturating_sub(1)) & 1;
    down32(own, by).wrapping_add(half)
}

/// Down by so many bits, to the nearest.
pub(crate) fn nearest16(own: i16, by: i16) -> i16 {
    if by > 15 { 0 } else { fit(nearest32(own.into(), by)) }
}

/// How many bits a number can go up.
pub(crate) fn room(own: i32) -> i16 {
    let own = if own < 0 { !own } else { own };
    // (Of nothing it is said to be none. Of less than one step below nothing, all.)
    let bits = own.leading_zeros().saturating_sub(1);
    i16::try_from(bits).unwrap_or(0)
}

/// How many bits a number can go up: none for nothing.
pub(crate) fn norm32(own: i32) -> i16 {
    if own == 0 { 0 } else { room(own) }
}

/// The same for 16 bits.
pub(crate) fn norm16(own: i16) -> i16 {
    if own == 0 { 0 } else { room(own.into()).saturating_sub(16) }
}

/// What part of `b` `a` is, of 2^15. The standard has nothing for more than all of it, nor for less than nothing: here that is all, and nothing.
pub(crate) fn part(a: i16, b: i16) -> i16 {
    if a <= 0 {
        0
    } else if a >= b {
        i16::MAX
    } else {
        let own = i32::from(a).wrapping_shl(15).checked_div(b.into());
        own.and_then(|own| i16::try_from(own).ok()).unwrap_or(0)
    }
}

/// A number of 32 bits in two: the upper half, and what is left, of 2^15.
pub(crate) fn split(own: i32) -> (i16, i16) {
    let first = high(own);
    (first, low(less(own.wrapping_shr(1), first, 1 << 14)))
}

/// The two put together.
pub(crate) fn joined((one, other): (i16, i16)) -> i32 {
    more(upper(one), other, 1)
}

/// Such a number by one of 16 bits.
pub(crate) fn times((one, other): (i16, i16), by: i16) -> i32 {
    more(twice(one, by), mult(other, by), 1)
}

/// Such a number by another.
pub(crate) fn squared(own: (i16, i16)) -> i32 {
    let first = more(twice(own.0, own.0), mult(own.0, own.1), 1);
    more(first, mult(own.1, own.0), 1)
}

/// From a curve that is told by points, between two of them: `at` has the point in its upper half, and 15 bits below.
pub(crate) fn curve(points: &[i16], at: usize, between: i16) -> i32 {
    let own = |at: usize| points.get(at).copied().unwrap_or(0);
    let (one, other) = (own(at), own(at.saturating_add(1)));
    less(upper(one), one.saturating_sub(other), between)
}

/// The six bits from the 25th on, as a place in a curve that begins at `first`; and the 15 bits below.
fn place(own: i32, first: i16) -> (usize, i16) {
    let own = own.wrapping_shr(9);
    let at = high(own).saturating_sub(first);
    (usize::try_from(at).unwrap_or(0), low(own.wrapping_shr(1)) & i16::MAX)
}

/// The logarithm to the base of 2: whole ones, and parts of 2^15.
pub(crate) fn log2(own: i32) -> (i16, i16) {
    let by = norm32(own);
    log2_of(up32(own, by), by)
}

/// The same of a number that went up by so many bits, as far as it can.
pub(crate) fn log2_of(own: i32, by: i16) -> (i16, i16) {
    if own <= 0 {
        return (0, 0);
    }
    let (at, between) = place(own, 32);
    (30i16.saturating_sub(by), high(curve(&LOG, at, between)))
}

/// 2 to the power of so much.
pub(crate) fn pow2(whole: i16, part: i16) -> i32 {
    let own = twice(part, 32);
    let at = usize::try_from(high(own)).unwrap_or(0);
    let own = curve(&POWER, at, low(own.wrapping_shr(1)) & i16::MAX);
    nearest32(own, 30i16.saturating_sub(whole))
}

/// One by the square root of a number of which `up` says how far it is up, and how far that is.
pub(crate) fn by_root(own: i32, up: i16) -> (i32, i16) {
    if own <= 0 {
        return (i32::MAX, 0);
    }
    let own = if up & 1 == 1 { own.wrapping_shr(1) } else { own };
    let (at, between) = place(own, 16);
    (curve(&ROOT, at, between), up.saturating_sub(1).wrapping_shr(1).saturating_neg())
}

/// One by the square root, of 2^30.
pub(crate) fn root(own: i32) -> i32 {
    if own <= 0 {
        return 0x3FFF_FFFF;
    }
    let by = norm32(own);
    let (own, up) = by_root(up32(own, by), 31i16.saturating_sub(by));
    up32(own, up)
}

/// The middle one of an odd number of numbers.
pub(crate) fn middle(all: &[i16]) -> i16 {
    let half = all.len().wrapping_shr(1);
    for own in all {
        let (mut fewer, mut same) = (0usize, 0usize);
        for other in all {
            fewer = fewer.saturating_add(usize::from(other < own));
            same = same.saturating_add(usize::from(other == own));
        }
        if fewer <= half && fewer.saturating_add(same) > half {
            return *own;
        }
    }
    0
}

/// What is told of a random number: the next.
pub(crate) fn random(seed: &mut i16) -> i16 {
    *seed = seed.wrapping_mul(31821).wrapping_add(13849);
    *seed
}

/// `log2(1 + n / 32)`, of 2^15.
const LOG: [i16; 33] = [
    0, 1455, 2866, 4236, 5568, 6863, 8124, 9352, 10549, 11716, 12855, 13967, 15054, 16117, 17156,
    18172, 19167, 20142, 21097, 22033, 22951, 23852, 24735, 25603, 26455, 27291, 28113, 28922,
    29716, 30497, 31266, 32023, 32767,
];
/// `2^(n / 32)`, of 2^14.
const POWER: [i16; 33] = [
    16384, 16743, 17109, 17484, 17867, 18258, 18658, 19066, 19484, 19911, 20347, 20792, 21247,
    21713, 22188, 22674, 23170, 23678, 24196, 24726, 25268, 25821, 26386, 26964, 27554, 28158,
    28774, 29405, 30048, 30706, 31379, 32066, 32767,
];
/// One by the square root of `(16 + n) / 64`, of 2^14.
const ROOT: [i16; 49] = [
    32767, 31790, 30894, 30070, 29309, 28602, 27945, 27330, 26755, 26214, 25705, 25225, 24770,
    24339, 23930, 23541, 23170, 22817, 22479, 22155, 21845, 21548, 21263, 20988, 20724, 20470,
    20225, 19988, 19760, 19539, 19326, 19119, 18919, 18725, 18536, 18354, 18176, 18004, 17837,
    17674, 17515, 17361, 17211, 17064, 16921, 16782, 16646, 16514, 16384,
];
