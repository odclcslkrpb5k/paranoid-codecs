//! The numbers of waves, as many bits as were found for each (ETSI TS 102 366, 6.3 and E.2.4.4).

use crate::bits::Bits;
use crate::vectors::VECTORS;

/// Waves of a block.
const WAVES: usize = 256;
/// How many bits numbers of the kinds from 6 on have (Table 6.17).
const LONG: [u8; 10] = [5, 6, 7, 8, 9, 10, 11, 12, 14, 16];
/// And those that are six blocks' at once, of the kinds from 8 on (Table E.2.2).
const HYBRID_LONG: [u8; 12] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16];
/// The first kind of those that has a number for each block; those below are one for all six, in so many bits (Table E.2.2), and begin so
/// far into the list of them.
const SINGLE: u8 = 8;
const VECTOR: [(u8, usize); 7] = [(2, 0), (3, 4), (4, 12), (5, 28), (7, 60), (8, 188), (9, 444)];

/// The cosines of 1 to 5 twelfths of half a turn, times the root of 2.
const HALVES: [f32; 5] =
    [1.366_025_4, 1.224_744_9, 1.0, std::f32::consts::FRAC_1_SQRT_2, 0.366_025_4];

/// Numbers that were stored with one before them.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Groups {
    /// Of three steps, of five, and of eleven: what is left, and how many they are.
    three: (u16, u8),
    five: (u16, u8),
    eleven: (u16, u8),
}

/// The next of `count` numbers of `steps` steps that are stored in one of so many bits.
fn grouped(bits: &mut Bits<'_>, left: &mut (u16, u8), steps: u16, count: u8, long: u8) -> f32 {
    if left.1 == 0 {
        *left = (bits.read(long), count);
    }
    left.1 = left.1.wrapping_sub(1);
    // (The first is the highest.)
    let below = if left.1 == 2 {
        steps.wrapping_mul(steps)
    } else if left.1 == 1 {
        steps
    } else {
        1
    };
    let own = left.0.checked_div(below).unwrap_or(0);
    left.0 = left.0.checked_rem(below).unwrap_or(0);
    middle(own, steps)
}

/// A step of so many, the one in the middle being 0.
fn middle(own: u16, steps: u16) -> f32 {
    (2.0 * f32::from(own) + 1.0 - f32::from(steps)) / f32::from(steps)
}

/// The next number that is below zero if its first bit is 1: from -1 to 1.
fn signed(bits: &mut Bits<'_>, long: u8) -> f32 {
    let own = bits.read(long).wrapping_shl(16u32.wrapping_sub(long.into()));
    f32::from(i16::from_ne_bytes(own.to_ne_bytes())) / 32768.0
}

impl Groups {
    /// The next number, of a kind from 1 to 15.
    pub(crate) fn number(&mut self, bits: &mut Bits<'_>, kind: u8) -> f32 {
        match kind {
            1 => grouped(bits, &mut self.three, 3, 3, 5),
            2 => grouped(bits, &mut self.five, 5, 3, 7),
            3 => middle(bits.read(3), 7),
            4 => grouped(bits, &mut self.eleven, 11, 2, 7),
            5 => middle(bits.read(4), 15),
            _ => {
                let at = usize::from(kind).wrapping_sub(6);
                LONG.get(at).map_or(0.0, |long| signed(bits, *long))
            }
        }
    }
}

/// Reads all six blocks' numbers of one channel, whose waves have `kinds`: 0 for those that have none.
pub(crate) fn hybrid(bits: &mut Bits<'_>, kinds: &[u8], to: &mut [[f32; WAVES]]) {
    let mode = bits.read(2);
    // Kinds from 8 on, up to one of these, say how much each number was made louder.
    let end = if mode < 2 { 12 } else { 17 };
    let has_gain = |kind: u8| mode > 0 && (SINGLE..end).contains(&kind);
    let mut gains = [0u8; WAVES];
    let mut group = (0u16, 0u8);
    for (to, _) in gains.iter_mut().zip(kinds).filter(|(_, kind)| has_gain(**kind)) {
        *to = match mode {
            3 => {
                if group.1 == 0 {
                    // (More than 26 mean nothing.)
                    group = (bits.read(5).min(26), 3);
                }
                group.1 = group.1.wrapping_sub(1);
                let below = [1u16, 3, 9].get(usize::from(group.1)).copied().unwrap_or(1);
                let own = group.0.checked_div(below).unwrap_or(0);
                group.0 = group.0.checked_rem(below).unwrap_or(0);
                u8::try_from(own).unwrap_or(0)
            }
            2 => bits.small(1).wrapping_mul(2),
            _ => bits.small(1),
        };
    }
    for (at, (kind, gain)) in kinds.iter().zip(&gains).enumerate() {
        let own = six(bits, *kind, *gain);
        for (to, own) in to.iter_mut().zip(blocks(&own)) {
            if let Some(to) = to.get_mut(at) {
                *to = own;
            }
        }
    }
}

/// The six numbers of a kind.
fn six(bits: &mut Bits<'_>, kind: u8, gain: u8) -> [f32; 6] {
    let vector = kind.checked_sub(1).and_then(|own| VECTOR.get(usize::from(own)));
    if let Some((long, from)) = vector {
        let own = VECTORS.get(from.wrapping_add(bits.count(*long))).copied().unwrap_or_default();
        return own.map(|own| f32::from(own) / 32768.0);
    }
    let long = kind.checked_sub(SINGLE).and_then(|own| HYBRID_LONG.get(usize::from(own)));
    let mut own = [0.0; 6];
    if let Some(long) = long {
        for to in &mut own {
            *to = single(bits, *long, gain);
        }
    }
    own
}

/// 2 to the power of `-of`.
fn half(of: u8) -> f32 {
    1.0 / f32::from(1u16.checked_shl(of.into()).unwrap_or(u16::MAX))
}

/// A number of so many bits, or if it was made louder by `gain` times 6 dB, of fewer: those that did not fit then have more after them.
/// (What Tables E.2.5 and E.2.6 say in numbers of 16 bits.)
fn single(bits: &mut Bits<'_>, long: u8, gain: u8) -> f32 {
    if gain == 0 {
        // (2 ^ `long` - 1 steps from -1 to 1.)
        return signed(bits, long) / (1.0 - half(long));
    }
    let small = signed(bits, long.saturating_sub(gain));
    let less = half(gain);
    if small > -1.0 {
        return small * less;
    }
    // Large ones begin where the small ones end, and go on up to 1 in both directions.
    let (long, step) = if gain == 1 {
        let long = long.saturating_sub(1);
        (long, half(long) / (1.0 - half(long)))
    } else {
        (long, 0.75 * 2.0 * half(long) / (1.0 - half(long)))
    };
    let own = signed(bits, long) / half(long.saturating_sub(1));
    if own < 0.0 { step.mul_add(own + 1.0, -less) } else { step.mul_add(own, less) }
}

/// What the six numbers were made of, a wave each of how one bin's numbers go up and down.
///
/// The standard prints twice the sum where this is the root of 2 times it (E.2.4.5). By that real streams would get louder by 3 dB
/// wherever a channel goes from waves of one block each to these, and softer again where it goes back.
fn blocks(own: &[f32; 6]) -> [f32; 6] {
    let [first, one, two, three, four, five] = *own;
    let [c1, c2, c3, c4, c5] = HALVES;
    let even = [
        c2.mul_add(two, c4 * four),
        -std::f32::consts::SQRT_2 * four,
        c4.mul_add(four, -(c2 * two)),
    ];
    let odd = [
        c1 * one + c3 * three + c5 * five,
        c3 * one - c3 * three - c3 * five,
        c5 * one - c3 * three + c1 * five,
    ];
    let mut to = [0.0; 6];
    let (low, high) = to.split_at_mut_checked(3).unwrap_or((&mut [], &mut []));
    for (((low, high), even), odd) in low.iter_mut().zip(high.iter_mut().rev()).zip(even).zip(odd) {
        (*low, *high) = (first + even + odd, first + even - odd);
    }
    to
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::{PI, SQRT_2};

    #[test]
    fn six_blocks_are_what_their_sum_is() {
        let own = [0.3, -0.7, 0.2, 0.9, -0.4, 0.6];
        for (block, ours) in (0u8..).zip(blocks(&own)) {
            let wave = |(at, own): (u8, &f32)| {
                let root = if at == 0 { 1.0 / SQRT_2 } else { 1.0 };
                let along = f64::from(at) * (2.0 * f64::from(block) + 1.0) * PI / 12.0;
                SQRT_2 * root * f64::from(*own) * along.cos()
            };
            let exact: f64 = (0u8..).zip(&own).map(wave).sum();
            assert!((f64::from(ours) - exact).abs() < 1e-5, "{block}: {ours} {exact}");
        }
    }

    /// The standard's constants for large numbers (Table E.2.6): `x + a * x + b`.
    #[test]
    fn large_numbers_are_as_in_the_table() {
        // Of kinds 8 and 13, for twice and four times as loud: a, and b for those from 0 on and those below.
        let rows: [(u8, u8, i16, i16, i16); 4] = [
            (3, 1, -0x2AAB, 0x4000, -0x1555),
            (3, 2, -0x1249, 0x2000, -0x0492),
            (8, 1, -0x3F7F, 0x4000, -0x3EFE),
            (8, 2, -0x1FA0, 0x2000, -0x1F3F),
        ];
        for (long, gain, a, up, down) in rows {
            let tag = long - gain;
            let more = if gain == 1 { long - 1 } else { long };
            for code in 0..1u16 << more {
                // The tag, a 1 and then only 0, and the number.
                let all = 1u32 << (tag - 1) << (32 - tag) | u32::from(code) << (32 - tag - more);
                let ours = single(&mut Bits::new(&all.to_be_bytes()), long, gain);
                let own = signed(&mut Bits::new(&(code << (16 - more)).to_be_bytes()), more);
                let b = if own < 0.0 { down } else { up };
                let [a, b] = [a, b].map(|own| f32::from(own) / 32768.0);
                let exact = own + a * own + b;
                assert!((ours - exact).abs() < 1e-4, "{long} {gain} {code}: {ours} {exact}");
            }
        }
    }
}
