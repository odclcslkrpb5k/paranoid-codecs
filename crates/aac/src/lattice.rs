//! Points of the lattice of eight numbers, which USAC stores lines and the waves of seams with (ISO/IEC 23003-3, 7.13.7).

use crate::bits::Bits;
use crate::speech_numbers::{FAR, LEADERS, NEAR};

/// In how many ways the numbers after each can be ordered: those of 7, 6, 5 and so on.
const ORDERS: [i64; 8] = [5040, 720, 120, 24, 6, 2, 1, 1];
/// The last book that is a list: those after it are the third and the fourth, made larger.
const LISTED: u32 = 4;
/// The largest book: each two after the fourth are for numbers twice as large, and those of lines and of waves need no more than 16 bits.
const LARGEST: u32 = 32;

/// Eight numbers.
pub(crate) type Eight = [i32; 8];

/// Reads how many ones there are before a 0.
pub(crate) fn ones(bits: &mut Bits<'_>) -> Option<u32> {
    (0..LARGEST).find(|_| !bits.flag())
}

/// Reads a point of one of the books: of the first two there are no points but 0.
pub(crate) fn point(bits: &mut Bits<'_>, book: u32) -> Option<Eight> {
    if book < 2 {
        return Some([0; 8]);
    }
    if book > LARGEST {
        return None;
    }
    let larger = book.saturating_sub(LISTED.wrapping_sub(1)).wrapping_shr(1);
    let book = book.wrapping_sub(larger.wrapping_mul(2));
    let number = bits.read(u8::try_from(book.wrapping_mul(4)).ok()?);
    let own = listed(book, number)?;
    if larger == 0 {
        return Some(own);
    }
    let mut parts = [0; 8];
    for to in &mut parts {
        *to = i32::try_from(bits.read(u8::try_from(larger).ok()?)).ok()?;
    }
    let small = between(parts, larger);
    let mut all = own;
    for (to, small) in all.iter_mut().zip(small) {
        *to = to.wrapping_shl(larger).wrapping_add(small);
    }
    Some(all)
}

/// The point of a number in the lists: some numbers with some signs in some order.
fn listed(book: u32, number: u32) -> Option<Eight> {
    let list = if book == LISTED { FAR.as_slice() } else { NEAR.as_slice() };
    let at = list.partition_point(|own| u32::from(own.0) <= number).checked_sub(1)?;
    let (first, leader, signs) = list.get(at)?;
    let leader = LEADERS.get(usize::from(*leader))?;
    let mut signs = *signs;
    let mut own = [0i32; 8];
    for (to, from) in own.iter_mut().zip(leader) {
        *to = if signs & 0x80 == 0 { i32::from(*from) } else { i32::from(*from).wrapping_neg() };
        signs = signs.wrapping_shl(1);
    }
    // How often there is each, those that are the same being next to each other.
    let mut each = [(0i32, 0i64); 8];
    let mut places = each.iter_mut();
    let mut before: Option<&mut (i32, i64)> = None;
    let mut same = 1i64;
    for own in own {
        match &mut before {
            Some(before) if before.0 == own => {
                before.1 = before.1.wrapping_add(1);
                same = same.wrapping_mul(before.1);
            }
            _ => {
                before = places.next();
                if let Some(before) = &mut before {
                    **before = (own, 1);
                }
            }
        }
    }
    let mut left = i64::from(number.wrapping_sub(u32::from(*first))).wrapping_mul(same);
    let mut by = 1i64;
    for (to, orders) in own.iter_mut().zip(ORDERS) {
        let size = by.wrapping_mul(orders);
        for (value, count) in &mut each {
            let own = count.wrapping_mul(size);
            if left < own {
                *to = *value;
                by = by.wrapping_mul(*count);
                *count = count.wrapping_sub(1);
                break;
            }
            left = left.wrapping_sub(own);
        }
    }
    Some(own)
}

/// The point of the lattice between those that are `2^larger` times as far apart.
fn between(parts: Eight, larger: u32) -> Eight {
    let last = parts[7];
    let mut own = parts.map(|own| own.wrapping_mul(2).wrapping_add(last));
    own[7] = last;
    let sum =
        parts.iter().skip(1).take(6).fold(0i32, |all, own| all.wrapping_add(own.wrapping_mul(2)));
    own[0] = last.wrapping_add(parts[0].wrapping_mul(4)).wrapping_add(sum);
    let mut far = own;
    far[0] = far[0].wrapping_sub(2);
    let size = 1i32.wrapping_shl(larger);
    let mut left = far.map(|own| own & size.wrapping_sub(1));
    // (Only here what is left has the sign of the number.)
    if far[0] < 0 && left[0] > 0 {
        left[0] = left[0].wrapping_sub(size);
    }
    let far = far.map(|own| own.wrapping_shr(larger));
    let (one, near) = nearest(far, left, size);
    let mut other = far;
    for (own, left) in other.iter_mut().zip(&mut left) {
        if *own == 0 && *left != 0 {
            *left = left.wrapping_sub(size);
        } else {
            *own = own.wrapping_sub(1);
        }
    }
    let (two, nearer) = nearest(other, left, size);
    let two = two.map(|own| own.wrapping_add(1));
    let best = if near < nearer { one } else { two };
    for (own, best) in own.iter_mut().zip(best) {
        *own = own.wrapping_sub(size.wrapping_mul(best));
    }
    own
}

/// The nearest of the points whose numbers are even and add up to a multiple of 4, and how far it is.
fn nearest(from: Eight, mut left: Eight, size: i32) -> (Eight, i64) {
    let mut to = from;
    for (to, left) in to.iter_mut().zip(&mut left) {
        let own = *to;
        let half = own.unsigned_abs().wrapping_add(1).wrapping_shr(1).wrapping_shl(1);
        let half = i32::try_from(half).unwrap_or(0);
        *to = if own < 0 { half.wrapping_neg() } else { half };
        if own & 1 != 0 {
            *left = if own < 0 { size.wrapping_sub(*left) } else { left.wrapping_sub(size) };
        }
    }
    let sum = to.iter().fold(0i32, |all, own| all.wrapping_add(*own));
    if sum & 3 != 0 {
        let mut far = 0;
        for left in &left {
            far = far.max(left.unsigned_abs());
        }
        let most = to.iter_mut().zip(&mut left).find(|own| own.1.unsigned_abs() == far);
        if let Some((to, left)) = most {
            let by = if *left < 0 { -2 } else { 2 };
            *to = to.wrapping_add(by);
            *left = left.wrapping_sub(size.wrapping_mul(by));
        }
    }
    let far = left.iter().fold(0i64, |all, own| {
        let own = i64::from(*own);
        all.wrapping_add(own.wrapping_mul(own))
    });
    (to, far)
}
