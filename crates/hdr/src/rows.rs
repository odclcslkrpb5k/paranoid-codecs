//! Rows of pixels, packed in one of two ways or not at all; and what a pixel's four bytes are.

/// What an exponent is worth, for a colour of 0 to 255: two to the power of what it is more than 136.
pub(crate) fn scales() -> [f32; 256] {
    let mut all = [0.0; 256];
    // (0 is no light at all.)
    for (slot, exponent) in all.iter_mut().skip(1).zip(1u8..=255) {
        *slot = (f32::from(exponent) - 136.0).exp2();
    }
    all
}

/// Three colours and the exponent they have together. (Radiance cuts off what is less than a step, so what was
/// there was half a step more than what is stored, as it is likely, and Radiance has it so.)
pub(crate) fn light([r, g, b, exponent]: [u8; 4], scales: &[f32; 256]) -> [f32; 3] {
    let scale = scales.get(usize::from(exponent)).copied().unwrap_or(0.0);
    [r, g, b].map(|v| (f32::from(v) + 0.5) * scale)
}

/// The next row; how many of its pixels were there.
pub(crate) fn unpack(rest: &mut &[u8], row: &mut [[u8; 4]]) -> usize {
    match **rest {
        // Reds of the whole row, then greens and so on, with a mark that also says how long it is.
        [2, 2, high @ 0..=127, low, ref after @ ..]
            if usize::from(u16::from_be_bytes([high, low])) == row.len()
                && (8..32_768).contains(&row.len()) =>
        {
            *rest = after;
            apart(rest, row)
        }
        _ => together(rest, row),
    }
}

fn apart(rest: &mut &[u8], row: &mut [[u8; 4]]) -> usize {
    // What a cut row lacks is not of any colour yet: without exponents there is no light.
    for pixel in row.iter_mut() {
        *pixel = [0; 4];
    }
    let mut known = 0;
    for which in 0..4 {
        known = 0;
        let mut slots = row.iter_mut().filter_map(|pixel| pixel.get_mut(which));
        let len = slots.size_hint().1.unwrap_or(0);
        while known < len {
            let Some((&count, after)) = rest.split_first() else { return known.min(done(which)) };
            *rest = after;
            // More than 128: so many less 128 of the same. Else so many as they are.
            if count > 128 {
                let Some((&v, after)) = rest.split_first() else { return known.min(done(which)) };
                *rest = after;
                let count = usize::from(count & 127);
                slots.by_ref().take(count).for_each(|slot| *slot = v);
                known = known.saturating_add(count);
            } else {
                let (own, after) = rest.split_at_checked(count.into()).unwrap_or((rest, &[]));
                *rest = after;
                own.iter().zip(slots.by_ref()).for_each(|(&v, slot)| *slot = v);
                known = known.saturating_add(own.len());
                if own.len() < usize::from(count) || count == 0 {
                    return known.min(done(which));
                }
            }
        }
    }
    known.min(row.len())
}

/// Whether what is known of a row is of use when it ends in this one of its four parts: only in the last.
fn done(which: usize) -> usize {
    if which == 3 { usize::MAX } else { 0 }
}

/// Pixels one after the other, where one of 1, 1, 1 is so many of the one before.
fn together(rest: &mut &[u8], row: &mut [[u8; 4]]) -> usize {
    let len = row.len();
    let mut slots = row.iter_mut();
    let mut last = [0; 4];
    let mut shift = 0u32;
    while slots.len() > 0 {
        let Some((&pixel, after)) = rest.split_first_chunk::<4>() else { break };
        *rest = after;
        if let [1, 1, 1, count] = pixel {
            // (More of them right after are the higher digits.)
            let count = usize::from(count).checked_shl(shift).unwrap_or(0);
            slots.by_ref().take(count).for_each(|slot| *slot = last);
            shift = shift.saturating_add(8);
        } else {
            last = pixel;
            shift = 0;
            if let Some(slot) = slots.next() {
                *slot = pixel;
            }
        }
    }
    len.saturating_sub(slots.len())
}
