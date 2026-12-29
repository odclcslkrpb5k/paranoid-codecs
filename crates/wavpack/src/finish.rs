//! What samples are that were made smaller to be stored: whole numbers of more than 24 bits, or whose last bits are all the same, and numbers with a
//! point (`unpack.c`, `unpack_floats.c`).

use crate::bits::Bits;

/// Bits that are stored by themselves, and what all numbers that they make of the samples have to add up to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Rest<'a> {
    pub(crate) bits: Bits<'a>,
    pub(crate) sum: u32,
    /// Of whole numbers: with more bits than that, the last are not stored. Of others: at least so many of the last are zeros, and at the most so many
    /// are ones.
    pub(crate) limits: [u32; 2],
}

/// The last bits of whole numbers: so many are stored by themselves; and below them are so many zeros, ones, or bits as the one above them.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Low {
    pub(crate) stored: u32,
    pub(crate) zeros: u32,
    pub(crate) ones: u32,
    pub(crate) same: u32,
}

impl Low {
    pub(crate) fn read(own: [u8; 4]) -> Self {
        let [stored, zeros, ones, same] = own.map(|own| u32::from(own & 31));
        Self { stored, zeros, ones, same }
    }

    fn put(self, own: i32) -> i32 {
        if self.zeros > 0 {
            own.wrapping_shl(self.zeros)
        } else if self.ones > 0 {
            own.wrapping_add(1).wrapping_shl(self.ones).wrapping_sub(1)
        } else if self.same > 0 {
            let last = own & 1;
            own.wrapping_add(last).wrapping_shl(self.same).wrapping_sub(last)
        } else {
            own
        }
    }
}

/// Whole numbers. How far they are moved up at last is told, for how many bytes they have, and whether they have losses. `None` if they are not what
/// they were.
pub(crate) fn whole(
    all: &mut [i32],
    low: Option<Low>,
    rest: Option<Rest<'_>>,
    (up, bytes, has_loss): (u32, u32, bool),
) -> Option<()> {
    let mut up = up;
    match (low, rest) {
        (Some(low), Some(rest)) => stored(all, low, rest)?,
        (Some(Low { stored: 0, mut zeros, mut ones, mut same }), None) => {
            // (With losses, bits that are the same are zeros as well as anything, as far as the last eight.)
            while has_loss && bytes == 4 && up < 8 {
                let Some(own) =
                    [&mut zeros, &mut ones, &mut same].into_iter().find(|own| **own > 0)
                else {
                    break;
                };
                *own = own.wrapping_sub(1);
                up = up.wrapping_add(1);
            }
            let low = Low { stored: 0, zeros, ones, same };
            for own in all.iter_mut() {
                *own = low.put(*own);
            }
        }
        (Some(low), None) => {
            up =
                [low.stored, low.zeros, low.ones, low.same].into_iter().fold(up, u32::wrapping_add);
        }
        (None, _) => {}
    }
    let up = up & 31;
    if has_loss {
        // Noise can make them larger than there is room for.
        let most =
            i32::MAX.wrapping_shr(32u32.wrapping_sub(bytes.wrapping_mul(8))).wrapping_shr(up);
        for own in all.iter_mut() {
            *own = (*own).clamp(!most, most).wrapping_shl(up);
        }
    } else if up > 0 {
        for own in all.iter_mut() {
            *own = own.wrapping_shl(up);
        }
    }
    Some(())
}

/// Whole numbers with bits that are stored by themselves.
fn stored(all: &mut [i32], low: Low, rest: Rest<'_>) -> Option<()> {
    let (mut bits, most) = (rest.bits, rest.limits[0]);
    let mut sum = u32::MAX;
    for own in all {
        let long = u32::BITS.wrapping_sub((if *own < 0 { !*own } else { *own }).leading_zeros());
        // (Of long ones the last bits may be left out, and are zeros.)
        let over =
            long.wrapping_add(low.stored).saturating_sub(if most > 0 { most } else { u32::MAX });
        let count = low.stored.saturating_sub(over);
        let own_bits = own.wrapping_shl(count) | bits.get(count).cast_signed();
        *own = low.put(own_bits.wrapping_shl(low.stored.wrapping_sub(count)));
        let (below, above) = (own.cast_unsigned() & 0xFFFF, own.cast_unsigned().wrapping_shr(16));
        sum = sum.wrapping_mul(9).wrapping_add(below.wrapping_mul(3)).wrapping_add(above);
    }
    (sum == rest.sum).then_some(())
}

/// How numbers with a point were made whole.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Point {
    /// The bits that were lost at their ends, by three bits: all ones; or all the same, which is told; or stored. And by two what is told of those
    /// that are nothing: some are very small, or below nothing.
    says: u8,
    /// They were moved down so far, and the largest had this exponent.
    up: u32,
    most: u32,
    /// The exponent of numbers from 1 to 2.
    one: i32,
}

impl Point {
    pub(crate) fn read(own: [u8; 4]) -> Self {
        let [says, up, most, one] = own;
        Self { says, up: u32::from(up & 31), most: most.into(), one: one.into() }
    }

    /// Some of a number was stored by itself.
    pub(crate) fn is_more(self) -> bool {
        self.is_same() || self.is_stored() || self.has_small()
    }

    fn is_ones(self) -> bool {
        self.says & 1 > 0
    }

    fn is_same(self) -> bool {
        self.says & 2 > 0
    }

    fn is_stored(self) -> bool {
        self.says & 4 > 0
    }

    fn has_small(self) -> bool {
        self.says & 8 > 0
    }

    fn has_less(self) -> bool {
        self.says & 16 > 0
    }
}

/// The parts of a number of 32 bits with a point: the bits after it, and where its exponent and its sign are.
const AFTER: u32 = (1 << 23) - 1;
/// (See above.)
const EXPONENT: u32 = 23;
/// (See above.)
const SIGN: u32 = 31;

fn joined(is_less: bool, exponent: u32, after: u32) -> u32 {
    u32::from(is_less).wrapping_shl(SIGN) | (exponent & 0xFF).wrapping_shl(EXPONENT) | after & AFTER
}

/// Makes numbers with a point of whole ones: their bits. `None` if they are not what they were.
pub(crate) fn pointed(all: &mut [i32], point: Point, rest: Option<Rest<'_>>) -> Option<()> {
    let mut rest = rest;
    let mut sum = u32::MAX;
    for own in all.iter_mut() {
        let size = own.wrapping_shl(point.up);
        let (is_less, size) = (size < 0, size.unsigned_abs());
        let made = match &mut rest {
            None if *own == 0 => 0,
            None => rough(is_less, size, point),
            Some(rest) if *own == 0 => nothing(point, &mut rest.bits),
            Some(rest) => exact(is_less, size, point, rest),
        };
        let parts = (made & AFTER).wrapping_mul(9);
        let parts = parts.wrapping_add((made.wrapping_shr(EXPONENT) & 0xFF).wrapping_mul(3));
        sum = sum.wrapping_mul(27).wrapping_add(parts).wrapping_add(made.wrapping_shr(SIGN));
        *own = made.cast_signed();
    }
    if rest.is_some_and(|rest| rest.sum != sum) {
        return None;
    }
    // (Those of which 1 is not the most: so they are all told by the same.)
    let by = 127i32.wrapping_sub(point.one);
    if by != 0 {
        for own in all.iter_mut() {
            *own = scaled(own.cast_unsigned(), by).cast_signed();
        }
    }
    Some(())
}

/// A number times a power of two.
fn scaled(own: u32, by: i32) -> u32 {
    let is_less = own.wrapping_shr(SIGN) == 1;
    let exponent = (own.wrapping_shr(EXPONENT) & 0xFF).cast_signed();
    match exponent.wrapping_add(by) {
        _ if exponent == 0 => 0,
        ..=0 => 0,
        up @ 1..=254 if exponent < 255 => joined(is_less, up.cast_unsigned(), own),
        _ => joined(is_less, 255, 0),
    }
}

/// One that is nothing, or so small that it became that.
fn nothing(point: Point, bits: &mut Bits<'_>) -> u32 {
    if point.has_small() && bits.flag() {
        let after = bits.get(23);
        let exponent = if point.most >= 25 { bits.get(8) } else { 0 };
        return joined(bits.flag(), exponent, after);
    }
    joined(point.has_small() && point.has_less() && bits.flag(), 0, 0)
}

/// How far a number has to be moved up to have a one before its point; or as far as there are exponents.
fn moved(size: u32, most: u32) -> (u32, u32) {
    let far = size.leading_zeros().saturating_sub(8);
    if far < most { (far, most.wrapping_sub(far)) } else { (most.saturating_sub(1), 0) }
}

fn exact(is_less: bool, size: u32, point: Point, rest: &mut Rest<'_>) -> u32 {
    /// What has no number: more than there is, or none at all.
    const NONE: u32 = 1 << 24;
    let bits = &mut rest.bits;
    if size == NONE {
        let after = if bits.flag() { bits.get(23) } else { 0 };
        return joined(is_less, 255, after);
    }
    let (up, exponent) = moved(size, point.most);
    let up = up & 31;
    let mut after = size.wrapping_shl(up);
    if up > 0 {
        let all = 1u32.wrapping_shl(up).wrapping_sub(1);
        if point.is_ones() || point.is_same() && bits.flag() {
            after |= all;
        } else if point.is_stored() {
            let [zeros, ones] = rest.limits;
            let over = if ones > 0 { up.saturating_sub(ones) } else { 0 };
            let zeros = zeros.max(over).min(up);
            after |= bits.get(up.wrapping_sub(zeros)).wrapping_shl(zeros) & all;
        }
    }
    joined(is_less, exponent, after)
}

/// Without the bits that are stored by themselves.
fn rough(is_less: bool, size: u32, point: Point) -> u32 {
    if size >= 1 << 24 {
        let down = 8u32.saturating_sub(size.leading_zeros());
        return joined(is_less, point.most.wrapping_add(down), size.wrapping_shr(down));
    }
    let (up, exponent) = moved(size, point.most);
    let ones = if point.is_ones() { 1u32.wrapping_shl(up & 31).wrapping_sub(1) } else { 0 };
    joined(is_less, exponent, size.wrapping_shl(up & 31) | ones)
}
