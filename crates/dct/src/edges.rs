//! The edges of blocks made smooth, in pictures as others are made of them (ITU-T H.263, annex J).

/// How strong that is, by the scale of the block (table J.2).
const STRENGTH: [i16; 32] = [
    0, 1, 1, 2, 2, 3, 3, 4, 4, 4, 5, 5, 6, 6, 7, 7, 7, 8, 8, 8, 9, 9, 9, 10, 10, 10, 11, 11, 11,
    12, 12, 12,
];

/// Four samples across an edge, of which the first two are in one block (§J.3).
#[inline]
fn four([a, b, c, d]: [u8; 4], strength: i16) -> [u8; 4] {
    let [a, b, c, d] = [a, b, c, d].map(i16::from);
    let far = a.wrapping_sub(d).wrapping_add(c.wrapping_sub(b).wrapping_mul(4)).wrapping_div(8);
    // As much as they are apart; and less again where that is so much that it is no fault.
    let size = far.wrapping_abs();
    let over = size.wrapping_sub(strength).wrapping_mul(2).max(0);
    let size = size.wrapping_sub(over).max(0);
    let first = if far < 0 { size.wrapping_neg() } else { size };
    let most = size.wrapping_shr(1);
    let second = a.wrapping_sub(d).wrapping_div(4).max(most.wrapping_neg()).min(most);
    [a.wrapping_sub(second), b.wrapping_add(first), c.wrapping_sub(first), d.wrapping_add(second)]
        .map(|own| u8::try_from(own.clamp(0, 255)).unwrap_or(0))
}

/// The scale by which an edge is smoothed: that of the block after it, or, if nothing was told of that, of the one before; 0 if of neither.
fn strength(before: u8, after: u8, of: impl Fn(i32) -> i32) -> i16 {
    let own = of(i32::from(if after > 0 { after } else { before }));
    usize::try_from(own).ok().and_then(|own| STRENGTH.get(own)).copied().unwrap_or(0)
}

/// Makes all edges of blocks smooth, in the three planes of a picture that has one sample of each colour for four: first those between rows, then those
/// between columns. `across` is how many macroblocks a row has; `scales` has the scale of each macroblock, and 0 if nothing was told of it; and `colour`
/// makes of a scale the one that colours have.
pub fn smooth(
    planes: &mut [Vec<u8>; 3],
    across: usize,
    scales: &[u8],
    colour: impl Fn(i32) -> i32,
) {
    for (samples, plane) in planes.iter_mut().zip(0..3usize) {
        // Blocks to a macroblock each way, as a power of two.
        let bits = u32::from(plane == 0);
        let wide = if plane == 0 { 16 } else { 8 };
        let step = across.saturating_mul(wide);
        let high = samples.len().checked_div(step).unwrap_or(0);
        let strength = |before, after| {
            strength(before, after, |own| if plane == 0 { own } else { colour(own) })
        };
        let of = |row: usize| {
            let start = row.wrapping_shr(bits).saturating_mul(across);
            scales.get(start..).unwrap_or_default()
        };
        for (row, before) in (1..high.wrapping_shr(3)).zip(0..usize::MAX) {
            let start = row.saturating_mul(8).saturating_sub(2).saturating_mul(step);
            let lines = samples.get_mut(start..).unwrap_or_default();
            let Some((a, rest)) = lines.split_at_mut_checked(step) else { continue };
            let Some((b, rest)) = rest.split_at_mut_checked(step) else { continue };
            let Some((c, d)) = rest.split_at_mut_checked(step) else { continue };
            let all = a.chunks_mut(wide).zip(b.chunks_mut(wide)).zip(c.chunks_mut(wide));
            let all = all.zip(d.chunks_mut(wide)).zip(of(before)).zip(of(row));
            for (((((a, b), c), d), before), after) in all.take(across) {
                let strength = strength(*before, *after);
                if strength == 0 {
                    continue;
                }
                for (((a, b), c), d) in a.iter_mut().zip(b).zip(c).zip(d) {
                    [*a, *b, *c, *d] = four([*a, *b, *c, *d], strength);
                }
            }
        }
        for (line, row) in samples.chunks_mut(step.max(1)).zip(0..usize::MAX) {
            let own = of(row.wrapping_shr(3));
            // (From two samples before each edge on. The last has eight after those, and so ten to the end.)
            let rest = line.get_mut(6..).unwrap_or_default();
            for (eight, block) in rest.as_chunks_mut::<8>().0.iter_mut().zip(0..usize::MAX) {
                let of = |block: usize| own.get(block.wrapping_shr(bits)).copied().unwrap_or(0);
                let strength = strength(of(block), of(block.wrapping_add(1)));
                if strength > 0 {
                    let [a, b, c, d, ..] = eight;
                    [*a, *b, *c, *d] = four([*a, *b, *c, *d], strength);
                }
            }
        }
    }
}
