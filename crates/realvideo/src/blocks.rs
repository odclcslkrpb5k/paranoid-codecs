//! The numbers of a block of 4 by 4 samples, and what they stand for.
#![expect(clippy::many_single_char_names, reason = "sixteen numbers, one after the other")]

use crate::bits::Bits;
use crate::codes::{ALONE, MOVED, Set, Use};

/// The numbers of a block, a row after the other.
pub(crate) type Numbers = [i16; 16];

/// Numbers of base 3 as codes tell four of them at once (of the first also 3): two bits for each, the first the highest.
const DIGITS: [u8; 108] = {
    let mut own = [0; 108];
    let mut at = 0u8;
    while at < 108 {
        #[expect(clippy::indexing_slicing, clippy::as_conversions, reason = "when compiled")]
        {
            own[at as usize] = (at / 27) << 6 | (at / 9 % 3) << 4 | (at / 3 % 3) << 2 | (at % 3);
        }
        at = at.wrapping_add(1);
    }
    own
};

/// Which set of codes is for a scale, of blocks made of nothing else, and of others.
const SETS: [[u8; 32]; 2] = [
    [
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 3, 4, 4, 4, 4, 4,
        0, 0,
    ],
    [
        0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 6, 6, 6,
        6, 6,
    ],
];

/// The codes for a scale, and for what a piece says of them besides.
pub(crate) fn set(scale: u8, codes: u32, is_moved: bool) -> &'static Set {
    let more = match codes {
        2 if scale < 19 => 10,
        0 => 0,
        _ if scale < 26 => 5,
        _ => 0,
    };
    let own = usize::from(scale.wrapping_add(more));
    let [alone, moved] = &SETS;
    let number = |all: &[u8; 32]| usize::from(all.get(own).copied().unwrap_or(0));
    let ([first, ..], [other, ..]) = (&ALONE, &MOVED);
    if is_moved {
        MOVED.get(number(moved)).unwrap_or(other)
    } else {
        ALONE.get(number(alone)).unwrap_or(first)
    }
}

fn digits(own: usize) -> u8 {
    DIGITS.get(own).copied().unwrap_or(0)
}

/// Which blocks of a macroblock have numbers: a bit for each of the 16 of brightness, a row after the other, and for four of each colour.
pub(crate) fn pattern(bits: &mut Bits<'_>, set: &Set, is_whole: bool) -> (u16, u8) {
    let ([own, whole], [quarters, of_whole]) = (set.patterns, set.quarters);
    let (book, quarters) = if is_whole { (whole, of_whole) } else { (own, quarters) };
    let all = book.read(bits);
    let which = u32::try_from(all & 15).unwrap_or(0);
    let many = usize::try_from(which.count_ones()).unwrap_or(0).saturating_sub(1);
    let mut light = 0u16;
    if let Some(quarter) = quarters.get(many) {
        for (bit, at) in [(8, 0), (4, 2), (2, 8), (1, 10)] {
            if which & bit > 0 {
                // (Its four blocks, the first the highest bit.)
                let own = quarter.read(bits);
                for (bit, place) in [(8, 0), (4, 1), (2, 4), (1, 5)] {
                    if own & bit > 0 {
                        light |= 1u16.wrapping_shl(place).wrapping_shl(at);
                    }
                }
            }
        }
    }
    let mut colour = 0u8;
    let all = digits(all.wrapping_shr(4));
    for (place, down) in [(1u8, 6), (2, 4), (4, 2), (8, 0)] {
        match all.wrapping_shr(down) & 3 {
            0 => {}
            // One of both: a 1 says the first.
            1 if bits.flag() => colour |= place,
            1 => colour |= place.wrapping_shl(4),
            _ => colour |= place.wrapping_mul(0x11),
        }
    }
    (light, colour)
}

/// By how much a block's numbers are multiplied, in 16ths: the first, the two beside it, and all others.
pub(crate) type Scales = [i32; 3];

/// Reads one number.
#[inline]
fn number(bits: &mut Bits<'_>, set: &Set, own: u8, most: u8, scale: i32) -> i16 {
    if own == 0 {
        return 0;
    }
    let mut size = i32::from(own);
    if own == most {
        let more = set.more.read(bits);
        let long = u32::try_from(more).unwrap_or(0).saturating_sub(23);
        let more = i32::try_from(more).unwrap_or(0);
        let more = if long > 0 {
            let low = i32::try_from(bits.read(long)).unwrap_or(0);
            22i32.wrapping_add(1i32.wrapping_shl(long) | low)
        } else {
            more
        };
        size = size.wrapping_add(more);
    }
    let size = if bits.flag() { size.wrapping_neg() } else { size };
    let own = size.wrapping_mul(scale).wrapping_add(8).wrapping_shr(4);
    // (What no picture needs is cut off as others do.)
    let [a, b, ..] = own.to_le_bytes();
    i16::from_le_bytes([a, b])
}

/// Reads a block. Whether it has any numbers but the first.
pub(crate) fn read(
    bits: &mut Bits<'_>,
    set: &Set,
    of: Use,
    [first, beside, others]: Scales,
) -> (Numbers, bool) {
    let [colour, own, part, firsts] = set.firsts;
    let ([light_second, colour_second], [light_fourth, colour_fourth]) = (set.seconds, set.fourths);
    let (book, second, fourth) = match of {
        Use::Colour => (colour, colour_second, colour_fourth),
        Use::Own => (own, light_second, light_fourth),
        Use::Part => (part, light_second, light_fourth),
        Use::Firsts => (firsts, light_second, light_fourth),
    };
    let all = book.read(bits);
    let which = all & 7;
    let sizes = digits(all.wrapping_shr(3));
    // Two bits of it each.
    let size = |all: u8, down: u32| all.wrapping_shr(down) & 3;
    let mut to: Numbers = [0; 16];
    let [a, b, c, d, e, f, g, h, i, j, k, l, m, n, o, p] = &mut to;
    *a = number(bits, set, size(sizes, 6), 3, first);
    if sizes & 63 > 0 {
        *b = number(bits, set, size(sizes, 4), 2, beside);
        *e = number(bits, set, size(sizes, 2), 2, beside);
        *f = number(bits, set, size(sizes, 0), 2, others);
    }
    let mut quarter = |book: &crate::codes::Book<108>, to: [&mut i16; 4]| {
        let sizes = digits(book.read(bits));
        for ((to, down), most) in to.into_iter().zip([6, 4, 2, 0]).zip([3, 2, 2, 2]) {
            *to = number(bits, set, size(sizes, down), most, others);
        }
    };
    if which & 4 > 0 {
        quarter(second, [c, d, g, h]);
    }
    if which & 2 > 0 {
        // (Down before across.)
        quarter(second, [i, m, j, n]);
    }
    if which & 1 > 0 {
        quarter(fourth, [k, l, o, p]);
    }
    (to, sizes & 63 > 0 || which > 0)
}

/// Four numbers as four values; `by` is what they are multiplied by.
#[inline]
fn turned([a, b, c, d]: [i32; 4], [even, high, low]: [i32; 3], more: i32) -> [i32; 4] {
    let sum = a.wrapping_add(c).wrapping_mul(even).wrapping_add(more);
    let less = a.wrapping_sub(c).wrapping_mul(even).wrapping_add(more);
    let one = b.wrapping_mul(low).wrapping_sub(d.wrapping_mul(high));
    let two = b.wrapping_mul(high).wrapping_add(d.wrapping_mul(low));
    [sum.wrapping_add(two), less.wrapping_add(one), less.wrapping_sub(one), sum.wrapping_sub(two)]
}

/// What numbers are multiplied by on their way to samples.
const TURN: [i32; 3] = [13, 17, 7];
/// And the second time for the block of first numbers: three times as much.
const TURN_FIRSTS: [i32; 3] = [39, 51, 21];

/// Both ways: columns first. The values come a row after the other.
#[inline]
fn values(own: &Numbers, by: [i32; 3], more: i32) -> [[i32; 4]; 4] {
    let [a, b, c, d] = [0, 1, 2, 3].map(|x| {
        let at =
            |y: usize| i32::from(own.get(y.wrapping_mul(4).wrapping_add(x)).copied().unwrap_or(0));
        turned([at(0), at(1), at(2), at(3)], TURN, 0)
    });
    let row = |y: usize| {
        let of = |own: &[i32; 4]| own.get(y).copied().unwrap_or(0);
        turned([of(&a), of(&b), of(&c), of(&d)], by, more)
    };
    [row(0), row(1), row(2), row(3)]
}

/// What a block of first numbers stands for.
pub(crate) fn firsts(own: &Numbers) -> [i16; 16] {
    let mut to = [0; 16];
    let all = values(own, TURN_FIRSTS, 0);
    for (to, own) in to.iter_mut().zip(all.as_flattened()) {
        let [a, b, ..] = own.wrapping_shr(11).to_le_bytes();
        *to = i16::from_le_bytes([a, b]);
    }
    to
}

/// The nearest value a sample can have.
#[inline]
fn within(v: i32) -> u8 {
    u8::try_from(v.clamp(0, 255)).unwrap_or(0)
}

/// Adds what a block's numbers stand for to the samples there are.
#[inline]
pub(crate) fn add(own: &Numbers, is_flat: bool, to: &mut [u8], step: usize) {
    let rows = to.chunks_mut(step.max(1)).filter_map(|row| row.first_chunk_mut::<4>());
    if is_flat {
        let [first, ..] = *own;
        let more = i32::from(first).wrapping_mul(13 * 13).wrapping_add(0x200).wrapping_shr(10);
        if more != 0 {
            for to in rows.take(4).flatten() {
                *to = within(i32::from(*to).wrapping_add(more));
            }
        }
        return;
    }
    for (to, own) in rows.zip(values(own, TURN, 0x200)) {
        for (to, own) in to.iter_mut().zip(own) {
            *to = within(i32::from(*to).wrapping_add(own.wrapping_shr(10)));
        }
    }
}
