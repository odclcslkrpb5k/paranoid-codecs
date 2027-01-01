//! The numbers of a block of 4 by 4 samples, and what they stand for.

use crate::bits::Bits;
use crate::tables::Codes;

/// The numbers of a block, a row after the other.
pub(crate) type Numbers = [i32; 16];

/// Reads numbers, each with its place in `order`, until a 0 says that there are no more; the first is for place `at`. `None` if there are more than places.
#[inline]
pub(crate) fn read(
    bits: &mut Bits<'_>,
    codes: &Codes,
    (order, at): (&[(u8, u8)], usize),
    scale: i32,
    to: &mut Numbers,
) -> Option<()> {
    let mut at = at;
    loop {
        let own = bits.woven()?;
        if own == 0 {
            return Some(());
        }
        let code = own.wrapping_add(1).wrapping_shr(1);
        let few = usize::try_from(code).ok().and_then(|own| codes.first.get(own));
        let (noughts, size) = if let Some((noughts, size)) = few {
            (usize::from(*noughts), i32::from(*size))
        } else {
            let own = 1u32.wrapping_shl(codes.low).wrapping_sub(1) & code;
            let noughts = usize::try_from(own).ok()?;
            let size = i32::try_from(code.wrapping_shr(codes.low)).ok()?;
            (noughts, size.wrapping_add((*codes.less.get(noughts)?).into()))
        };
        at = at.wrapping_add(noughts);
        let (x, y) = *order.get(at)?;
        at = at.wrapping_add(1);
        let size = if own & 1 == 0 { size.wrapping_neg() } else { size };
        let place = usize::from(y).wrapping_mul(4).wrapping_add(x.into());
        *to.get_mut(place)? = size.wrapping_mul(scale);
    }
}

/// Four numbers as four values.
#[inline]
fn turned([a, b, c, d]: [i32; 4]) -> [i32; 4] {
    let sum = a.wrapping_add(c).wrapping_mul(13);
    let less = a.wrapping_sub(c).wrapping_mul(13);
    let one = b.wrapping_mul(7).wrapping_sub(d.wrapping_mul(17));
    let two = b.wrapping_mul(17).wrapping_add(d.wrapping_mul(7));
    [sum.wrapping_add(two), less.wrapping_add(one), less.wrapping_sub(one), sum.wrapping_sub(two)]
}

/// Both ways. The values come a row after the other.
#[inline]
pub(crate) fn values(own: &Numbers) -> [[i32; 4]; 4] {
    let (rows, _) = own.as_chunks::<4>();
    let &[a, b, c, d] = rows else { return [[0; 4]; 4] };
    let (a, b, c, d) = (turned(a), turned(b), turned(c), turned(d));
    let mut across = [[0; 4]; 4];
    for (((to, a), b), (c, d)) in across.iter_mut().zip(a).zip(b).zip(c.into_iter().zip(d)) {
        *to = turned([a, b, c, d]);
    }
    let [a, b, c, d] = across;
    let mut to = [[0; 4]; 4];
    for (((to, a), b), (c, d)) in to.iter_mut().zip(a).zip(b).zip(c.into_iter().zip(d)) {
        *to = [a, b, c, d];
    }
    to
}

/// Half of a value: what is cut off when it is a sample again.
pub(crate) const HALF: i32 = 1 << 19;

/// The nearest value a sample can have.
#[inline]
fn within(v: i32) -> u8 {
    u8::try_from(v.clamp(0, 255)).unwrap_or(0)
}

/// Adds what a block's numbers stand for to the samples there are.
#[inline]
pub(crate) fn add(own: &Numbers, to: &mut [u8], step: usize) {
    let rows = to.chunks_mut(step.max(1)).filter_map(|row| row.first_chunk_mut::<4>());
    let [first, rest @ ..] = own;
    if rest.iter().all(|own| *own == 0) {
        let more = first.wrapping_mul(13 * 13).wrapping_add(HALF).wrapping_shr(20);
        if more != 0 {
            for to in rows.take(4).flatten() {
                *to = within(i32::from(*to).wrapping_add(more));
            }
        }
        return;
    }
    for (to, own) in rows.zip(values(own)) {
        for (to, own) in to.iter_mut().zip(own) {
            let more = own.wrapping_add(HALF).wrapping_shr(20);
            *to = within(i32::from(*to).wrapping_add(more));
        }
    }
}
