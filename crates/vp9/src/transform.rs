//! Differences, made of the numbers that are stored (§8.7).
//!
//! Eight lines are made at a time, so that a compiler sees that all of them are made alike.

use crate::frame::{Sample, short};
use crate::make::Plane;

/// How many lines are made at a time.
const LANES: usize = 8;
type Lanes<E> = [E; LANES];

/// What numbers are kept in: 16 bits for samples of 8, 32 for more (§8.7.1.1: 8 more than a sample has).
pub(crate) trait Number: Copy + Default + PartialEq + Send + Sync {
    /// Products of them.
    type Far: Copy + Default;
    /// The lowest bits.
    fn of(own: i32) -> Self;
    fn times(self, by: i16) -> Self::Far;
    fn sum(one: Self::Far, other: Self::Far) -> Self::Far;
    fn less(one: Self::Far, other: Self::Far) -> Self::Far;
    /// Divided by 2^14, to the nearest.
    fn near(own: Self::Far) -> Self;
    fn plus(self, other: Self) -> Self;
    fn minus(self, other: Self) -> Self;
    /// Divided by 2 to a power that is not 0, to the nearest.
    fn down(self, by: u32) -> Self;
}

impl Number for i16 {
    type Far = i32;

    #[inline]
    fn of(own: i32) -> Self {
        short(own)
    }

    #[inline]
    fn times(self, by: i16) -> i32 {
        i32::from(self).wrapping_mul(i32::from(by))
    }

    #[inline]
    fn sum(one: i32, other: i32) -> i32 {
        one.wrapping_add(other)
    }

    #[inline]
    fn less(one: i32, other: i32) -> i32 {
        one.wrapping_sub(other)
    }

    #[inline]
    fn near(own: i32) -> Self {
        short(own.wrapping_add(1 << 13).wrapping_shr(14))
    }

    #[inline]
    fn plus(self, other: Self) -> Self {
        self.wrapping_add(other)
    }

    #[inline]
    fn minus(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }

    #[inline]
    fn down(self, by: u32) -> Self {
        self.saturating_add(1i16.wrapping_shl(by.wrapping_sub(1))).wrapping_shr(by)
    }
}

impl Number for i32 {
    type Far = i64;

    #[inline]
    fn of(own: i32) -> Self {
        own
    }

    #[inline]
    fn times(self, by: i16) -> i64 {
        i64::from(self).wrapping_mul(i64::from(by))
    }

    #[inline]
    fn sum(one: i64, other: i64) -> i64 {
        one.wrapping_add(other)
    }

    #[inline]
    fn less(one: i64, other: i64) -> i64 {
        one.wrapping_sub(other)
    }

    #[inline]
    fn near(own: i64) -> Self {
        let own = own.wrapping_add(1 << 13).wrapping_shr(14).to_le_bytes();
        Self::from_le_bytes([own[0], own[1], own[2], own[3]])
    }

    #[inline]
    fn plus(self, other: Self) -> Self {
        self.wrapping_add(other)
    }

    #[inline]
    fn minus(self, other: Self) -> Self {
        self.wrapping_sub(other)
    }

    #[inline]
    fn down(self, by: u32) -> Self {
        self.saturating_add(1i32.wrapping_shl(by.wrapping_sub(1))).wrapping_shr(by)
    }
}

/// What each line of two makes of the other.
#[inline]
fn pair<A: Copy, B: Default + Copy>(
    (a, b): (&[A; LANES], &[A; LANES]),
    one: impl Fn(A, A) -> (B, B),
) -> ([B; LANES], [B; LANES]) {
    let (mut x, mut y) = ([B::default(); LANES], [B::default(); LANES]);
    for ((x, y), (a, b)) in x.iter_mut().zip(&mut y).zip(a.iter().zip(b)) {
        (*x, *y) = one(*a, *b);
    }
    (x, y)
}

/// Two numbers, turned by an angle of which `cos` and `sin` are 2^14ths (`B`).
#[inline]
fn turn<E: Number>(a: Lanes<E>, b: Lanes<E>, cos: i16, sin: i16) -> (Lanes<E>, Lanes<E>) {
    pair((&a, &b), |a, b| {
        (E::near(E::less(a.times(cos), b.times(sin))), E::near(E::sum(a.times(sin), b.times(cos))))
    })
}

/// The same, not divided yet (`SB`).
#[inline]
fn far<E: Number>(
    a: Lanes<E>,
    b: Lanes<E>,
    cos: i16,
    sin: i16,
) -> ([E::Far; LANES], [E::Far; LANES]) {
    pair((&a, &b), |a, b| (E::less(a.times(cos), b.times(sin)), E::sum(a.times(sin), b.times(cos))))
}

/// The sum of two such, and how they differ (`SH`).
#[inline]
fn near<E: Number>(a: &[E::Far; LANES], b: &[E::Far; LANES]) -> (Lanes<E>, Lanes<E>) {
    pair((a, b), |a, b| (E::near(E::sum(a, b)), E::near(E::less(a, b))))
}

/// The sum of two numbers, and how they differ (`H`).
#[inline]
fn both<E: Number>(a: Lanes<E>, b: Lanes<E>) -> (Lanes<E>, Lanes<E>) {
    pair((&a, &b), |a, b| (a.plus(b), a.minus(b)))
}

#[inline]
fn minus<E: Number>(own: Lanes<E>) -> Lanes<E> {
    own.map(|own| E::default().minus(own))
}

/// 4 waves (§8.7.1.3).
#[inline]
fn dct_4<E: Number>([x0, x1, x2, x3]: [Lanes<E>; 4]) -> [Lanes<E>; 4] {
    let (v1, v2) = turn(x0, x2, 11585, 11585);
    let (v3, v4) = turn(x1, x3, 6270, 15137);
    let (v5, v6) = both(v2, v4);
    let (v7, v8) = both(v1, v3);
    [v5, v7, v8, v6]
}

/// 8 waves (§8.7.1.3).
#[inline]
fn dct_8<E: Number>([x0, x1, x2, x3, x4, x5, x6, x7]: [Lanes<E>; 8]) -> [Lanes<E>; 8] {
    let [e0, e1, e2, e3] = dct_4([x0, x2, x4, x6]);
    let (v1, v2) = turn(x1, x7, 3196, 16069);
    let (v3, v4) = turn(x5, x3, 13623, 9102);
    let (v5, v6) = both(v1, v3);
    let (v7, v8) = both(v2, v4);
    let (v9, v10) = turn(v8, v6, 11585, 11585);
    let (v11, v12) = both(e0, v7);
    let (v13, v14) = both(e1, v10);
    let (v15, v16) = both(e2, v9);
    let (v17, v18) = both(e3, v5);
    [v11, v13, v15, v17, v18, v16, v14, v12]
}

/// 16 waves (§8.7.1.3).
#[expect(clippy::inline_always, reason = "with waves that are not there most of it is left out")]
#[inline(always)]
fn dct_16<E: Number>(
    [x0, x1, x2, x3, x4, x5, x6, x7, x8, x9, x10, x11, x12, x13, x14, x15]: [Lanes<E>; 16],
) -> [Lanes<E>; 16] {
    let [e0, e1, e2, e3, e4, e5, e6, e7] = dct_8([x0, x2, x4, x6, x8, x10, x12, x14]);
    let (v1, v2) = turn(x1, x15, 1606, 16305);
    let (v3, v4) = turn(x9, x7, 12665, 10394);
    let (v5, v6) = turn(x5, x11, 7723, 14449);
    let (v7, v8) = turn(x13, x3, 15679, 4756);
    let (v9, v10) = both(v1, v3);
    let (v11, v12) = both(v7, v5);
    let (v13, v14) = both(v8, v6);
    let (v15, v16) = both(v2, v4);
    let (v17, v18) = turn(v16, v10, 6270, 15137);
    let (v19, v20) = turn(v12, v14, -15137, -6270);
    let (v21, v22) = both(v9, v11);
    let (v23, v24) = both(v15, v13);
    let (v25, v26) = both(v17, v20);
    let (v27, v28) = both(v18, v19);
    let (v29, v30) = turn(v28, v26, 11585, 11585);
    let (v31, v32) = turn(v24, v22, 11585, 11585);
    let (v33, v34) = both(e0, v23);
    let (v35, v36) = both(e1, v27);
    let (v37, v38) = both(e2, v30);
    let (v39, v40) = both(e3, v32);
    let (v41, v42) = both(e4, v31);
    let (v43, v44) = both(e5, v29);
    let (v45, v46) = both(e6, v25);
    let (v47, v48) = both(e7, v21);
    [v33, v35, v37, v39, v41, v43, v45, v47, v48, v46, v44, v42, v40, v38, v36, v34]
}

/// 32 waves (§8.7.1.3).
#[expect(clippy::inline_always, reason = "with waves that are not there most of it is left out")]
#[expect(
    clippy::similar_names,
    reason = "waves by their numbers, and what is made of them by step"
)]
#[inline(always)]
fn dct_32<E: Number>(
    [
        x0,
        x1,
        x2,
        x3,
        x4,
        x5,
        x6,
        x7,
        x8,
        x9,
        x10,
        x11,
        x12,
        x13,
        x14,
        x15,
        x16,
        x17,
        x18,
        x19,
        x20,
        x21,
        x22,
        x23,
        x24,
        x25,
        x26,
        x27,
        x28,
        x29,
        x30,
        x31,
    ]: [Lanes<E>; 32],
) -> [Lanes<E>; 32] {
    let [e0, e1, e2, e3, e4, e5, e6, e7, e8, e9, e10, e11, e12, e13, e14, e15] =
        dct_16([x0, x2, x4, x6, x8, x10, x12, x14, x16, x18, x20, x22, x24, x26, x28, x30]);
    let (v1, v2) = turn(x1, x31, 804, 16364);
    let (v3, v4) = turn(x17, x15, 12140, 11003);
    let (v5, v6) = turn(x9, x23, 7005, 14811);
    let (v7, v8) = turn(x25, x7, 15426, 5520);
    let (v9, v10) = turn(x5, x27, 3981, 15893);
    let (v11, v12) = turn(x21, x11, 14053, 8423);
    let (v13, v14) = turn(x13, x19, 9760, 13160);
    let (v15, v16) = turn(x29, x3, 16207, 2404);
    let (v17, v18) = both(v1, v3);
    let (v19, v20) = both(v7, v5);
    let (v21, v22) = both(v9, v11);
    let (v23, v24) = both(v15, v13);
    let (v25, v26) = both(v16, v14);
    let (v27, v28) = both(v10, v12);
    let (v29, v30) = both(v8, v6);
    let (v31, v32) = both(v2, v4);
    let (v33, v34) = turn(v32, v18, 3196, 16069);
    let (v35, v36) = turn(v24, v26, -9102, -13623);
    let (v37, v38) = turn(v28, v22, 13623, 9102);
    let (v39, v40) = turn(v20, v30, -16069, -3196);
    let (v41, v42) = both(v17, v19);
    let (v43, v44) = both(v23, v21);
    let (v45, v46) = both(v25, v27);
    let (v47, v48) = both(v31, v29);
    let (v49, v50) = both(v33, v40);
    let (v51, v52) = both(v36, v37);
    let (v53, v54) = both(v35, v38);
    let (v55, v56) = both(v34, v39);
    let (v57, v58) = turn(v56, v50, 6270, 15137);
    let (v59, v60) = turn(v52, v54, -15137, -6270);
    let (v61, v62) = turn(v48, v42, 6270, 15137);
    let (v63, v64) = turn(v44, v46, -15137, -6270);
    let (v65, v66) = both(v41, v43);
    let (v67, v68) = both(v47, v45);
    let (v69, v70) = both(v49, v51);
    let (v71, v72) = both(v55, v53);
    let (v73, v74) = both(v57, v60);
    let (v75, v76) = both(v58, v59);
    let (v77, v78) = both(v61, v64);
    let (v79, v80) = both(v62, v63);
    let (v81, v82) = turn(v80, v78, 11585, 11585);
    let (v83, v84) = turn(v76, v74, 11585, 11585);
    let (v85, v86) = turn(v72, v70, 11585, 11585);
    let (v87, v88) = turn(v68, v66, 11585, 11585);
    let (v89, v90) = both(e0, v67);
    let (v91, v92) = both(e1, v71);
    let (v93, v94) = both(e2, v75);
    let (v95, v96) = both(e3, v79);
    let (v97, v98) = both(e4, v82);
    let (v99, v100) = both(e5, v84);
    let (v101, v102) = both(e6, v86);
    let (v103, v104) = both(e7, v88);
    let (v105, v106) = both(e8, v87);
    let (v107, v108) = both(e9, v85);
    let (v109, v110) = both(e10, v83);
    let (v111, v112) = both(e11, v81);
    let (v113, v114) = both(e12, v77);
    let (v115, v116) = both(e13, v73);
    let (v117, v118) = both(e14, v69);
    let (v119, v120) = both(e15, v65);
    [
        v89, v91, v93, v95, v97, v99, v101, v103, v105, v107, v109, v111, v113, v115, v117, v119,
        v120, v118, v116, v114, v112, v110, v108, v106, v104, v102, v100, v98, v96, v94, v92, v90,
    ]
}

/// 8 waves that begin at nothing (§8.7.1.7).
#[inline]
fn adst_8<E: Number>([x0, x1, x2, x3, x4, x5, x6, x7]: [Lanes<E>; 8]) -> [Lanes<E>; 8] {
    let (w1, w2) = far(x7, x0, 1606, 16305);
    let (w3, w4) = far(x5, x2, 7723, 14449);
    let (w5, w6) = far(x3, x4, 12665, 10394);
    let (w7, w8) = far(x1, x6, 15679, 4756);
    let (v9, v10) = near(&w2, &w6);
    let (v11, v12) = near(&w1, &w5);
    let (v13, v14) = near(&w4, &w8);
    let (v15, v16) = near(&w3, &w7);
    let (w17, w18) = far(v10, v12, 6270, 15137);
    let (w19, w20) = far(v16, v14, 15137, 6270);
    let (v21, v22) = near(&w18, &w19);
    let (v23, v24) = near(&w17, &w20);
    let (v25, v26) = both(v9, v13);
    let (v27, v28) = both(v11, v15);
    let (v29, v30) = turn(v26, v28, 11585, 11585);
    let (v31, v32) = turn(v22, v24, 11585, 11585);
    [v25, minus(v21), v32, minus(v30), v29, minus(v31), v23, minus(v27)]
}

/// 16 waves that begin at nothing (§8.7.1.8).
#[inline]
fn adst_16<E: Number>(
    [x0, x1, x2, x3, x4, x5, x6, x7, x8, x9, x10, x11, x12, x13, x14, x15]: [Lanes<E>; 16],
) -> [Lanes<E>; 16] {
    let (w1, w2) = far(x15, x0, 804, 16364);
    let (w3, w4) = far(x13, x2, 3981, 15893);
    let (w5, w6) = far(x11, x4, 7005, 14811);
    let (w7, w8) = far(x9, x6, 9760, 13160);
    let (w9, w10) = far(x7, x8, 12140, 11003);
    let (w11, w12) = far(x5, x10, 14053, 8423);
    let (w13, w14) = far(x3, x12, 15426, 5520);
    let (w15, w16) = far(x1, x14, 16207, 2404);
    let (v17, v18) = near(&w2, &w10);
    let (v19, v20) = near(&w1, &w9);
    let (v21, v22) = near(&w4, &w12);
    let (v23, v24) = near(&w3, &w11);
    let (v25, v26) = near(&w6, &w14);
    let (v27, v28) = near(&w5, &w13);
    let (v29, v30) = near(&w8, &w16);
    let (v31, v32) = near(&w7, &w15);
    let (w33, w34) = far(v18, v20, 3196, 16069);
    let (w35, w36) = far(v22, v24, 13623, 9102);
    let (w37, w38) = far(v26, v28, 16069, -3196);
    let (w39, w40) = far(v30, v32, 9102, -13623);
    let (v41, v42) = near(&w34, &w38);
    let (v43, v44) = near(&w33, &w37);
    let (v45, v46) = near(&w36, &w40);
    let (v47, v48) = near(&w35, &w39);
    let (v49, v50) = both(v17, v25);
    let (v51, v52) = both(v19, v27);
    let (v53, v54) = both(v21, v29);
    let (v55, v56) = both(v23, v31);
    let (w57, w58) = far(v50, v52, 6270, 15137);
    let (w59, w60) = far(v56, v54, 15137, 6270);
    let (w61, w62) = far(v42, v44, 6270, 15137);
    let (w63, w64) = far(v48, v46, 15137, 6270);
    let (v65, v66) = near(&w58, &w59);
    let (v67, v68) = near(&w62, &w63);
    let (v69, v70) = near(&w57, &w60);
    let (v71, v72) = near(&w61, &w64);
    let (v73, v74) = both(v49, v53);
    let (v75, v76) = both(v41, v45);
    let (v77, v78) = both(v51, v55);
    let (v79, v80) = both(v43, v47);
    let (v81, v82) = turn(v74, v78, -11585, 11585);
    let (v83, v84) = turn(v66, v70, 11585, -11585);
    let (v85, v86) = turn(v76, v80, 11585, -11585);
    let (v87, v88) = turn(v68, v72, -11585, 11585);
    [
        v73,
        minus(v75),
        v67,
        minus(v65),
        v83,
        v87,
        v85,
        v81,
        v82,
        v86,
        v88,
        v84,
        v69,
        minus(v71),
        v79,
        minus(v77),
    ]
}

/// `SINPI_1_9` to `SINPI_4_9` (§8.7.1.6): 2^14 times two thirds of the root of 2 times the sine of so many 9ths of a half turn.
const SINES: [i16; 4] = [5283, 9929, 13377, 15212];

/// 4 waves that begin at nothing (§8.7.1.6).
#[expect(clippy::many_single_char_names, reason = "four that come in and four that go out")]
#[inline]
fn adst_4<E: Number>([a, b, c, d]: [Lanes<E>; 4]) -> [Lanes<E>; 4] {
    let [one, two, three, four] = SINES;
    let mut out = [[E::default(); LANES]; 4];
    let [w, x, y, z] = &mut out;
    let to = w.iter_mut().zip(x).zip(y.iter_mut().zip(z));
    for (((w, x), (y, z)), ((a, b), (c, d))) in to.zip(a.iter().zip(&b).zip(c.iter().zip(&d))) {
        let first = E::sum(E::sum(a.times(one), c.times(four)), d.times(two));
        let second = E::less(E::less(a.times(two), c.times(one)), d.times(four));
        let middle = b.times(three);
        *w = E::near(E::sum(first, middle));
        *x = E::near(E::sum(second, middle));
        *y = E::near(a.minus(*c).plus(*d).times(three));
        *z = E::near(E::less(E::sum(first, second), middle));
    }
    out
}

/// Which waves a square is made of (`TxType`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Waves {
    /// Those across, and those down, begin at nothing (`ADST`).
    pub(crate) across: bool,
    pub(crate) down: bool,
}

/// A place in a square, by rows, and the number there.
pub(crate) type Placed = (u16, i32);

/// The same where only the first eight waves are there.
#[inline]
fn few<E: Number, const N: usize>(
    own: [Lanes<E>; N],
    all: impl Fn([Lanes<E>; N]) -> [Lanes<E>; N],
) -> [Lanes<E>; N] {
    let mut first = [[E::default(); LANES]; N];
    for (to, own) in first.iter_mut().zip(&own).take(LANES) {
        *to = *own;
    }
    all(first)
}

/// Room for a square: for each eight lines all numbers of them, one after the other.
type Square<E, const N: usize, const G: usize> = [[Lanes<E>; N]; G];

fn waves<E: Number, const N: usize, const G: usize>(
    numbers: &[Placed],
    across: impl Fn([Lanes<E>; N]) -> [Lanes<E>; N],
    down: impl Fn([Lanes<E>; N]) -> [Lanes<E>; N],
) -> Square<E, N, G> {
    let mut rows: Square<E, N, G> = [[[E::default(); LANES]; N]; G];
    let mut last = 0;
    for &(place, number) in numbers {
        let place = usize::from(place);
        let (row, col) = (place.checked_div(N).unwrap_or(0), place.checked_rem(N).unwrap_or(0));
        let group = row / LANES;
        last = group.max(last);
        let lanes = rows.get_mut(group).and_then(|own| own.get_mut(col));
        if let Some(slot) = lanes.and_then(|own| own.get_mut(row % LANES)) {
            *slot = E::of(number);
        }
    }
    let mut cols: Square<E, N, G> = [[[E::default(); LANES]; N]; G];
    for (first, own) in (0..G).zip(&rows).take(last.wrapping_add(1)) {
        let own = across(*own);
        // Each eight of its columns become eight lines of the next.
        for (own, to) in own.chunks(LANES).zip(&mut cols) {
            let to = to.get_mut(first.wrapping_mul(LANES)..).unwrap_or_default();
            for (i, to) in (0..LANES).zip(to) {
                for (to, own) in to.iter_mut().zip(own) {
                    *to = own.get(i).copied().unwrap_or_default();
                }
            }
        }
    }
    for own in &mut cols {
        *own = down(*own);
    }
    cols
}

/// Adds the differences to what is there. `log2` is how large the square is, from 2 to 5.
pub(crate) fn add<T: Sample>(
    numbers: &[Placed],
    log2: u32,
    kind: Waves,
    (plane, (x, y)): (&mut Plane<T>, (usize, usize)),
    most: i16,
) {
    if let ([(0, number)], false, false) = (numbers, kind.across, kind.down) {
        // All are the same.
        let own = <T::Number as Number>::of(*number);
        let half = |own: T::Number| <T::Number as Number>::near(own.times(11585));
        let own = half(half(own)).down(log2.wrapping_add(2).min(6));
        let side = 1usize.wrapping_shl(log2);
        for row in 0..side {
            for to in plane.row(x, y.wrapping_add(row), side) {
                *to = to.plus(own, most);
            }
        }
        return;
    }
    // Whether all numbers are among the first eight across and down.
    let first = 1u16.wrapping_shl(log2).wrapping_sub(1) & !7;
    let mask = first.wrapping_shl(log2) | first;
    let is_few = numbers.iter().fold(0, |all, own| all | own.0) & mask == 0;
    let to = (plane, (x, y));
    match (log2, kind.across, kind.down) {
        (2, false, false) => put(&waves::<_, 4, 1>(numbers, dct_4, dct_4), 4, to, most),
        (2, true, false) => put(&waves::<_, 4, 1>(numbers, adst_4, dct_4), 4, to, most),
        (2, false, true) => put(&waves::<_, 4, 1>(numbers, dct_4, adst_4), 4, to, most),
        (2, true, true) => put(&waves::<_, 4, 1>(numbers, adst_4, adst_4), 4, to, most),
        (3, false, false) => put(&waves::<_, 8, 1>(numbers, dct_8, dct_8), 5, to, most),
        (3, true, false) => put(&waves::<_, 8, 1>(numbers, adst_8, dct_8), 5, to, most),
        (3, false, true) => put(&waves::<_, 8, 1>(numbers, dct_8, adst_8), 5, to, most),
        (3, true, true) => put(&waves::<_, 8, 1>(numbers, adst_8, adst_8), 5, to, most),
        (4, false, false) if is_few => {
            let one = |own| few(own, dct_16);
            put(&waves::<_, 16, 2>(numbers, one, one), 6, to, most);
        }
        (4, false, false) => put(&waves::<_, 16, 2>(numbers, dct_16, dct_16), 6, to, most),
        (4, true, false) => put(&waves::<_, 16, 2>(numbers, adst_16, dct_16), 6, to, most),
        (4, false, true) => put(&waves::<_, 16, 2>(numbers, dct_16, adst_16), 6, to, most),
        (4, true, true) => put(&waves::<_, 16, 2>(numbers, adst_16, adst_16), 6, to, most),
        _ if is_few => {
            let one = |own| few(own, dct_32);
            put(&waves::<_, 32, 4>(numbers, one, one), 6, to, most);
        }
        _ => put(&waves::<_, 32, 4>(numbers, dct_32, dct_32), 6, to, most),
    }
}

fn put<T: Sample, const N: usize, const G: usize>(
    own: &Square<T::Number, N, G>,
    shift: u32,
    (plane, (x, y)): (&mut Plane<T>, (usize, usize)),
    most: i16,
) {
    for (x, own) in (x..usize::MAX).step_by(LANES).zip(own) {
        for (row, own) in (0..N).zip(own) {
            for (to, own) in plane.row(x, y.wrapping_add(row), N.min(LANES)).iter_mut().zip(own) {
                *to = to.plus(own.down(shift), most);
            }
        }
    }
}

/// Adds the differences of a square of four that is stored without loss (§8.7.1.10).
#[expect(clippy::many_single_char_names, reason = "the names of the specification's steps")]
pub(crate) fn add_exact<T: Sample>(
    numbers: &[Placed],
    (plane, (x, y)): (&mut Plane<T>, (usize, usize)),
    most: i16,
) {
    let one = |[a, c, d, b]: [i32; 4]| {
        let (a, d) = (a.wrapping_add(c), d.wrapping_sub(b));
        let e = a.wrapping_sub(d).wrapping_shr(1);
        let (b, c) = (e.wrapping_sub(b), e.wrapping_sub(c));
        [a.wrapping_sub(b), b, c, d.wrapping_add(c)]
    };
    let turned = |own: &[[i32; 4]; 4]| {
        let [a, b, c, d] = own;
        [0, 1, 2, 3].map(|i: usize| [a, b, c, d].map(|own| own.get(i).copied().unwrap_or(0)))
    };
    let mut all = [[0i32; 4]; 4];
    for &(place, number) in numbers {
        let own = all.as_flattened_mut().get_mut(usize::from(place));
        if let Some(own) = own {
            // (Only here two bits more were stored.)
            *own = number.wrapping_shr(2);
        }
    }
    let all = turned(&turned(&all.map(one)).map(one));
    for (row, own) in (0..4).zip(&all) {
        for (to, own) in plane.row(x, y.wrapping_add(row), 4).iter_mut().zip(own) {
            *to = to.plus(<T::Number as Number>::of(*own), most);
        }
    }
}
