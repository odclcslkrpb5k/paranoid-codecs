//! From how much there is of each wave to samples (§8.6.4).

use crate::at;

/// The most samples of a square.
pub(crate) const MOST: usize = 1024;
/// How much there is of each wave, or by how much each sample is off, a row after the other.
pub(crate) type Block = [i32; MOST];

/// The slowest waves' first samples: 64 times the root of two times the cosine of so many 64ths of half a turn, as the
/// standard rounds them (the first column of `transMatrix`, 8-319).
const COSINES: [i8; 33] = [
    64, 90, 90, 90, 89, 88, 87, 85, 83, 82, 80, 78, 75, 73, 70, 67, 64, 61, 57, 54, 50, 46, 43, 38,
    36, 31, 25, 22, 18, 13, 9, 4, 0,
];

/// Each of 32 waves at the first 16 of 32 places (`transMatrix`, 8-318 to 8-321): at the others it is the same from the end, or
/// for every other wave less than none by as much.
const WAVES: [[i16; 16]; 32] = waves();

#[expect(
    clippy::as_conversions,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn waves() -> [[i16; 16]; 32] {
    let mut all = [[0; 16]; 32];
    let mut wave = 0;
    while wave < 32 {
        let mut place = 0;
        while place < 16 {
            // Of 128 parts of a turn; the second half is as the first from its end, and the second quarter as the first, less.
            let turn = wave * (2 * place + 1) % 128;
            let turn = if turn > 64 { 128 - turn } else { turn };
            all[wave][place] =
                if turn > 32 { -(COSINES[64 - turn] as i16) } else { COSINES[turn] as i16 };
            place += 1;
        }
        wave += 1;
    }
    all
}

/// Waves for light in squares of four (8-316).
const SMALL: [[i16; 4]; 4] =
    [[29, 55, 74, 84], [74, 74, 0, -74], [84, -29, -74, 55], [55, -84, 74, -29]];

/// What is cut off after the first step.
const FIRST: u32 = 7;

/// The nearest there is of 16 bits, which all values are held to.
fn short(v: i32) -> i16 {
    i16::try_from(v.clamp(i16::MIN.into(), i16::MAX.into())).unwrap_or(0)
}

/// A sum with `bits` cut off.
fn cut(v: i32, bits: u32) -> i32 {
    v.wrapping_add(1i32.wrapping_shl(bits.wrapping_sub(1))).wrapping_shr(bits)
}

/// Sums of waves along a line of twice `H` samples: of those that are the same from the end, and of the others. A line of four
/// samples of light has waves of another kind, whose sums are in both.
struct Sums<const H: usize>([i32; H], [i32; H]);

impl<const H: usize> Sums<H> {
    /// So much of each wave.
    #[inline]
    fn of(waves: impl Iterator<Item = i16>, small: bool) -> Self {
        let mut own = Self([0; H], [0; H]);
        let apart = 16usize.checked_div(H).unwrap_or(1);
        for (much, wave) in waves.zip(0usize..32) {
            if much == 0 {
                continue;
            }
            if small {
                let row = at(&SMALL, wave);
                let slots = own.0.iter_mut().chain(&mut own.1);
                slots.zip(row).for_each(|(sum, v)| *sum = sum.wrapping_add(times(much, v)));
                continue;
            }
            let row = WAVES.get(wave.wrapping_mul(apart)).and_then(|row| row.first_chunk::<H>());
            let Some(row) = row else { continue };
            let sums = if wave & 1 == 0 { &mut own.0 } else { &mut own.1 };
            for (sum, &v) in sums.iter_mut().zip(row) {
                *sum = sum.wrapping_add(times(much, v));
            }
        }
        own
    }

    /// Each sample, from both.
    #[inline]
    fn put(&self, small: bool, mut give: impl FnMut(usize, i32)) {
        let Self(even, odd) = self;
        let last = H.wrapping_mul(2).wrapping_sub(1);
        for ((&even, &odd), i) in even.iter().zip(odd).zip(0usize..32) {
            if small {
                give(i, even);
                give(i.wrapping_add(H), odd);
            } else {
                give(i, even.wrapping_add(odd));
                give(last.wrapping_sub(i), even.wrapping_sub(odd));
            }
        }
    }
}

fn times(a: i16, b: i16) -> i32 {
    i32::from(a).wrapping_mul(b.into())
}

/// The transform of a square of `side`: what is in it is no further than `far` across and down. `shift` is of its end.
pub(crate) fn transform(
    block: &mut Block,
    side: usize,
    (far_x, far_y): (usize, usize),
    shift: u32,
    small: bool,
) {
    if (far_x, far_y) == (0, 0) && !small {
        // (The slowest wave is the same everywhere.)
        let steps = |v: i16| times(v, 64);
        let level = cut(steps(short(cut(steps(short(at(block, 0))), FIRST))), shift);
        block.iter_mut().take(side.wrapping_mul(side)).for_each(|slot| *slot = level);
        return;
    }
    // (As long as is known when it is built, so that it is done some at a time.)
    match side {
        4 => both::<4, 2>(block, (far_x, far_y), shift, small),
        8 => both::<8, 4>(block, (far_x, far_y), shift, small),
        16 => both::<16, 8>(block, (far_x, far_y), shift, small),
        _ => both::<32, 16>(block, (far_x, far_y), shift, small),
    }
}

/// [`transform`] of a square of `N`, twice `H`.
fn both<const N: usize, const H: usize>(
    block: &mut Block,
    (far_x, far_y): (usize, usize),
    shift: u32,
    small: bool,
) {
    // Down, for each column that has something: its samples are kept as a column, which the second step then reads across.
    let mut between = [[0i16; N]; N];
    let cols = far_x.min(N.wrapping_sub(1)).wrapping_add(1);
    let rows = far_y.min(N.wrapping_sub(1)).wrapping_add(1);
    for x in 0..cols {
        let column = block.as_chunks::<N>().0.iter().take(rows);
        let sums = Sums::<H>::of(column.map(|row| short(at(row, x))), small);
        sums.put(small, |y, sum| {
            if let Some(slot) = between.get_mut(y).and_then(|row| row.get_mut(x)) {
                *slot = short(cut(sum, FIRST));
            }
        });
    }
    for (row, own) in block.as_chunks_mut::<N>().0.iter_mut().zip(&between) {
        let sums = Sums::<H>::of(own.iter().take(cols).copied(), small);
        sums.put(small, |x, sum| {
            if let Some(slot) = row.get_mut(x) {
                *slot = cut(sum, shift);
            }
        });
    }
}
