//! The pulses of speech in USAC: a quarter of a block has some of 1 and -1, on four tracks of every fourth sample (ISO/IEC 23003-3, 7.14).

use crate::bits::Bits;

/// Samples that pulses are stored for.
pub(crate) const PART: usize = 64;
/// The pulses of so many samples.
pub(crate) type Pulses = [i8; PART];
/// Bits of the four numbers, of each number of a frame but the sixth.
const SIZES: [[u8; 4]; 8] = [
    [5, 5, 5, 5],
    [9, 9, 5, 5],
    [9, 9, 9, 9],
    [13, 13, 9, 9],
    [13, 13, 13, 13],
    [0, 0, 0, 0],
    [1, 5, 1, 5],
    [1, 5, 5, 5],
];

/// The pulses of one track.
struct Track<'a> {
    pulses: &'a mut Pulses,
    track: usize,
}

impl Track<'_> {
    fn add(&mut self, place: u32, is_less: bool) {
        let place = usize::try_from(place).unwrap_or(0).wrapping_mul(4).wrapping_add(self.track);
        if let Some(to) = self.pulses.get_mut(place) {
            *to = to.saturating_add(if is_less { -1 } else { 1 });
        }
    }

    /// One pulse on one of `2^bits` places from `from` on.
    fn one(&mut self, number: u32, bits: u32, from: u32) {
        self.add(low(number, bits).wrapping_add(from), has(number, bits));
    }

    /// Two pulses: their order says whether their signs are the same.
    fn two(&mut self, number: u32, bits: u32, from: u32) {
        let (one, two) = (low(number.wrapping_shr(bits), bits), low(number, bits));
        let is_less = has(number, bits.wrapping_mul(2));
        self.add(one.wrapping_add(from), is_less);
        self.add(two.wrapping_add(from), is_less != (two < one));
    }

    /// Three pulses: two are in the same half.
    fn three(&mut self, number: u32, bits: u32, from: u32) {
        let half = bits.wrapping_sub(1);
        let is_second = has(number, half.wrapping_add(bits));
        let more = if is_second { 1u32.wrapping_shl(half) } else { 0 };
        self.two(number, half, from.wrapping_add(more));
        self.one(number.wrapping_shr(bits.wrapping_mul(2)), bits, from);
    }

    /// Four pulses on 16 places: how many are in the first half comes first.
    fn four(&mut self, number: u32) {
        match low(number.wrapping_shr(14), 2) {
            0 => {
                let from = if has(number, 13) { 8u32 } else { 0 };
                let more = if has(number, 5) { 4 } else { 0 };
                self.two(number, 2, from.wrapping_add(more));
                self.two(number.wrapping_shr(6), 3, from);
            }
            1 => {
                self.one(number.wrapping_shr(10), 3, 0);
                self.three(number, 3, 8);
            }
            2 => {
                self.two(number.wrapping_shr(7), 3, 0);
                self.two(number, 3, 8);
            }
            _ => {
                self.three(number.wrapping_shr(4), 3, 0);
                self.one(number, 3, 8);
            }
        }
    }
}

/// The lowest bits of a number.
fn low(number: u32, bits: u32) -> u32 {
    number & 1u32.wrapping_shl(bits).wrapping_sub(1)
}

/// Whether a number has a bit.
fn has(number: u32, bit: u32) -> bool {
    number.wrapping_shr(bit) & 1 == 1
}

/// Reads the pulses of so many samples: `sort` says how many there are.
pub(crate) fn read(bits: &mut Bits<'_>, sort: usize) -> Pulses {
    let mut pulses = [0; PART];
    if sort == 5 {
        let high = [0; 4].map(|_: u32| bits.read(2));
        for (track, high) in (0..4).zip(high) {
            let number = high.wrapping_shl(14) | bits.read(14);
            Track { pulses: &mut pulses, track }.four(number);
        }
        return pulses;
    }
    let sizes = SIZES.get(sort).copied().unwrap_or_default();
    let numbers = sizes.map(|own| bits.read(own));
    let [one, two, three, four] = numbers;
    let mut on = |track: usize, number: u32| Track { pulses: &mut pulses, track }.one(number, 4, 0);
    match sort {
        6 => {
            on(if one == 0 { 0 } else { 2 }, two);
            on(if three == 0 { 1 } else { 3 }, four);
        }
        7 => {
            on(0, two);
            on(if one == 0 { 2 } else { 1 }, three);
            on(if one == 0 { 3 } else { 2 }, four);
        }
        _ => {
            for ((track, number), size) in (0..4).zip(numbers).zip(sizes) {
                let mut own = Track { pulses: &mut pulses, track };
                match size {
                    5 => own.one(number, 4, 0),
                    9 => own.two(number, 4, 0),
                    _ => own.three(number, 4, 0),
                }
            }
        }
    }
    pulses
}
