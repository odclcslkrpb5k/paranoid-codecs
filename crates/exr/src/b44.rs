//! B44: halves in squares of 4 by 4, each in 14 bytes, or 3 when all are the same.

use crate::half::{from_half, to_half};
use crate::head::Kind;
use crate::unpack::Block;
use crate::{Error, Meter};

/// Units of work a square, and more for one whose numbers are bent.
const SQUARE_WORK: u64 = 24;
const BENT_WORK: u64 = 200;

/// Numbers are stored so that they are in order, those less than 0 too.
fn ordered(v: u16) -> u16 {
    if v & 0x8000 == 0 { !v } else { v & 0x7FFF }
}

/// One square, its rows one after the other: the first number, and how far each is from the one above or before.
fn square(bytes: [u8; 14]) -> [u16; 16] {
    let [a, b, rest @ ..] = bytes;
    // 16 numbers of 6 bits, of which the first says by how much the others are to be multiplied.
    let mut bits = 0u128;
    for v in rest {
        bits = bits.wrapping_shl(8) | u128::from(v);
    }
    let six = |i: u32| u16::try_from(bits.wrapping_shr(90u32.wrapping_sub(i.wrapping_mul(6))) & 63);
    let six = |i: u32| six(i).unwrap_or(0);
    let shift = u32::from(six(0));
    let step = |from: u16, i: u32| {
        from.wrapping_add(six(i).checked_shl(shift).unwrap_or(0))
            .wrapping_sub(0x20u16.checked_shl(shift).unwrap_or(0))
    };
    let mut out = [0u16; 16];
    // Down the first column, then across.
    let mut v = u16::from_be_bytes([a, b]);
    let mut first = [v; 4];
    for (slot, i) in first.iter_mut().skip(1).zip(1..) {
        v = step(v, i);
        *slot = v;
    }
    for ((row, first), y) in out.as_chunks_mut::<4>().0.iter_mut().zip(first).zip(0..) {
        let mut v = first;
        for (slot, x) in row.iter_mut().zip(0u32..4) {
            if x > 0 {
                v = step(v, x.wrapping_mul(4).wrapping_add(y));
            }
            *slot = ordered(v);
        }
    }
    out
}

/// A piece packed so, into its channels, one after the other.
pub(crate) fn unpack(
    data: &[u8],
    block: &Block<'_>,
    out: &mut [u8],
    meter: &mut Meter,
) -> Result<bool, Error> {
    let (mut rest, mut out) = (data, out);
    for plane in block.planes() {
        let Some((own, after)) = out.split_at_mut_checked(plane.len()) else { return Ok(false) };
        out = after;
        if plane.kind != Kind::Half {
            // (Only halves are packed.)
            let (from, after) = rest.split_at_checked(own.len()).unwrap_or((rest, &[]));
            rest = after;
            own.iter_mut().zip(from).for_each(|(slot, &v)| *slot = v);
            if from.len() < own.len() {
                return Ok(false);
            }
            continue;
        }
        let row = plane.row();
        let squares = plane.columns.div_ceil(4).saturating_mul(plane.rows.div_ceil(4));
        meter.each(squares, if plane.even { BENT_WORK } else { SQUARE_WORK })?;
        for rows in own.chunks_mut(row.saturating_mul(4).max(1)) {
            for x in (0..plane.columns).step_by(4) {
                let flat = rest.get(2).is_some_and(|&v| v >= 13 << 2);
                let mut four = if flat {
                    let Some((&[a, b, _], after)) = rest.split_first_chunk() else {
                        return Ok(false);
                    };
                    rest = after;
                    [ordered(u16::from_be_bytes([a, b])); 16]
                } else {
                    let Some((&bytes, after)) = rest.split_first_chunk() else { return Ok(false) };
                    rest = after;
                    square(bytes)
                };
                if plane.even {
                    four = four.map(bent);
                }
                for (row, own) in rows.chunks_mut(row.max(1)).zip(four.as_chunks::<4>().0) {
                    let slots = row.get_mut(x.saturating_mul(2)..).unwrap_or_default();
                    for (slot, v) in slots.as_chunks_mut::<2>().0.iter_mut().zip(own) {
                        *slot = v.to_le_bytes();
                    }
                }
            }
        }
    }
    Ok(true)
}

/// Numbers in proportion to what is seen were stored as powers of them.
fn bent(v: u16) -> u16 {
    let v = from_half(v);
    if v.is_finite() && v > 0.0 { to_half(8.0 * v.ln()) } else { 0 }
}
