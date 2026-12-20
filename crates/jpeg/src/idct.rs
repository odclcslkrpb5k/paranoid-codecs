//! Inverse DCTs, bit-exact with libjpeg's (docs/plan.md §4.2): the accurate integer 8×8
//! (`jidctint.c`, `jpeg_idct_islow`) and the reduced-size 4×4, 2×2 and 1×1 (`jidctred.c`) that
//! decode at 1/2, 1/4 and 1/8 scale straight from the coefficients.
//!
//! The algorithms are the Loeffler–Ligtenberg–Moschytz IDCT and its reduced forms, as the
//! Independent JPEG Group implemented them; this is our own code computing the same integers,
//! so that our output equals libjpeg-turbo's (`djpeg`), the conformance reference. Arithmetic is
//! in `Wrapping<i64>`, as C's `long` (JLONG): exact for every valid stream, and the same wrap
//! as C for a hostile one rather than a panic.

#![expect(
    clippy::similar_names,
    clippy::many_single_char_names,
    reason = "the names are libjpeg's (tmp10, z1, ...), so the code reads against it line by line"
)]

use std::num::Wrapping;

type W = Wrapping<i64>;

/// Fixed-point precision of the multipliers, and the extra precision kept between passes.
const CONST_BITS: usize = 13;
const PASS1_BITS: usize = 2;

/// The multipliers, `round(x × 2^13)` for the cosine terms the IDCTs use (jidctint.c and
/// jidctred.c give the same values).
const FIX_0_211164243: i64 = 1730;
const FIX_0_298631336: i64 = 2446;
const FIX_0_390180644: i64 = 3196;
const FIX_0_509795579: i64 = 4176;
const FIX_0_541196100: i64 = 4433;
const FIX_0_601344887: i64 = 4926;
const FIX_0_720959822: i64 = 5906;
const FIX_0_765366865: i64 = 6270;
const FIX_0_850430095: i64 = 6967;
const FIX_0_899976223: i64 = 7373;
const FIX_1_061594337: i64 = 8697;
const FIX_1_175875602: i64 = 9633;
const FIX_1_272758580: i64 = 10426;
const FIX_1_451774981: i64 = 11893;
const FIX_1_501321110: i64 = 12299;
const FIX_1_847759065: i64 = 15137;
const FIX_1_961570560: i64 = 16069;
const FIX_2_053119869: i64 = 16819;
const FIX_2_172734803: i64 = 17799;
const FIX_2_562915447: i64 = 20995;
const FIX_3_072711026: i64 = 25172;
const FIX_3_624509785: i64 = 29692;

fn w(v: i64) -> W {
    Wrapping(v)
}

/// `(x + 2^(n-1)) >> n`, libjpeg's DESCALE.
fn descale(x: W, n: usize) -> W {
    (x + w(1i64.wrapping_shl(u32::try_from(n).unwrap_or(1).wrapping_sub(1)))) >> n
}

/// C's `(int)` of a long: the low 32 bits, sign-extended.
fn to_int(x: W) -> W {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "C's (int) cast of a long, which libjpeg's workspace stores: wraps the same"
    )]
    let v = x.0 as i32;
    w(i64::from(v))
}

/// libjpeg's post-IDCT range limit (jdmaster.c, `prepare_range_limit_table`), as its table: for
/// an index `x & 1023`, the value plus 128 clamped to 0..=255 within ±512, and beyond that the
/// table's wrap. Built when compiling (a fault here is a compile error, not a panic).
#[expect(
    clippy::indexing_slicing,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    reason = "a const table: i < 1024, and each value is within 0..=255 for its range"
)]
static RANGE_LIMIT: [u8; 1024] = {
    let mut t = [0u8; 1024];
    let mut i = 0;
    while i < 1024 {
        t[i] = match i {
            0..=127 => (i + 128) as u8,
            128..=511 => 255,
            512..=895 => 0,
            _ => (i - 896) as u8,
        };
        i += 1;
    }
    t
};

#[inline]
fn range_limit(x: W) -> u8 {
    #[expect(clippy::as_conversions, clippy::cast_sign_loss, reason = "x & 1023 is 0..=1023")]
    let i = (x.0 & 1023) as usize;
    RANGE_LIMIT.get(i).copied().unwrap_or(0)
}

// The loads and stores below index fixed 64-entry arrays with indices from loops over 0..8
// (row × 8 + column): always in bounds, and inlined so the compiler sees it and removes the
// checks. tools/panic-sites, in the gate, would show any check left.

/// A coefficient, dequantised when it was stored (`coef × quant`, which fits C's int exactly:
/// 32767 × 65535 < 2^31).
#[inline]
#[expect(clippy::indexing_slicing, reason = "i < 64: see above")]
fn dq(block: &[i32; 64], i: usize) -> W {
    w(i64::from(block[i]))
}

/// A stored coefficient, for the zero tests.
#[inline]
#[expect(clippy::indexing_slicing, reason = "i < 64: see above")]
fn raw(block: &[i32; 64], i: usize) -> i32 {
    block[i]
}

/// The index of (`row`, `col`) in an 8×8 block, both below 8; masked to 0..64, which changes
/// nothing for them and lets the compiler see every load in bounds.
#[inline]
fn ix(row: usize, col: usize) -> usize {
    row.wrapping_mul(8).wrapping_add(col) & 63
}

/// Writes `values` to row `y` of `out` (stride `stride`) from column `x`.
fn put_row(out: &mut [u8], stride: usize, x: usize, y: usize, values: &[u8]) {
    let at = y.saturating_mul(stride).saturating_add(x);
    if let Some(dst) = out.get_mut(at..at.saturating_add(values.len())) {
        dst.copy_from_slice(values);
    }
}

/// The 8×8 accurate integer IDCT (jidctint.c, `jpeg_idct_islow`): `block` in natural order,
/// written to `out` at (`x`, `y`) with row stride `stride`.
pub(crate) fn islow(block: &[i32; 64], out: &mut [u8], stride: usize, x: usize, y: usize) {
    // Pass 1, column by column, each returned whole: nothing to clear first.
    let cols: [[i32; 8]; 8] = std::array::from_fn(|col| islow_column(block, col));
    // Pass 2: rows, to samples.
    let n = CONST_BITS + PASS1_BITS + 3;
    for row in 0..8 {
        let r = |col: usize| w(i64::from(cell(&cols, col, row)));
        if (r(1).0 | r(2).0 | r(3).0 | r(4).0 | r(5).0 | r(6).0 | r(7).0) == 0 {
            let v = range_limit(descale(r(0), PASS1_BITS + 3));
            put_row(out, stride, x, y.wrapping_add(row), &[v; 8]);
            continue;
        }
        let (z2, z3) = (r(2), r(6));
        let z1 = (z2 + z3) * w(FIX_0_541196100);
        let tmp2 = z1 + z3 * w(-FIX_1_847759065);
        let tmp3 = z1 + z2 * w(FIX_0_765366865);
        let tmp0 = (r(0) + r(4)) << CONST_BITS;
        let tmp1 = (r(0) - r(4)) << CONST_BITS;
        let (tmp10, tmp13, tmp11, tmp12) = (tmp0 + tmp3, tmp0 - tmp3, tmp1 + tmp2, tmp1 - tmp2);
        let (tmp0, tmp1, tmp2, tmp3) = odd(r(7), r(5), r(3), r(1));
        let o = |v: W| range_limit(descale(v, n));
        let values = [
            o(tmp10 + tmp3),
            o(tmp11 + tmp2),
            o(tmp12 + tmp1),
            o(tmp13 + tmp0),
            o(tmp13 - tmp0),
            o(tmp12 - tmp1),
            o(tmp11 - tmp2),
            o(tmp10 - tmp3),
        ];
        put_row(out, stride, x, y.wrapping_add(row), &values);
    }
}

/// Workspace entry (`col`, `row`), from columns of `R` rows (`R` a power of two: 8, 4 or 2;
/// both indices masked, so every read is in bounds).
#[inline]
#[expect(clippy::indexing_slicing, reason = "col & 7 < 8 and row & (R - 1) < R")]
fn cell<const R: usize>(cols: &[[i32; R]; 8], col: usize, row: usize) -> i32 {
    cols[col & 7][row & R.wrapping_sub(1)]
}

/// C's `(int)` of a long, as the workspace stores it.
#[inline]
fn int(x: W) -> i32 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "C's (int) cast of a long, which libjpeg's workspace stores: wraps the same"
    )]
    let v = x.0 as i32;
    v
}

/// jidctint.c's pass 1 for column `col`: eight workspace values, scaled up by `2^PASS1_BITS`.
#[inline]
fn islow_column(block: &[i32; 64], col: usize) -> [i32; 8] {
    let at = |row: usize| ix(row, col);
    let c = |row: usize| raw(block, at(row));
    if (c(1) | c(2) | c(3) | c(4) | c(5) | c(6) | c(7)) == 0 {
        return [int(dq(block, at(0)) << PASS1_BITS); 8];
    }
    // Even part.
    let z2 = dq(block, at(2));
    let z3 = dq(block, at(6));
    let z1 = (z2 + z3) * w(FIX_0_541196100);
    let tmp2 = z1 + z3 * w(-FIX_1_847759065);
    let tmp3 = z1 + z2 * w(FIX_0_765366865);
    let z2 = dq(block, at(0));
    let z3 = dq(block, at(4));
    let tmp0 = (z2 + z3) << CONST_BITS;
    let tmp1 = (z2 - z3) << CONST_BITS;
    let (tmp10, tmp13, tmp11, tmp12) = (tmp0 + tmp3, tmp0 - tmp3, tmp1 + tmp2, tmp1 - tmp2);
    // Odd part.
    let (tmp0, tmp1, tmp2, tmp3) =
        odd(dq(block, at(7)), dq(block, at(5)), dq(block, at(3)), dq(block, at(1)));
    let d = |v: W| int(descale(v, CONST_BITS - PASS1_BITS));
    [
        d(tmp10 + tmp3),
        d(tmp11 + tmp2),
        d(tmp12 + tmp1),
        d(tmp13 + tmp0),
        d(tmp13 - tmp0),
        d(tmp12 - tmp1),
        d(tmp11 - tmp2),
        d(tmp10 - tmp3),
    ]
}

/// The 8-point IDCT's odd part (jidctint.c), from inputs 7, 5, 3, 1.
fn odd(t0: W, t1: W, t2: W, t3: W) -> (W, W, W, W) {
    let z1 = t0 + t3;
    let z2 = t1 + t2;
    let z3 = t0 + t2;
    let z4 = t1 + t3;
    let z5 = (z3 + z4) * w(FIX_1_175875602);
    let t0 = t0 * w(FIX_0_298631336);
    let t1 = t1 * w(FIX_2_053119869);
    let t2 = t2 * w(FIX_3_072711026);
    let t3 = t3 * w(FIX_1_501321110);
    let z1 = z1 * w(-FIX_0_899976223);
    let z2 = z2 * w(-FIX_2_562915447);
    let z3 = z3 * w(-FIX_1_961570560) + z5;
    let z4 = z4 * w(-FIX_0_390180644) + z5;
    (t0 + z1 + z3, t1 + z2 + z4, t2 + z2 + z3, t3 + z1 + z4)
}

/// The 4×4 reduced IDCT (jidctred.c, `jpeg_idct_4x4`): the 8×8 block's low frequencies to a
/// 4×4 output, half scale.
pub(crate) fn reduced4(block: &[i32; 64], out: &mut [u8], stride: usize, x: usize, y: usize) {
    // Pass 1, column by column (column 4 is never used by the second pass).
    let cols: [[i32; 4]; 8] = [
        c4(block, 0),
        c4(block, 1),
        c4(block, 2),
        c4(block, 3),
        [0; 4],
        c4(block, 5),
        c4(block, 6),
        c4(block, 7),
    ];
    let n2 = CONST_BITS + PASS1_BITS + 3 + 1;
    for row in 0..4 {
        let r = |col: usize| w(i64::from(cell(&cols, col, row)));
        if (r(1).0 | r(2).0 | r(3).0 | r(5).0 | r(6).0 | r(7).0) == 0 {
            let v = range_limit(descale(r(0), PASS1_BITS + 3));
            put_row(out, stride, x, y.wrapping_add(row), &[v; 4]);
            continue;
        }
        let tmp0 = r(0) << (CONST_BITS + 1);
        let tmp2 = r(2) * w(FIX_1_847759065) + r(6) * w(-FIX_0_765366865);
        let (tmp10, tmp12) = (tmp0 + tmp2, tmp0 - tmp2);
        let (tmp0, tmp2) = odd4(r(7), r(5), r(3), r(1));
        let o = |v: W| range_limit(descale(v, n2));
        put_row(
            out,
            stride,
            x,
            y.wrapping_add(row),
            &[o(tmp10 + tmp2), o(tmp12 + tmp0), o(tmp12 - tmp0), o(tmp10 - tmp2)],
        );
    }
}

/// jidctred.c's 4×4 pass 1 for column `col`: four workspace values.
#[inline]
fn c4(block: &[i32; 64], col: usize) -> [i32; 4] {
    reduced4_column(block, col)
}

#[inline]
fn reduced4_column(block: &[i32; 64], col: usize) -> [i32; 4] {
    let at = |row: usize| ix(row, col);
    let c = |row: usize| raw(block, at(row));
    if (c(1) | c(2) | c(3) | c(5) | c(6) | c(7)) == 0 {
        return [int(dq(block, at(0)) << PASS1_BITS); 4];
    }
    let tmp0 = dq(block, at(0)) << (CONST_BITS + 1);
    let tmp2 = dq(block, at(2)) * w(FIX_1_847759065) + dq(block, at(6)) * w(-FIX_0_765366865);
    let (tmp10, tmp12) = (tmp0 + tmp2, tmp0 - tmp2);
    let (tmp0, tmp2) = odd4(dq(block, at(7)), dq(block, at(5)), dq(block, at(3)), dq(block, at(1)));
    let d = |v: W| int(descale(v, CONST_BITS - PASS1_BITS + 1));
    [d(tmp10 + tmp2), d(tmp12 + tmp0), d(tmp12 - tmp0), d(tmp10 - tmp2)]
}

/// The 4-point reduced IDCT's odd part (jidctred.c), from inputs 7, 5, 3, 1.
fn odd4(z1: W, z2: W, z3: W, z4: W) -> (W, W) {
    let tmp0 = z1 * w(-FIX_0_211164243)
        + z2 * w(FIX_1_451774981)
        + z3 * w(-FIX_2_172734803)
        + z4 * w(FIX_1_061594337);
    let tmp2 = z1 * w(-FIX_0_509795579)
        + z2 * w(-FIX_0_601344887)
        + z3 * w(FIX_0_899976223)
        + z4 * w(FIX_2_562915447);
    (tmp0, tmp2)
}

/// The 2×2 reduced IDCT (jidctred.c, `jpeg_idct_2x2`): quarter scale.
pub(crate) fn reduced2(block: &[i32; 64], out: &mut [u8], stride: usize, x: usize, y: usize) {
    // Pass 1 for columns 0, 1, 3, 5 and 7, the only ones the second pass reads.
    let c = |col: usize| reduced2_column(block, col);
    let cols: [[i32; 2]; 8] = [c(0), c(1), [0; 2], c(3), [0; 2], c(5), [0; 2], c(7)];
    let n2 = CONST_BITS + PASS1_BITS + 3 + 2;
    for row in 0..2 {
        let r = |col: usize| w(i64::from(cell(&cols, col, row)));
        if (r(1).0 | r(3).0 | r(5).0 | r(7).0) == 0 {
            let v = range_limit(descale(r(0), PASS1_BITS + 3));
            put_row(out, stride, x, y.wrapping_add(row), &[v; 2]);
            continue;
        }
        let tmp10 = r(0) << (CONST_BITS + 2);
        let tmp0 = odd2(r(7), r(5), r(3), r(1));
        let o = |v: W| range_limit(descale(v, n2));
        put_row(out, stride, x, y.wrapping_add(row), &[o(tmp10 + tmp0), o(tmp10 - tmp0)]);
    }
}

/// jidctred.c's 2×2 pass 1 for column `col`: two workspace values.
#[inline]
fn reduced2_column(block: &[i32; 64], col: usize) -> [i32; 2] {
    let at = |row: usize| ix(row, col);
    let c = |row: usize| raw(block, at(row));
    if (c(1) | c(3) | c(5) | c(7)) == 0 {
        return [int(dq(block, at(0)) << PASS1_BITS); 2];
    }
    let tmp10 = dq(block, at(0)) << (CONST_BITS + 2);
    let tmp0 = odd2(dq(block, at(7)), dq(block, at(5)), dq(block, at(3)), dq(block, at(1)));
    let d = |v: W| int(descale(v, CONST_BITS - PASS1_BITS + 2));
    [d(tmp10 + tmp0), d(tmp10 - tmp0)]
}

/// The 2-point reduced IDCT's odd part (jidctred.c), from inputs 7, 5, 3, 1.
fn odd2(z7: W, z5: W, z3: W, z1: W) -> W {
    z7 * w(-FIX_0_720959822)
        + z5 * w(FIX_0_850430095)
        + z3 * w(-FIX_1_272758580)
        + z1 * w(FIX_3_624509785)
}

/// The 1×1 IDCT (jidctred.c, `jpeg_idct_1x1`): the DC alone, eighth scale.
pub(crate) fn reduced1(block: &[i32; 64], out: &mut [u8], stride: usize, x: usize, y: usize) {
    let v = range_limit(descale(to_int(dq(block, 0)), 3));
    put_row(out, stride, x, y, &[v]);
}
