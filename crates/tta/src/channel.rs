//! What is known of a channel while a frame is read: how large its numbers are, and two predictions that learn.

use crate::bits::Bits;

/// The bits that numbers are thought to have at first below those that are counted.
const BITS: u32 = 10;

/// How large numbers are of late, in sixteenths: so many bits are stored of each below its high part, which is counted.
#[derive(Clone, Copy, Debug)]
struct Size {
    bits: u32,
    sum: u32,
}

/// The sum at which numbers have so many bits.
fn mark(bits: u32) -> u32 {
    if bits < 28 { 16u32.wrapping_shl(bits) } else { 1 << 31 }
}

impl Size {
    /// At the start of each frame: numbers of so many bits, and the sum that goes with them.
    const NEW: Self = Self { bits: BITS, sum: 16 << BITS };

    #[inline]
    fn learn(&mut self, own: u32) {
        self.sum = self.sum.wrapping_add(own).wrapping_sub(self.sum.wrapping_shr(4));
        // (Only what is damaged comes to 32.)
        if self.bits > 0 && self.sum < mark(self.bits) {
            self.bits = self.bits.wrapping_sub(1);
        } else if self.bits < 32 && self.sum > mark(self.bits.wrapping_add(1)) {
            self.bits = self.bits.wrapping_add(1);
        }
    }
}

/// How many samples and steps before a sample are looked at.
const ORDER: usize = 8;

#[derive(Clone, Copy, Debug)]
pub(crate) struct Channel {
    small: Size,
    large: Size,
    /// By how much each of the last samples counts, which way that grows, and those themselves: four samples, and then steps, and steps of steps.
    by: [i32; ORDER],
    ways: [i32; ORDER],
    past: [i32; ORDER],
    /// What was left the last time.
    left: i32,
    last: i32,
}

/// How far a prediction is moved down, by the bytes of a sample; and how near one sample is thought to be to the last.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Shifts {
    learned: u32,
    near: u32,
}

impl Shifts {
    pub(crate) fn new(bytes: u32) -> Self {
        match bytes {
            1 => Self { learned: 10, near: 4 },
            2 => Self { learned: 9, near: 5 },
            _ => Self { learned: 10, near: 5 },
        }
    }
}

impl Channel {
    pub(crate) const NEW: Self = Self {
        small: Size::NEW,
        large: Size::NEW,
        by: [0; ORDER],
        ways: [0; ORDER],
        past: [0; ORDER],
        left: 0,
        last: 0,
    };

    /// The next number that is stored.
    #[inline]
    fn number(&mut self, bits: &mut Bits<'_>) -> i32 {
        let ones = bits.ones();
        // (31 bits at the most: see `mark`.)
        let own = if ones == 0 {
            bits.get(self.small.bits)
        } else {
            let high = ones.wrapping_sub(1).wrapping_shl(self.large.bits);
            let own = high.wrapping_add(bits.get(self.large.bits));
            self.large.learn(own);
            own.wrapping_add(1u32.wrapping_shl(self.small.bits))
        };
        self.small.learn(own);
        // (1, -1, 2, -2 and so on; and first 0.)
        let half = own.wrapping_shr(1).cast_signed();
        if own & 1 == 1 { half.wrapping_add(1) } else { half.wrapping_neg() }
    }

    /// The next sample, before it is told apart from the other channels'.
    #[inline]
    pub(crate) fn next(&mut self, bits: &mut Bits<'_>, shifts: Shifts) -> i32 {
        let left = self.number(bits);
        let sign = self.left.signum();
        let mut sum = 1i32.wrapping_shl(shifts.learned.wrapping_sub(1));
        for ((by, way), past) in self.by.iter_mut().zip(self.ways).zip(self.past) {
            *by = by.wrapping_add(way.wrapping_mul(sign));
            sum = sum.wrapping_add(by.wrapping_mul(past));
        }
        let own = left.wrapping_add(sum.wrapping_shr(shifts.learned));
        self.left = left;
        let [_, past @ .., second, step, last] = self.past;
        let [_, ways @ .., _, _, _] = self.ways;
        // (Which way each is, and how much it counts for that: a sign, or twice that, or four times.)
        let way = |own: i32, by: i32| own.wrapping_shr(30) & !by.wrapping_sub(1) | by;
        let new = [way(past[3], 1), way(second, 2), way(step, 2), way(last, 4)];
        self.ways = [ways[0], ways[1], ways[2], ways[3], new[0], new[1], new[2], new[3]];
        let first = own.wrapping_sub(last);
        let then = first.wrapping_sub(step);
        let third = then.wrapping_sub(second);
        self.past = [past[0], past[1], past[2], past[3], third, then, first, own];
        // (Nearly as the last one was.)
        let last = i64::from(self.last);
        let near = last.wrapping_shl(shifts.near).wrapping_sub(last).wrapping_shr(shifts.near);
        self.last = own.wrapping_add(crate::low(near));
        self.last
    }
}
