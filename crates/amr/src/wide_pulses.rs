//! The pulses of wide AMR. A part has four tracks of sixteen places, and each has up to six pulses; the slowest mode has two tracks of thirty-two.
//!
//! A number tells the pulses of a track without telling which is the first: that saves bits. So numbers of more pulses are made of numbers of
//! fewer: by the half that they are in.

use crate::wide::{PART, Told};

/// How large a pulse is, of 2^9: one.
const PULSE: i16 = 512;

/// One track.
struct Track<'a> {
    to: &'a mut [i16; PART],
    at: usize,
}

/// So many bits of a number from there.
fn bits(own: u32, from: u32, count: u32) -> u32 {
    own.wrapping_shr(from) & 1u32.wrapping_shl(count).wrapping_sub(1)
}

impl Track<'_> {
    /// A pulse: four bits of a place, and one for its sign.
    fn put(&mut self, own: u32) {
        let at = usize::try_from(own & 15).unwrap_or(0).wrapping_mul(4).wrapping_add(self.at);
        if let Some(to) = self.to.get_mut(at) {
            *to = to.saturating_add(if own & 16 == 0 { PULSE } else { -PULSE });
        }
    }

    // Each of these has `size` bits for a place, and the places begin at `from`.

    fn one(&mut self, own: u32, size: u32, from: u32) {
        let sign = bits(own, size, 1).wrapping_mul(16);
        self.put(bits(own, 0, size).wrapping_add(from).wrapping_add(sign));
    }

    /// One bit is for two signs: where they differ, the second place is before the first.
    fn two(&mut self, own: u32, size: u32, from: u32) {
        let (one, other) = (bits(own, size, size), bits(own, 0, size));
        let sign = bits(own, size.wrapping_mul(2), 1);
        let second = if other < one { sign ^ 1 } else { sign };
        self.put(one.wrapping_add(from).wrapping_add(sign.wrapping_mul(16)));
        self.put(other.wrapping_add(from).wrapping_add(second.wrapping_mul(16)));
    }

    /// Two that are in the same half.
    fn near(&mut self, own: u32, size: u32, from: u32) {
        let less = size.wrapping_sub(1);
        let half = bits(own, size.wrapping_add(less), 1).wrapping_shl(less);
        self.two(bits(own, 0, size.wrapping_add(less)), less, from.wrapping_add(half));
    }

    fn three(&mut self, own: u32, size: u32, from: u32) {
        self.near(own, size, from);
        self.one(own.wrapping_shr(size.wrapping_mul(2)), size, from);
    }

    /// Four of which it is not told how many are in each half.
    fn any_four(&mut self, own: u32, size: u32, from: u32) {
        self.near(own, size, from);
        self.two(own.wrapping_shr(size.wrapping_mul(2)), size, from);
    }

    fn four(&mut self, own: u32, size: u32, from: u32) {
        let less = size.wrapping_sub(1);
        let half = from.wrapping_add(1u32.wrapping_shl(less));
        let rest = |times: u32| own.wrapping_shr(less.wrapping_mul(times).wrapping_add(1));
        match bits(own, less.wrapping_mul(4).wrapping_add(2), 2) {
            0 => {
                let is_second = rest(4) & 1 == 1;
                self.any_four(own, less, if is_second { half } else { from });
            }
            1 => {
                self.one(rest(3), less, from);
                self.three(own, less, half);
            }
            2 => {
                self.two(rest(2), less, from);
                self.two(own, less, half);
            }
            _ => {
                self.three(rest(1), less, from);
                self.one(own, less, half);
            }
        }
    }

    fn five(&mut self, own: u32, size: u32, from: u32) {
        let less = size.wrapping_sub(1);
        let half = bits(own, size.wrapping_mul(5).wrapping_sub(1), 1).wrapping_shl(less);
        let three = own.wrapping_shr(size.wrapping_mul(2).wrapping_add(1));
        self.three(three, less, from.wrapping_add(half));
        self.two(own, size, from);
    }

    fn six(&mut self, own: u32, size: u32, from: u32) {
        let less = size.wrapping_sub(1);
        let half = from.wrapping_add(1u32.wrapping_shl(less));
        let is_second = bits(own, less.wrapping_mul(6).wrapping_add(1), 1) == 1;
        let (more, fewer) = if is_second { (half, from) } else { (from, half) };
        let rest = |times: u32| own.wrapping_shr(less.wrapping_mul(times).wrapping_add(1));
        match bits(own, less.wrapping_mul(6).wrapping_add(2), 2) {
            0 => {
                self.five(rest(1), less, more);
                self.one(own, less, more);
            }
            1 => {
                self.five(rest(1), less, more);
                self.one(own, less, fewer);
            }
            2 => {
                self.four(rest(2), less, more);
                self.two(own, less, fewer);
            }
            _ => {
                self.three(rest(3), less, from);
                self.three(own, less, half);
            }
        }
    }
}

/// How many pulses the tracks of each mode have, from the second on.
const COUNTS: [[u8; 4]; 8] = [
    [1, 1, 1, 1],
    [2, 2, 2, 2],
    [3, 3, 2, 2],
    [3, 3, 3, 3],
    [4, 4, 4, 4],
    [5, 5, 4, 4],
    [6, 6, 6, 6],
    [6, 6, 6, 6],
];

/// The pulses of a part.
pub(crate) fn read(mode: usize, told: &mut Told) -> [i16; PART] {
    let mut to = [0; PART];
    let Some(at) = mode.checked_sub(1) else {
        for at in 0..2usize {
            let is_less = told.next(1) == 1;
            if let Some(to) = to.get_mut(told.place(5).wrapping_mul(2).wrapping_add(at)) {
                *to = if is_less { -PULSE } else { PULSE };
            }
        }
        return to;
    };
    let counts = COUNTS.get(at).copied().unwrap_or([0; 4]);
    let mut next = |count: usize| u32::try_from(told.next(count)).unwrap_or(0);
    // (What has more than 14 bits is told in two numbers, the first ones of all tracks first.)
    let firsts = counts.map(|count| match count {
        4 => next(2),
        5 => next(10),
        6 => next(11),
        _ => 0,
    });
    for ((count, first), at) in counts.into_iter().zip(firsts).zip(0usize..4) {
        let mut track = Track { to: &mut to, at };
        match count {
            1 => track.one(next(5), 4, 0),
            2 => track.two(next(9), 4, 0),
            3 => track.three(next(13), 4, 0),
            4 => track.four(first.wrapping_shl(14) | next(14), 4, 0),
            5 => track.five(first.wrapping_shl(10) | next(10), 4, 0),
            _ => track.six(first.wrapping_shl(11) | next(11), 4, 0),
        }
    }
    to
}
