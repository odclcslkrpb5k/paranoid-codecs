//! From waves to samples (RFC 9924, 6.3.2).

/// Eight numbers of eight lines side by side, or of one line.
pub(crate) type Square<T> = [[T; 8]; 8];

/// How much of each wave there is at each place (figure 25): 64 times the cosines, times the root of two but for the slowest.
const A: i32 = 64;
const B: i32 = 84;
const C: i32 = 35;
const D: [i32; 4] = [89, 75, 50, 18];

/// How many bits are cut off after the first pass.
const FIRST: u32 = 7;

/// Four numbers, each times one of four, together.
#[inline]
fn sum(own: [i32; 4], by: [i32; 4]) -> i32 {
    let two = own[0].wrapping_mul(by[0]).wrapping_add(own[1].wrapping_mul(by[1]));
    two.wrapping_add(own[2].wrapping_mul(by[2])).wrapping_add(own[3].wrapping_mul(by[3]))
}

/// One pass: eight lines at once, each of a column. `FEW`: the last four of each are nought.
#[inline]
fn pass<T: Copy + Into<i32>, const FEW: bool>(
    own: &Square<T>,
    more: i32,
    shift: u32,
) -> Square<i32> {
    let mut to = [[0; 8]; 8];
    for lane in 0..8usize {
        // (Every index is below 8, which the compiler sees.)
        let at = |wave: usize| -> i32 {
            let own = own.get(wave).and_then(|own| own.get(lane)).filter(|_| !FEW || wave < 4);
            own.copied().map_or(0, Into::into)
        };
        let odd = [at(1), at(3), at(5), at(7)];
        let [one, two, three, four] = D;
        let odds = [
            sum(odd, [one, two, three, four]),
            sum(odd, [two, four.wrapping_neg(), one.wrapping_neg(), three.wrapping_neg()]),
            sum(odd, [three, one.wrapping_neg(), four, two]),
            sum(odd, [four, three.wrapping_neg(), two, one.wrapping_neg()]),
        ];
        let flat = at(0).wrapping_mul(A).wrapping_add(more);
        let middle = at(4).wrapping_mul(A);
        let (near, far) = (flat.wrapping_add(middle), flat.wrapping_sub(middle));
        let first = at(2).wrapping_mul(B).wrapping_add(at(6).wrapping_mul(C));
        let second = at(2).wrapping_mul(C).wrapping_sub(at(6).wrapping_mul(B));
        let evens = [
            near.wrapping_add(first),
            far.wrapping_add(second),
            far.wrapping_sub(second),
            near.wrapping_sub(first),
        ];
        let mut put = |row: usize, own: i32| {
            if let Some(to) = to.get_mut(row).and_then(|to| to.get_mut(lane)) {
                *to = own.wrapping_shr(shift);
            }
        };
        put(0, evens[0].wrapping_add(odds[0]));
        put(1, evens[1].wrapping_add(odds[1]));
        put(2, evens[2].wrapping_add(odds[2]));
        put(3, evens[3].wrapping_add(odds[3]));
        put(4, evens[3].wrapping_sub(odds[3]));
        put(5, evens[2].wrapping_sub(odds[2]));
        put(6, evens[1].wrapping_sub(odds[1]));
        put(7, evens[0].wrapping_sub(odds[0]));
    }
    to
}

/// The numbers of two lines by turns.
#[inline]
fn mixed(a: &[i16; 8], b: &[i16; 8]) -> [[i16; 8]; 2] {
    [
        [a[0], b[0], a[1], b[1], a[2], b[2], a[3], b[3]],
        [a[4], b[4], a[5], b[5], a[6], b[6], a[7], b[7]],
    ]
}

/// The numbers of each line and of the one four below it by turns: processors have an instruction for that.
/// (Never within the code around it: of three in a row the compiler makes something worse.)
#[inline(never)]
fn all_mixed(own: &Square<i16>) -> Square<i16> {
    let mut out = [[0; 8]; 8];
    let [above @ .., _, _, _, _] = own;
    let [_, _, _, _, below @ ..] = own;
    for ((above, below), to) in above.iter().zip(below).zip(out.as_chunks_mut::<2>().0) {
        *to = mixed(above, below);
    }
    out
}

/// Rows for columns: that is the same as [`all_mixed`] three times.
#[inline]
fn turned(own: &Square<i16>) -> Square<i16> {
    all_mixed(&all_mixed(&all_mixed(own)))
}

/// The same for 32 bits, which is seldom needed.
fn turned_large(own: &Square<i32>) -> Square<i32> {
    std::array::from_fn(|y| {
        std::array::from_fn(|x| own.get(x).and_then(|own| own.get(y)).copied().unwrap_or_default())
    })
}

/// The lower 16 bits of each.
#[inline]
fn cut(own: &Square<i32>) -> Square<i16> {
    let mut out = [[0; 8]; 8];
    for (to, own) in out.as_flattened_mut().iter_mut().zip(own.as_flattened()) {
        let [a, b, _, _] = own.to_le_bytes();
        *to = i16::from_le_bytes([a, b]);
    }
    out
}

/// Each, or the nearest that 16 bits can have.
#[inline]
fn fitted(own: &Square<i32>) -> Square<i16> {
    let mut out = [[0; 8]; 8];
    for (to, own) in out.as_flattened_mut().iter_mut().zip(own.as_flattened()) {
        let [a, b, _, _] = (*own).max(i16::MIN.into()).min(i16::MAX.into()).to_le_bytes();
        *to = i16::from_le_bytes([a, b]);
    }
    out
}

/// How samples are made of what the transform gives: of so many bits, of which the middle is what nothing at all gives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Depth {
    /// What is added before `shift` bits are cut off: half of the last of these, and the middle.
    more: i32,
    shift: u32,
    pub(crate) most: i32,
}

impl Depth {
    /// Of 10 to 16 bits.
    pub(crate) fn new(bits: u32) -> Self {
        let shift = 20u32.saturating_sub(bits).max(1);
        let one = 1i32.wrapping_shl(shift);
        let middle = 1i32.wrapping_shl(bits.wrapping_sub(1));
        let more = middle.wrapping_mul(one).wrapping_add(one.wrapping_shr(1));
        Self { more, shift, most: 1i32.wrapping_shl(bits).wrapping_sub(1) }
    }

    /// The sample nearest to a number.
    #[inline]
    fn fit(self, own: i32) -> u16 {
        u16::try_from(own.max(0).min(self.most)).unwrap_or(0)
    }

    /// The samples of a block that has nothing but its first number, or not even that.
    pub(crate) fn flat(self, first: i16) -> u16 {
        let down =
            i32::from(first).wrapping_mul(A).wrapping_add(1 << (FIRST - 1)).wrapping_shr(FIRST);
        self.fit(down.wrapping_mul(A).wrapping_add(self.more).wrapping_shr(self.shift))
    }

    /// The samples of a block, line by line. `is_few`: only the first four waves of each kind are there.
    pub(crate) fn samples(self, waves: &Square<i16>, is_few: bool) -> Square<u16> {
        if is_few { self.both::<true>(waves) } else { self.both::<false>(waves) }
    }

    fn both<const FEW: bool>(self, waves: &Square<i16>) -> Square<u16> {
        let between = pass::<_, FEW>(waves, 1 << (FIRST - 1), FIRST);
        // (Nearly always they fit into 16 bits, in which processors multiply faster.)
        let small = cut(&between);
        let pairs = between.as_flattened().iter().zip(small.as_flattened());
        let has_all = pairs.fold(0, |all, (own, small)| all | (*own ^ i32::from(*small))) == 0;
        let to = if has_all {
            pass::<_, FEW>(&turned(&small), self.more, self.shift)
        } else {
            pass::<_, FEW>(&turned_large(&between), self.more, self.shift)
        };
        // (With fewer than 16 bits a sample they are made fit for 16 first, in which processors compare twice as many at once.)
        let Ok(most) = i16::try_from(self.most) else {
            return turned_large(&to).map(|own| own.map(|own| self.fit(own)));
        };
        let mut to = fitted(&to);
        for own in to.as_flattened_mut() {
            *own = (*own).max(0).min(most);
        }
        turned(&to).map(|own| own.map(i16::cast_unsigned))
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::arithmetic_side_effects, reason = "a test, of small numbers")]

    use super::Depth;

    /// The matrix as the standard prints it, a wave in each line.
    const MATRIX: [[i64; 8]; 8] = [
        [64, 64, 64, 64, 64, 64, 64, 64],
        [89, 75, 50, 18, -18, -50, -75, -89],
        [84, 35, -35, -84, -84, -35, 35, 84],
        [75, -18, -89, -50, 50, 89, 18, -75],
        [64, -64, -64, 64, 64, -64, -64, 64],
        [50, -89, 18, 75, -75, -18, 89, -50],
        [35, -84, 84, -35, -35, 84, -84, 35],
        [18, -50, 75, -89, 89, -75, 50, -18],
    ];

    /// As the standard has it, step by step.
    fn plain(waves: &[[i16; 8]; 8], bits: u32) -> Vec<u16> {
        let sum = |own: [i64; 8], at: usize| -> i64 {
            own.iter().zip(MATRIX).map(|(own, wave)| own * wave[at]).sum()
        };
        let between: [[i64; 8]; 8] = std::array::from_fn(|y| {
            std::array::from_fn(|x| (sum(waves.map(|row| row[x].into()), y) + 64) >> 7)
        });
        let shift = 20 - bits;
        let all = between.iter().flat_map(|row| (0..8).map(move |x| sum(*row, x)));
        all.map(|own| ((own + (1 << (shift - 1))) >> shift) + (1 << (bits - 1)))
            .map(|own| u16::try_from(own.clamp(0, (1 << bits) - 1)).unwrap())
            .collect()
    }

    #[test]
    fn all_is_as_the_standard_has_it() {
        let mut state = 5u32;
        let mut lot = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            state >> 8
        };
        for turn in 0..3000u32 {
            // (From hardly anything to the most there can be, in all places or only in the first.)
            let size = 1 << (turn % 17);
            let few = [1, 4, 8][usize::try_from(turn % 3).unwrap()];
            let mut waves = [[0i16; 8]; 8];
            for own in waves.iter_mut().take(few).flat_map(|own| own.iter_mut().take(few)) {
                *own = i16::try_from(i64::from(lot() % size) - i64::from(size / 2)).unwrap();
            }
            for bits in 10..=16 {
                let depth = Depth::new(bits);
                let want = plain(&waves, bits);
                assert_eq!(depth.samples(&waves, few < 8).as_flattened(), want, "{turn} {bits}");
                if few == 1 {
                    assert!(want.iter().all(|own| *own == depth.flat(waves[0][0])));
                }
            }
        }
    }
}
