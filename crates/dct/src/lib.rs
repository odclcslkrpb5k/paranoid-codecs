#![deny(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::string_slice,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
#![expect(clippy::many_single_char_names, reason = "lines of a block, and parts of a sum")]
//! From a block's numbers to its samples, as MPEG-1, MPEG-2 (ITU-T H.262, annex A) and MPEG-4 part 2 have it. Held to the Paranoid standard
//! (docs/plan.md): no `unsafe` and no panics.
//!
//! The standard says how near the result has to come, and not how it is made. This is the plain way: each line is a sum of
//! eight waves, those that are alike to both sides of the middle and those that are not each taken together. Its numbers are
//! the ones `FFmpeg`'s plain transform has, so that what comes out can be compared with it to the last bit; and what it encoded
//! itself, which is most of what is made today, comes out without the small faults that add up elsewhere.

pub mod edges;
pub mod fine;

/// `cos(i * pi / 16) * sqrt(2) * 2^14` for `i` from 1 to 7, to the nearest; but the 4th is one less than 2^14, so that sums stay
/// in 32 bits.
const W: [i16; 7] = [22725, 21407, 19266, 16383, 12873, 8867, 4520];
/// By how many bits the sums of the first pass are made smaller, and those of the second: together 2 * 14, and 3 for the size of
/// a block.
const FIRST: u32 = 11;
const SECOND: u32 = 20;
/// Half of what the second pass divides by, or a little less: 32 times the 4th of [`W`], for it is added before the numbers are
/// multiplied by that.
const HALF: i32 = 32 * 16383;
/// What a first number that stands alone is multiplied by, as 2^14 / 2^11: with the 4th of [`W`] it would be a little less.
const ALONE: u32 = 3;

/// A line or a column of a block.
pub type Eight = [i16; 8];

/// So many of a number.
#[inline]
fn times(v: i16, by: i16) -> i32 {
    i32::from(v).wrapping_mul(i32::from(by))
}

/// The lowest 16 bits.
#[inline]
fn low(v: i32) -> i16 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        reason = "what is too large goes round"
    )]
    let v = v as i16;
    v
}

/// One line of 8 numbers, `half` being added to each before `bits` of it are left off.
#[inline]
fn line(v: Eight, half: i32, bits: u32) -> Eight {
    let [w1, w2, w3, w4, w5, w6, w7] = W;
    let [v0, v1, v2, v3, v4, v5, v6, v7] = v;
    let sum = |a: i32, b: i32| a.wrapping_add(b);
    let less = |a: i32, b: i32| a.wrapping_sub(b);
    // Those that are alike to both sides.
    let (p, q) = (sum(times(v0, w4), half), times(v4, w4));
    let (r, s) = (sum(times(v2, w2), times(v6, w6)), less(times(v2, w6), times(v6, w2)));
    let (p, q) = (sum(p, q), less(p, q));
    let even = [sum(p, r), sum(q, s), less(q, s), less(p, r)];
    // And the others.
    let odd = [
        sum(sum(times(v1, w1), times(v3, w3)), sum(times(v5, w5), times(v7, w7))),
        less(less(times(v1, w3), times(v3, w7)), sum(times(v5, w1), times(v7, w5))),
        sum(less(times(v1, w5), times(v3, w1)), sum(times(v5, w7), times(v7, w3))),
        sum(less(times(v1, w7), times(v3, w5)), less(times(v5, w3), times(v7, w1))),
    ];
    let [e0, e1, e2, e3] = even;
    let [o0, o1, o2, o3] = odd;
    let out = |v: i32| low(v.wrapping_shr(bits));
    [
        out(sum(e0, o0)),
        out(sum(e1, o1)),
        out(sum(e2, o2)),
        out(sum(e3, o3)),
        out(less(e3, o3)),
        out(less(e2, o2)),
        out(less(e1, o1)),
        out(less(e0, o0)),
    ]
}

/// Eight lines side by side, `of` being given the numbers of one and giving what they become.
#[inline]
fn pass(all: &[Eight; 8], of: impl Fn(Eight) -> Eight) -> [Eight; 8] {
    let [a, b, c, d, e, f, g, h] = all;
    let mut out = [[0; 8]; 8];
    let [p, q, r, s, t, u, v, w] = &mut out;
    let from = a.iter().zip(b).zip(c.iter().zip(d)).zip(e.iter().zip(f).zip(g.iter().zip(h)));
    let to = p.iter_mut().zip(q).zip(r.iter_mut().zip(s));
    let to = to.zip(t.iter_mut().zip(u).zip(v.iter_mut().zip(w)));
    for ((((a, b), (c, d)), ((e, f), (g, h))), (((p, q), (r, s)), ((t, u), (v, w)))) in from.zip(to)
    {
        [*p, *q, *r, *s, *t, *u, *v, *w] = of([*a, *b, *c, *d, *e, *f, *g, *h]);
    }
    out
}

/// Rows for columns.
#[inline]
fn turned(all: &[Eight; 8]) -> [Eight; 8] {
    let [a, b, c, d, e, f, g, h] = all;
    let mut out = [[0; 8]; 8];
    let from = a.iter().zip(b).zip(c.iter().zip(d)).zip(e.iter().zip(f).zip(g.iter().zip(h)));
    for (to, (((a, b), (c, d)), ((e, f), (g, h)))) in out.iter_mut().zip(from) {
        *to = [*a, *b, *c, *d, *e, *f, *g, *h];
    }
    out
}

/// The samples of a block, a row after the other, of its numbers, a column after the other.
#[must_use]
pub fn samples(block: &[i16; 64]) -> [Eight; 8] {
    let mut columns = [[0; 8]; 8];
    for (to, from) in columns.iter_mut().zip(block.as_chunks::<8>().0) {
        *to = *from;
    }
    let first = 1i32.wrapping_shl(FIRST.wrapping_sub(1));
    let rows = pass(&columns, |v| {
        let [alone, rest @ ..] = v;
        let many = rest.iter().fold(0, |any, v| any | v);
        let own = line(v, first, FIRST);
        let alone = alone.wrapping_shl(ALONE);
        own.map(|own| if many == 0 { alone } else { own })
    });
    pass(&turned(&rows), |v| line(v, HALF, SECOND))
}

/// Puts a block's samples where they belong.
#[inline]
pub fn put(samples: &[Eight; 8], to: &mut [u8], step: usize) {
    for (row, own) in to.chunks_mut(step.max(1)).zip(samples) {
        if let Some(row) = row.first_chunk_mut::<8>() {
            *row = own.map(within);
        }
    }
}

/// Adds them to what is there.
#[inline]
pub fn add(samples: &[Eight; 8], to: &mut [u8], step: usize) {
    for (row, own) in to.chunks_mut(step.max(1)).zip(samples) {
        if let Some(row) = row.first_chunk_mut::<8>() {
            for (to, own) in row.iter_mut().zip(own) {
                *to = within(own.wrapping_add(i16::from(*to)));
            }
        }
    }
}

/// The nearest value a sample can have.
#[inline]
fn within(v: i16) -> u8 {
    #[expect(clippy::as_conversions, clippy::cast_sign_loss, reason = "0 to 255")]
    let v = v.clamp(0, 255) as u8;
    v
}

/// [`samples`] of a block that has its first number only.
#[inline]
#[must_use]
pub fn flat(first: i16) -> [Eight; 8] {
    let [_, _, _, four, ..] = W;
    let v = i32::from(first.wrapping_shl(ALONE)).wrapping_mul(four.into());
    [[low(v.wrapping_add(HALF).wrapping_shr(SECOND)); 8]; 8]
}
