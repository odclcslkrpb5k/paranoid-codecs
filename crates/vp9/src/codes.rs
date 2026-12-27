//! How likely each bit is, and how frames change that: by what they say before their tiles (§6.3), and by what they had (§8.4).

use crate::Error;
use crate::bools::Bools;
use crate::header::Header;
use crate::tables;

/// How likely numbers are.
pub(crate) type Numbers = Each<[u8; 3]>;

/// All probabilities. Names are those of [`tables`].
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Probs {
    pub(crate) numbers: Numbers,
    pub(crate) sizes: [[[u8; 3]; 2]; 3],
    pub(crate) skips: [u8; 3],
    pub(crate) splits: [[u8; 3]; 16],
    pub(crate) modes: [[u8; 9]; 4],
    pub(crate) colours: [[u8; 9]; 10],
    pub(crate) others: [u8; 4],
    pub(crate) pairs: [u8; 5],
    pub(crate) pair_which: [u8; 5],
    pub(crate) which: [[u8; 2]; 5],
    pub(crate) ways: [[u8; 3]; 7],
    pub(crate) filters: [[u8; 2]; 4],
    pub(crate) joints: [u8; 3],
    pub(crate) vectors: [Axis; 2],
}

/// Probabilities of vectors, down or across.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Axis {
    pub(crate) sign: u8,
    pub(crate) class: [u8; 10],
    pub(crate) short_bit: u8,
    pub(crate) bits: [u8; 10],
    pub(crate) short_parts: [[u8; 3]; 2],
    pub(crate) parts: [u8; 3],
    pub(crate) short_eighth: u8,
    pub(crate) eighth: u8,
}

impl Default for Probs {
    fn default() -> Self {
        let axis = |i: usize| Axis {
            sign: crate::at(&tables::SIGNS, i),
            class: crate::at(&tables::CLASSES, i),
            short_bit: crate::at(&tables::SHORT_BIT, i),
            bits: crate::at(&tables::BITS, i),
            short_parts: crate::at(&tables::SHORT_PARTS, i),
            parts: crate::at(&tables::PARTS, i),
            short_eighth: crate::at(&tables::SHORT_EIGHTH, i),
            eighth: crate::at(&tables::EIGHTH, i),
        };
        Self {
            numbers: tables::NUMBERS,
            sizes: tables::SIZES,
            skips: tables::SKIPS,
            splits: tables::SPLITS,
            modes: tables::MODES,
            colours: tables::COLOURS,
            others: tables::OTHERS,
            pairs: tables::PAIRS,
            pair_which: tables::PAIR_WHICH,
            which: tables::WHICH,
            ways: tables::WAYS,
            filters: tables::FILTERS,
            joints: tables::JOINTS,
            vectors: [axis(0), axis(1)],
        }
    }
}

/// One for each size of square, light and colours, frames made of others or not, band, and what is next to a number.
pub(crate) type Each<T> = [[[[[T; 6]; 6]; 2]; 2]; 4];

/// How often each thing was read (§8.3).
#[derive(Clone, Debug, Default)]
pub(crate) struct Counts {
    /// Nothing, one, more.
    pub(crate) numbers: Each<[u32; 3]>,
    /// No more numbers, or more.
    pub(crate) more: Each<[u32; 2]>,
    pub(crate) sizes: [[[u32; 4]; 2]; 3],
    pub(crate) skips: [[u32; 2]; 3],
    pub(crate) splits: [[u32; 4]; 16],
    pub(crate) modes: [[u32; 10]; 4],
    pub(crate) colours: [[u32; 10]; 10],
    pub(crate) others: [[u32; 2]; 4],
    pub(crate) pairs: [[u32; 2]; 5],
    pub(crate) pair_which: [[u32; 2]; 5],
    pub(crate) which: [[[u32; 2]; 2]; 5],
    pub(crate) ways: [[u32; 4]; 7],
    pub(crate) filters: [[u32; 3]; 4],
    pub(crate) joints: [u32; 4],
    pub(crate) vectors: [AxisCounts; 2],
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct AxisCounts {
    pub(crate) sign: [u32; 2],
    pub(crate) class: [u32; 11],
    pub(crate) short_bit: [u32; 2],
    pub(crate) bits: [[u32; 2]; 10],
    pub(crate) short_parts: [[u32; 4]; 2],
    pub(crate) parts: [u32; 4],
    pub(crate) short_eighth: [u32; 2],
    pub(crate) eighth: [u32; 2],
}

/// One more of these.
#[inline]
pub(crate) fn count(list: &mut [u32], i: usize) {
    if let Some(own) = list.get_mut(i) {
        *own = own.wrapping_add(1);
    }
}

/// Trees, two entries for each bit: the next pair of them, or, as less than 1, what it is (§9.3.1).
pub(crate) const SPLIT_TREE: [i8; 6] = [0, 2, -1, 4, -2, -3];
/// `intra_mode_tree`.
pub(crate) const MODE_TREE: [i8; 18] =
    [0, 2, -9, 4, -1, 6, 8, 12, -2, 10, -4, -5, -3, 14, -8, 16, -6, -7];
/// `segment_tree`.
pub(crate) const SEGMENT_TREE: [i8; 14] = [2, 4, 6, 8, 10, 12, 0, -1, -2, -3, -4, -5, -6, -7];
/// `tx_size_32_tree`, of which those for smaller blocks are the beginning.
pub(crate) const SIZE_TREE: [i8; 6] = [0, 2, -1, 4, -2, -3];
/// `inter_mode_tree`: as the first vector that is near, as the second, none, new.
pub(crate) const WAY_TREE: [i8; 6] = [-2, 2, 0, 4, -1, -3];
/// `interp_filter_tree`.
pub(crate) const FILTER_TREE: [i8; 4] = [0, 2, -1, -2];
/// `mv_joint_tree`.
pub(crate) const JOINT_TREE: [i8; 6] = [0, 2, -1, 4, -2, -3];
/// `mv_class_tree`.
pub(crate) const CLASS_TREE: [i8; 20] =
    [0, 2, -1, 4, 6, 8, -2, -3, 10, 12, -4, -5, -6, 14, 16, 18, -7, -8, -9, -10];
/// `mv_fr_tree`.
pub(crate) const PART_TREE: [i8; 6] = [0, 2, -1, 4, -2, -3];

/// Reads one of a tree (§9.3.3).
#[inline]
pub(crate) fn tree(bools: &mut Bools<'_>, tree: &[i8], probs: &[u8]) -> u8 {
    let mut at = 0usize;
    loop {
        let bit = usize::from(bools.read(crate::at(probs, at / 2)));
        let next = crate::at(tree, at.wrapping_add(bit));
        match usize::try_from(next) {
            // (Each entry leads further on.)
            Ok(next) if next > at => at = next,
            _ => return next.unsigned_abs(),
        }
    }
}

/// How large squares are at the most (`tx_mode`), and whether blocks say how large theirs are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Largest {
    pub(crate) square: u8,
    pub(crate) said: bool,
}

/// Whether blocks are made of two frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Two {
    #[default]
    Never,
    Always,
    Said,
}

/// Which frames may go together (`setup_compound_reference_mode`): one is always there, and one of the others.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Together {
    pub(crate) always: u8,
    pub(crate) others: [u8; 2],
    /// The one that is always there is the second.
    pub(crate) is_second: bool,
}

/// What is said before the tiles.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Ways {
    pub(crate) largest: Largest,
    pub(crate) two: Two,
    pub(crate) together: Together,
}

/// How likely it is that a probability stays (`B(252)`).
const STAYS: u8 = 252;

/// By how much a probability changes (§6.3.4), and what it is then (§6.3.5).
fn changed(bools: &mut Bools<'_>, prob: u8) -> u8 {
    // (Up to three ones say how large it may be.)
    let mut ones = 0;
    while ones < 3 && bools.number(1) == 1 {
        ones = u32::saturating_add(ones, 1);
    }
    let far = match ones {
        0 => bools.number(4),
        1 => bools.number(4).wrapping_add(16),
        2 => bools.number(5).wrapping_add(32),
        _ => {
            let own = bools.number(7);
            if own < 65 {
                own.wrapping_add(64)
            } else {
                own.wrapping_shl(1).wrapping_sub(1).wrapping_add(bools.number(1))
            }
        }
    };
    let last = tables::CHANGES.len().wrapping_sub(1);
    let far = i32::from(crate::at(&tables::CHANGES, crate::size(far).min(last)));
    // Changes go to and fro, the small ones first, until one end is reached.
    let round = |middle: i32| {
        if far > middle.wrapping_mul(2) {
            far
        } else if far & 1 == 1 {
            middle.wrapping_sub(far.wrapping_add(1) / 2)
        } else {
            middle.wrapping_add(far / 2)
        }
    };
    let own = i32::from(prob).wrapping_sub(1);
    let own = if own.wrapping_mul(2) <= 255 {
        round(own).wrapping_add(1)
    } else {
        255i32.wrapping_sub(round(254i32.wrapping_sub(own)))
    };
    u8::try_from(own.clamp(1, 255)).unwrap_or(1)
}

fn change<'a>(bools: &mut Bools<'_>, probs: impl IntoIterator<Item = &'a mut u8>) {
    for prob in probs {
        if bools.read(STAYS) {
            *prob = changed(bools, *prob);
        }
    }
}

/// The same of vectors (§6.3.17).
fn replace<'a>(bools: &mut Bools<'_>, probs: impl IntoIterator<Item = &'a mut u8>) {
    for prob in probs {
        if bools.read(STAYS) {
            let own = bools.number(7).wrapping_shl(1) | 1;
            *prob = u8::try_from(own).unwrap_or(1);
        }
    }
}

impl Probs {
    /// Reads what is said before the tiles (§6.3).
    pub(crate) fn read(&mut self, data: &[u8], head: &Header) -> Result<Ways, Error> {
        let mut own = Bools::new(data).ok_or(Error::Corrupt("probabilities that are not there"))?;
        let bools = &mut own;
        let mut ways = Ways::default();
        if !head.is_exact() {
            let most = bools.number(2);
            ways.largest.square = u8::try_from(most).unwrap_or(0);
            ways.largest.said = most == 3 && bools.number(1) == 1;
        }
        if ways.largest.said {
            for (own, count) in self.sizes.iter_mut().zip(1..) {
                change(bools, own.iter_mut().flat_map(|own| own.iter_mut().take(count)));
            }
        }
        for own in self.numbers.iter_mut().take(usize::from(ways.largest.square).wrapping_add(1)) {
            if bools.number(1) == 0 {
                continue;
            }
            for bands in own.iter_mut().flatten() {
                for (band, near) in bands.iter_mut().zip([3, 6, 6, 6, 6, 6]) {
                    change(bools, band.iter_mut().take(near).flatten());
                }
            }
        }
        change(bools, &mut self.skips);
        if !head.intra {
            self.read_others(bools, head, &mut ways);
        }
        if own.is_over() { Err(Error::Truncated) } else { Ok(ways) }
    }

    fn read_others(&mut self, bools: &mut Bools<'_>, head: &Header, ways: &mut Ways) {
        change(bools, self.ways.as_flattened_mut());
        if head.filter.is_none() {
            change(bools, self.filters.as_flattened_mut());
        }
        change(bools, &mut self.others);
        // (Two frames that are both before or both after this one do not go together.)
        let [last, golden, other] = head.later;
        if last != golden || last != other {
            if bools.number(1) == 1 {
                ways.two = if bools.number(1) == 1 { Two::Said } else { Two::Always };
            }
            let (always, others, later) = if last == golden {
                (3, [1, 2], other)
            } else if last == other {
                (2, [1, 3], golden)
            } else {
                (1, [2, 3], last)
            };
            ways.together = Together { always, others, is_second: later };
        }
        if ways.two == Two::Said {
            change(bools, &mut self.pairs);
        }
        if ways.two != Two::Always {
            change(bools, self.which.as_flattened_mut());
        }
        if ways.two != Two::Never {
            change(bools, &mut self.pair_which);
        }
        change(bools, self.modes.as_flattened_mut());
        change(bools, self.splits.as_flattened_mut());
        replace(bools, &mut self.joints);
        for own in &mut self.vectors {
            replace(bools, [&mut own.sign]);
            replace(bools, &mut own.class);
            replace(bools, [&mut own.short_bit]);
            replace(bools, &mut own.bits);
        }
        for own in &mut self.vectors {
            replace(bools, own.short_parts.as_flattened_mut());
            replace(bools, &mut own.parts);
        }
        if head.fine {
            for own in &mut self.vectors {
                replace(bools, [&mut own.short_eighth, &mut own.eighth]);
            }
        }
    }
}

/// How fast probabilities are learned: after so many times as fast as it goes, and how fast that is, of 256ths (§8.4.2).
#[derive(Clone, Copy)]
struct Pace {
    enough: u32,
    most: u32,
}

/// Of all but numbers (`COUNT_SAT`, `MAX_UPDATE_FACTOR`).
const PACE: Pace = Pace { enough: 20, most: 128 };
/// Of numbers; and of those in the first frame after one that is made of no others.
const NUMBERS_PACE: Pace = Pace { enough: 24, most: 112 };
const FIRST_PACE: Pace = Pace { enough: 24, most: 128 };

/// §8.4.1.
fn learn(prob: &mut u8, [zeros, ones]: [u32; 2], pace: Pace) {
    let all = u64::from(zeros).saturating_add(ones.into());
    let share = u64::from(zeros).saturating_mul(256).saturating_add(all / 2).checked_div(all);
    let share = share.unwrap_or(128).clamp(1, 255);
    let seen = all.min(pace.enough.into());
    let factor = u64::from(pace.most).wrapping_mul(seen).checked_div(pace.enough.into());
    let factor = factor.unwrap_or(0);
    let own = u64::from(*prob).wrapping_mul(256u64.wrapping_sub(factor));
    let own = own.wrapping_add(share.wrapping_mul(factor)).wrapping_add(128).wrapping_shr(8);
    *prob = u8::try_from(own).unwrap_or(u8::MAX);
}

/// §8.4.2: how often what comes from this pair of a tree on was read.
fn learn_tree(tree: &[i8], from: usize, probs: &mut [u8], counts: &[u32]) -> u32 {
    let mut side = |entry: usize| {
        let next = crate::at(tree, entry);
        match usize::try_from(next) {
            Ok(next) if next > from => learn_tree(tree, next, probs, counts),
            _ => crate::at(counts, next.unsigned_abs().into()),
        }
    };
    let both = [side(from), side(from.wrapping_add(1))];
    if let Some(prob) = probs.get_mut(from / 2) {
        learn(prob, both, PACE);
    }
    both[0].wrapping_add(both[1])
}

fn learn_all<const N: usize, const M: usize>(
    tree: &[i8],
    probs: &mut [[u8; N]],
    counts: &[[u32; M]],
) {
    for (probs, counts) in probs.iter_mut().zip(counts) {
        learn_tree(tree, 0, probs, counts);
    }
}

fn learn_bits(probs: &mut [u8], counts: &[[u32; 2]]) {
    for (prob, counts) in probs.iter_mut().zip(counts) {
        learn(prob, *counts, PACE);
    }
}

impl Probs {
    /// What a frame leaves: `before` are the probabilities that it had before it said how they change (§6.1.2, §8.4). `is_first`: the one before
    /// it was made of no others.
    pub(crate) fn learned(
        &self,
        before: &Self,
        counts: &Counts,
        (head, ways): (&Header, &Ways),
        is_first: bool,
    ) -> Self {
        // (A frame that is made of no others keeps what it said of how large squares are, and of skipped blocks.)
        let mut own = before.clone();
        let pace = if is_first && !head.intra { FIRST_PACE } else { NUMBERS_PACE };
        let probs = own.numbers.as_flattened_mut().as_flattened_mut().as_flattened_mut();
        let numbers = counts.numbers.as_flattened().as_flattened().as_flattened();
        let more = counts.more.as_flattened().as_flattened().as_flattened();
        let each = probs.as_flattened_mut().iter_mut().zip(numbers.as_flattened());
        for ((probs, &[none, one, others]), more) in each.zip(more.as_flattened()) {
            learn(&mut probs[0], *more, pace);
            learn(&mut probs[1], [none, one.wrapping_add(others)], pace);
            learn(&mut probs[2], [one, others], pace);
        }
        if head.intra {
            (own.sizes, own.skips) = (self.sizes, self.skips);
            return own;
        }
        learn_bits(&mut own.others, &counts.others);
        learn_bits(&mut own.pairs, &counts.pairs);
        learn_bits(&mut own.pair_which, &counts.pair_which);
        learn_bits(own.which.as_flattened_mut(), counts.which.as_flattened());
        learn_all(&WAY_TREE, &mut own.ways, &counts.ways);
        learn_all(&MODE_TREE, &mut own.modes, &counts.modes);
        learn_all(&MODE_TREE, &mut own.colours, &counts.colours);
        learn_all(&SPLIT_TREE, &mut own.splits, &counts.splits);
        learn_bits(&mut own.skips, &counts.skips);
        if head.filter.is_none() {
            learn_all(&FILTER_TREE, &mut own.filters, &counts.filters);
        }
        if ways.largest.said {
            let trees = [&[0, -1][..], &[0, 2, -1, -2][..], &SIZE_TREE[..]];
            for ((probs, counts), tree) in own.sizes.iter_mut().zip(&counts.sizes).zip(trees) {
                learn_all(tree, probs, counts);
            }
        }
        learn_tree(&JOINT_TREE, 0, &mut own.joints, &counts.joints);
        for (own, counts) in own.vectors.iter_mut().zip(&counts.vectors) {
            learn(&mut own.sign, counts.sign, PACE);
            learn_tree(&CLASS_TREE, 0, &mut own.class, &counts.class);
            learn(&mut own.short_bit, counts.short_bit, PACE);
            learn_bits(&mut own.bits, &counts.bits);
            learn_all(&PART_TREE, &mut own.short_parts, &counts.short_parts);
            learn_tree(&PART_TREE, 0, &mut own.parts, &counts.parts);
            if head.fine {
                learn(&mut own.short_eighth, counts.short_eighth, PACE);
                learn(&mut own.eighth, counts.eighth, PACE);
            }
        }
        own
    }
}

impl Counts {
    /// What was read in tiles beside each other.
    pub(crate) fn add(&mut self, other: &Self) {
        fn all<'a>(to: impl Iterator<Item = &'a mut u32>, from: impl Iterator<Item = &'a u32>) {
            for (to, from) in to.zip(from) {
                *to = to.wrapping_add(*from);
            }
        }
        all(
            self.numbers.iter_mut().flatten().flatten().flatten().flatten().flatten(),
            other.numbers.iter().flatten().flatten().flatten().flatten().flatten(),
        );
        all(
            self.more.iter_mut().flatten().flatten().flatten().flatten().flatten(),
            other.more.iter().flatten().flatten().flatten().flatten().flatten(),
        );
        all(self.sizes.iter_mut().flatten().flatten(), other.sizes.iter().flatten().flatten());
        all(self.skips.iter_mut().flatten(), other.skips.iter().flatten());
        all(self.splits.iter_mut().flatten(), other.splits.iter().flatten());
        all(self.modes.iter_mut().flatten(), other.modes.iter().flatten());
        all(self.colours.iter_mut().flatten(), other.colours.iter().flatten());
        all(self.others.iter_mut().flatten(), other.others.iter().flatten());
        all(self.pairs.iter_mut().flatten(), other.pairs.iter().flatten());
        all(self.pair_which.iter_mut().flatten(), other.pair_which.iter().flatten());
        all(self.which.iter_mut().flatten().flatten(), other.which.iter().flatten().flatten());
        all(self.ways.iter_mut().flatten(), other.ways.iter().flatten());
        all(self.filters.iter_mut().flatten(), other.filters.iter().flatten());
        all(self.joints.iter_mut(), other.joints.iter());
        for (to, from) in self.vectors.iter_mut().zip(&other.vectors) {
            all(to.sign.iter_mut(), from.sign.iter());
            all(to.class.iter_mut(), from.class.iter());
            all(to.short_bit.iter_mut(), from.short_bit.iter());
            all(to.bits.iter_mut().flatten(), from.bits.iter().flatten());
            all(to.short_parts.iter_mut().flatten(), from.short_parts.iter().flatten());
            all(to.parts.iter_mut(), from.parts.iter());
            all(to.short_eighth.iter_mut(), from.short_eighth.iter());
            all(to.eighth.iter_mut(), from.eighth.iter());
        }
    }
}
