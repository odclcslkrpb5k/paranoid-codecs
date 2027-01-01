//! What WMV2 makes of the numbers of a block, and of blocks that are cut in two, each half with numbers of its own.
#![expect(clippy::many_single_char_names, reason = "parts of sums")]

/// How a block is cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Cut {
    #[default]
    Whole,
    /// Into an upper half and a lower one.
    Halves,
    /// Into a left one and a right one.
    Columns,
}

impl Cut {
    pub(super) fn of(own: usize) -> Self {
        match own {
            0 => Self::Whole,
            1 => Self::Halves,
            _ => Self::Columns,
        }
    }
}

/// The cosines of a wave of 8 samples, as [`paranoid_dct`] has them: of 1 to 7 sixteenths of half a turn, 2^14 times the square root of 2.
const EIGHT: [i32; 8] = [16383, 22725, 21407, 19266, 16383, 12873, 8867, 4520];
/// Half of what the second pass of a wave of 8 divides by, or a little less: 32 times the first of [`EIGHT`], as `paranoid-dct` has it too.
const EIGHT_HALF: i32 = 32 * 16383;
/// And of a wave of 4 samples: 2^11 times the square root of 2, and that by 2 cosines: of 1 and of 3 eighths of half a turn, by the square root of 2.
const FOUR: [i32; 3] = [2896, 3784, 1567];
/// The same 8 times as large, as blocks that are 4 wide have them. The two are not of one size, so neither are their roundings.
const FOUR_WIDE: [i32; 3] = [23170, 30274, 12540];

/// A wave of 8 samples: sums to which `half` is added, and which are divided by 2 to the power of `by`.
fn eight(own: [i32; 8], half: i32, by: u32) -> [i32; 8] {
    let [_, w1, w2, w3, w4, w5, w6, w7] = EIGHT;
    let sum = |by: [i32; 4], of: [i32; 4]| {
        by.iter().zip(of).fold(0i32, |sum, (by, own)| sum.wrapping_add(by.wrapping_mul(own)))
    };
    let less = i32::wrapping_neg;
    let [a, b, c, d, e, f, g, h] = own;
    let (even, odd) = ([a, c, e, g], [b, d, f, h]);
    let even = [
        sum([w4, w2, w4, w6], even),
        sum([w4, w6, less(w4), less(w2)], even),
        sum([w4, less(w6), less(w4), w2], even),
        sum([w4, less(w2), w4, less(w6)], even),
    ];
    let odd = [
        sum([w1, w3, w5, w7], odd),
        sum([w3, less(w7), less(w1), less(w5)], odd),
        sum([w5, less(w1), w7, w3], odd),
        sum([w7, less(w5), w3, less(w1)], odd),
    ];
    let mut to = [0; 8];
    let (first, last) = to.split_at_mut(4);
    for (((to, back), even), odd) in first.iter_mut().zip(last.iter_mut().rev()).zip(even).zip(odd)
    {
        let even = even.wrapping_add(half);
        *to = even.wrapping_add(odd).wrapping_shr(by);
        *back = even.wrapping_sub(odd).wrapping_shr(by);
    }
    to
}

/// And one of 4.
fn four([a, b, c, d]: [i32; 4], [half, long, short]: [i32; 3], by: u32) -> [i32; 4] {
    let (e, f) = (a.wrapping_add(c).wrapping_mul(half), a.wrapping_sub(c).wrapping_mul(half));
    let g = b.wrapping_mul(long).wrapping_add(d.wrapping_mul(short));
    let h = b.wrapping_mul(short).wrapping_sub(d.wrapping_mul(long));
    [e.wrapping_add(g), f.wrapping_add(h), f.wrapping_sub(h), e.wrapping_sub(g)]
        .map(|own| nearest(own, by))
}

#[inline]
fn nearest(own: i32, by: u32) -> i32 {
    own.wrapping_add(1i32.wrapping_shl(by.wrapping_sub(1))).wrapping_shr(by)
}

/// Cosines as above for waves of 8 samples in the transform of whole blocks: 2^11 times the square root of 2.
const WHOLE: [i32; 8] = [2048, 2841, 2676, 2408, 2048, 1609, 1108, 565];
/// Half the square root of 2, times 2^8.
const DIAGONAL: i32 = 181;

/// A line of 8 numbers as samples, in whole numbers as Wang's way has them, which MPEG-2's first public decoder made known. Products are divided by 2 to
/// the power of `early`, and the sums at the end by what is left of `by`. Every rounding matters, or films drift from what their makers saw.
fn line(own: [i32; 8], early: u32, by: u32) -> [i32; 8] {
    let [w0, w1, w2, w3, _, w5, w6, w7] = WHOLE;
    let [a, b, c, d, e, f, g, h] = own;
    let half = 1i32.wrapping_shl(early).wrapping_shr(1);
    let pair = |x: i32, by_x: i32, y: i32, by_y: i32| {
        let sum = x.wrapping_mul(by_x).wrapping_add(y.wrapping_mul(by_y));
        sum.wrapping_add(half).wrapping_shr(early)
    };
    let left = by.wrapping_sub(early);
    let most = w0.wrapping_shr(early);
    let middle = 1i32.wrapping_shl(left).wrapping_shr(1);
    let (a, e) = (a.wrapping_mul(most).wrapping_add(middle), e.wrapping_mul(most));
    let (sum, less) = (a.wrapping_add(e), a.wrapping_sub(e));
    let (far, near) = (pair(c, w2, g, w6), pair(c, w6, g, w2.wrapping_neg()));
    let even = [
        sum.wrapping_add(far),
        less.wrapping_add(near),
        less.wrapping_sub(near),
        sum.wrapping_sub(far),
    ];
    let (b, h) = (pair(b, w1, h, w7), pair(b, w7, h, w1.wrapping_neg()));
    let (f, d) = (pair(f, w5, d, w3), pair(f, w3, d, w5.wrapping_neg()));
    let (p, q) = (b.wrapping_sub(f), h.wrapping_sub(d));
    let turned = |own: i32| own.wrapping_mul(DIAGONAL).wrapping_add(128).wrapping_shr(8);
    let odd = [
        b.wrapping_add(f),
        turned(p.wrapping_add(q)),
        turned(p.wrapping_sub(q)),
        h.wrapping_add(d),
    ];
    let mut to = [0; 8];
    let (first, last) = to.split_at_mut(4);
    for (((to, back), even), odd) in first.iter_mut().zip(last.iter_mut().rev()).zip(even).zip(odd)
    {
        *to = even.wrapping_add(odd).wrapping_shr(left);
        *back = even.wrapping_sub(odd).wrapping_shr(left);
    }
    to
}

/// Rows for columns.
fn turned<T: Copy + Default>(all: &[[T; 8]; 8]) -> [[T; 8]; 8] {
    let mut to = [[T::default(); 8]; 8];
    for (x, own) in (0..8usize).zip(all) {
        for (to, own) in to.iter_mut().zip(own) {
            if let Some(to) = to.get_mut(x) {
                *to = *own;
            }
        }
    }
    to
}

/// The samples of a whole block, a row after the other, of its numbers, a column after the other.
pub(super) fn samples(all: &[i16; 64]) -> [[i16; 8]; 8] {
    let mut own = [[0; 8]; 8];
    for (to, from) in own.iter_mut().zip(all.as_chunks::<8>().0) {
        *to = from.map(i32::from);
    }
    // (Rows first, and then columns.)
    let rows = turned(&own).map(|own| line(own, 0, 8));
    let columns = turned(&rows).map(|own| line(own, 3, 17));
    turned(&columns).map(|own| own.map(super::blocks::short))
}

/// The same if only the first number is anything: halves go up, which they do not in the other transform.
pub(super) fn flat(first: i16) -> [[i16; 8]; 8] {
    [[first.saturating_add(4).wrapping_shr(3); 8]; 8]
}

/// Adds the samples of a half to what is there: `all` has its numbers, 8 of each row if it is 8 wide, and else 4.
pub(super) fn add(cut: Cut, all: &[i16; 64], to: &mut [u8], step: usize) {
    let mut rows = [[0i32; 8]; 8];
    // (Along the lines first, whichever is longer.)
    if cut == Cut::Halves {
        for (to, own) in rows.iter_mut().zip(all.as_chunks::<8>().0).take(4) {
            *to = eight(own.map(i32::from), 1024, 11);
        }
        for x in 0..8usize {
            let mut column = [0; 4];
            for (to, row) in column.iter_mut().zip(&rows) {
                *to = row.get(x).copied().unwrap_or(0);
            }
            for (row, own) in rows.iter_mut().zip(four(column, FOUR, 17)) {
                if let Some(to) = row.get_mut(x) {
                    *to = own;
                }
            }
        }
    } else {
        for (to, own) in rows.iter_mut().zip(all.as_chunks::<4>().0) {
            for (to, own) in to.iter_mut().zip(four(own.map(i32::from), FOUR_WIDE, 11)) {
                *to = own;
            }
        }
        for x in 0..4usize {
            let mut column = [0; 8];
            for (to, row) in column.iter_mut().zip(&rows) {
                *to = row.get(x).copied().unwrap_or(0);
            }
            for (row, own) in rows.iter_mut().zip(eight(column, EIGHT_HALF, 20)) {
                if let Some(to) = row.get_mut(x) {
                    *to = own;
                }
            }
        }
    }
    let (wide, high) = if cut == Cut::Halves { (8, 4) } else { (4, 8) };
    for (to, own) in to.chunks_mut(step.max(1)).zip(&rows).take(high) {
        for (to, own) in to.iter_mut().zip(own).take(wide) {
            *to = crate::motion::within(i32::from(*to).wrapping_add(*own));
        }
    }
}
