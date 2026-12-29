//! Streams without loss that the tests make: all of it by lot, and all of it is what a decoder can be given.
#![expect(
    clippy::arithmetic_side_effects,
    clippy::needless_for_each,
    reason = "tests stop where a number does not fit; and a line for each thing that is written is easier to read"
)]

use crate::made::{Lot, Writer};
use crate::substream::sum;

/// What is chosen for a frame.
#[derive(Clone, Debug)]
pub(crate) struct Exact {
    /// Speakers of each set.
    pub(crate) sets: Vec<Vec<u32>>,
    /// Channels are what the core lacks, but for those that it does not have.
    pub(crate) core: Vec<u32>,
    pub(crate) has_halves: bool,
    /// Samples of a piece, as how many times two, and pieces.
    pub(crate) piece: u32,
    pub(crate) pieces: u32,
    /// The number of its rate (table 7-9): 12 is 48000, 13 is 96000 and 14 is 192000.
    pub(crate) rate: u32,
    pub(crate) room: u32,
}

fn small(own: usize) -> u32 {
    u32::try_from(own).unwrap()
}

fn long(own: u32) -> usize {
    usize::try_from(own).unwrap()
}

/// Ends a part that begins at a byte: `places` is where its size is, and how many bits that has.
pub(crate) fn seal(to: &mut Writer, from: usize, summed: usize, (at, bits): (usize, u32)) {
    to.align(1);
    let size = small(to.bytes.len() - from + 2 - 1);
    patch(to, at, bits, size);
    let own = sum(&to.bytes[summed..]);
    to.put(own.into(), 16);
}

/// A substream with some kinds of sound, by the bit that says that each is there.
pub(crate) fn substream(all: &[(u32, Vec<u8>)], channels: usize, ways: (u32, u32)) -> Vec<u8> {
    substream_at(0, all, channels, ways)
}

/// One with a number: a packet can have four.
pub(crate) fn substream_at(
    number: u32,
    all: &[(u32, Vec<u8>)],
    channels: usize,
    (room, rate): (u32, u32),
) -> Vec<u8> {
    let long = all.iter().map(|own| own.1.len()).sum::<usize>();
    let mut to = Writer::default();
    to.put(crate::substream::MARK, 32);
    to.put(0, 8);
    to.put(number, 2);
    to.flag(true);
    to.put(0, 12);
    let sizes = to.count;
    to.put(0, 20);
    // Of which clock, and how long; one programme with one kind of sound.
    to.flag(true);
    to.put(0, 5);
    to.flag(false);
    to.put(0, 6);
    to.put(1, number + 1);
    to.put(1, 8);
    to.flag(false);
    to.put(small(long - 1), 20);
    let own = to.count;
    to.put(0, 9);
    to.put(0, 3);
    to.put(0, 3);
    to.put(room - 1, 5);
    to.put(rate, 4);
    to.put(small(channels - 1), 8);
    to.flag(true);
    to.put(0, u32::from(channels > 2) + u32::from(channels > 6));
    to.flag(false);
    to.put(0, 3);
    to.put(0, 2);
    to.put(0, 2);
    to.put(all.iter().map(|own| own.0).sum(), 12);
    for (kind, own) in all {
        let bits = match kind {
            0x80 => 12,
            0x200 => 20,
            _ => 14,
        };
        assert!(own.len() <= 1 << bits, "{kind} {}", own.len());
        to.put(small(own.len() - 1), bits);
        if *kind & 0x300 != 0 {
            to.flag(false);
        }
        if *kind == 0x200 {
            to.put(0, 3);
        }
    }
    // (Its bytes are counted from where it begins, which is within one.)
    while !(to.count - own).is_multiple_of(8) {
        to.put(0, 1);
    }
    let size = small((to.count - own) / 8);
    patch(&mut to, own, 9, size - 1);
    to.align(1);
    while !(to.bytes.len() + 2).is_multiple_of(4) {
        to.put(0, 8);
    }
    // (The size of all of it is within what is summed.)
    let whole = small(to.bytes.len() + 2 + long - 1);
    patch(&mut to, sizes, 20, whole);
    seal(&mut to, 0, 5, (43, 12));
    all.iter().for_each(|own| to.bytes.extend_from_slice(&own.1));
    to.bytes
}

/// Writes a number where there is room for it.
pub(crate) fn patch(to: &mut Writer, at: usize, bits: u32, own: u32) {
    assert!(own < 1 << bits, "{own} {bits}");
    for bit in 0..long(bits) {
        let one = u8::try_from(own >> (long(bits) - 1 - bit) & 1).unwrap();
        let at = at + bit;
        to.bytes[at / 8] |= one << (7 - at % 8);
    }
}

/// How a half of a set was said to be stored.
struct Half {
    orders: Vec<u32>,
    /// Bytes of the lowest bits of a piece, and how many of a sample they are.
    lows: usize,
    low_bits: Vec<u32>,
}

impl Exact {
    /// The substream with the frame.
    pub(crate) fn substream(&self, lot: &mut Lot) -> Vec<u8> {
        let channels = self.sets.iter().map(Vec::len).sum();
        substream(&[(0x200, self.frame(lot))], channels, (self.room, self.rate))
    }

    fn frame(&self, lot: &mut Lot) -> Vec<u8> {
        let has_lows = lot.one_of(2);
        let sums = lot.up_to(3);
        let mut to = Writer::default();
        to.put(0x41A2_9547, 32);
        to.put(0, 4);
        to.put(0, 8);
        to.put(23, 5);
        let size_at = to.count;
        to.put(0, 24);
        to.put(small(self.sets.len() - 1), 4);
        to.put(self.pieces.trailing_zeros(), 4);
        to.put(self.piece, 4);
        // Bits of a piece's size.
        to.put(19, 5);
        to.put(sums, 2);
        to.flag(has_lows);
        to.put(31, 5);
        let fixed = if has_lows && lot.one_of(3) { lot.up_to(4) } else { 0 };
        to.put(fixed, if has_lows { 4 } else { 0 });
        let mut body = Writer::default();
        let mut stored = Vec::new();
        let mut before = 0;
        for at in 0..self.sets.len() {
            stored.push(self.set(lot, &mut body, at, before, has_lows));
            before += self.sets[at].len();
        }
        let mut pieces = Vec::new();
        let halves = 1 + usize::from(self.has_halves);
        for half in 0..halves {
            for piece in 0..self.pieces {
                for (halves, set) in stored.iter().zip(&self.sets) {
                    let own = &halves[half];
                    let mut bytes = self.piece(lot, own, set.len(), (half, piece == 0));
                    let has_sum = sums > 2 || half == 0 && sums > 1;
                    // (What it is does not matter: nobody looks at it.)
                    let lows = own.lows + if own.lows > 0 && has_sum { 2 } else { 0 };
                    let from = bytes.bytes.len();
                    for _ in 0..lows {
                        bytes.put(lot.up_to(255), 8);
                    }
                    assert_eq!(bytes.bytes.len(), from + lows);
                    pieces.push(bytes.bytes);
                }
            }
        }
        let table = body.bytes.len();
        for own in &pieces {
            body.put(small(own.len() - 1), 20);
        }
        body.align(1);
        let own = sum(&body.bytes[table..]);
        body.put(own.into(), 16);
        body.bytes.extend(pieces.concat());
        to.align(1);
        let all = small(to.bytes.len() + 2 + body.bytes.len() - 1);
        patch(&mut to, size_at, 24, all);
        seal(&mut to, 0, 4, (36, 8));
        to.bytes.extend(body.bytes);
        to.bytes
    }

    /// Writes how a set is stored.
    fn set(
        &self,
        lot: &mut Lot,
        to: &mut Writer,
        at: usize,
        before: usize,
        has_lows: bool,
    ) -> Vec<Half> {
        let speakers = &self.sets[at];
        let from = to.bytes.len();
        let count = speakers.len();
        to.put(0, 10);
        to.put(small(count - 1), 4);
        let whole = |own: &u32| !self.core.contains(own);
        for own in speakers.iter().rev() {
            to.flag(whole(own));
        }
        to.put(self.room - 1 - if self.room > 16 { 3 } else { 0 }, 5);
        to.put(self.room - 1, 5);
        to.put(self.rate, 4);
        to.put(0, 4);
        to.flag(at == 0);
        let is_told = lot.one_of(2);
        let is_mixed = is_told && lot.one_of(2);
        to.flag(is_told);
        if is_told {
            to.flag(is_mixed);
        }
        let mut rows = before;
        if is_told && at == 0 {
            let kind = lot.up_to(6);
            rows = [1, 2, 2, 3, 3, 4, 4][long(kind)];
            to.put(kind, 3);
        }
        to.flag(true);
        for _ in 0..if is_told { rows } else { 0 } {
            if at > 0 {
                to.put(lot.up_to(1), 1);
                // (Nearly as loud as they were.)
                to.put(180 + lot.up_to(61), 8);
            }
            for _ in 0..count {
                to.put(lot.up_to(1), 1);
                to.put(if lot.one_of(4) { 0 } else { lot.up_to(241) }, 8);
            }
        }
        to.flag(true);
        to.put(speakers.iter().fold(0, |all, own| all | 1 << own), 32);
        if self.has_halves {
            to.flag(false);
        }
        let halves = 1 + usize::from(self.has_halves);
        let all = (0..halves)
            .map(|half| self.half(lot, to, count, (half == 0, is_mixed, has_lows)))
            .collect();
        seal(to, from, from, (from * 8, 10));
        all
    }

    fn half(
        &self,
        lot: &mut Lot,
        to: &mut Writer,
        count: usize,
        (is_lower, is_mixed, has_lows): (bool, bool, bool),
    ) -> Half {
        let is_paired = lot.one_of(2);
        to.flag(is_paired);
        if is_paired && count > 1 {
            let bits = (count - 1).bit_width();
            let mut order: Vec<usize> = (0..count).collect();
            for at in 0..count {
                let other = long(lot.up_to(small(count - 1)));
                order.swap(at, other);
            }
            order.iter().for_each(|own| to.put(small(*own), bits));
            for _ in 0..count / 2 {
                let is_there = lot.one_of(2);
                to.flag(is_there);
                to.put(lot.up_to(127), if is_there { 7 } else { 0 });
            }
        }
        let most = if self.piece > 4 { 15 } else { 1 };
        let orders: Vec<u32> =
            (0..count).map(|_| if lot.one_of(2) { lot.up_to(most) } else { 0 }).collect();
        orders.iter().for_each(|own| to.put(*own, 4));
        for _ in orders.iter().filter(|own| **own == 0) {
            to.put(lot.up_to(3), 2);
        }
        for own in &orders {
            for _ in 0..*own {
                // (Those that make all sounds louder and louder are few.)
                let most = if lot.one_of(20) { 200 } else { 12 };
                to.put(lot.up_to(most), 8);
            }
        }
        if !is_lower && is_mixed {
            to.flag(lot.one_of(2));
        }
        let samples = 1usize << self.piece;
        let mut half = Half { orders, lows: 0, low_bits: vec![0; count] };
        if if is_lower { has_lows } else { true } {
            if !is_lower {
                to.flag(true);
            }
            half.low_bits = (0..count).map(|_| lot.up_to(3)).collect();
            half.lows = (long(half.low_bits.iter().sum()) * samples).div_ceil(8);
            to.put(small(half.lows), 20);
            half.low_bits.iter().for_each(|own| to.put(*own, 4));
        }
        let has_lost = if is_lower { has_lows } else { lot.one_of(2) };
        if !is_lower {
            to.flag(has_lost);
        }
        for _ in 0..if has_lost { count } else { 0 } {
            to.put(lot.up_to(2), 4);
        }
        half
    }

    /// Writes a piece, but for its lowest bits.
    fn piece(
        &self,
        lot: &mut Lot,
        half: &Half,
        count: usize,
        (index, is_first): (usize, bool),
    ) -> Writer {
        // (As many as sizes have, if there is more than one set or half, or more than 16 bits.)
        let bits = if self.room > 16 || self.sets.len() > 1 || self.has_halves { 5 } else { 4 };
        let mut to = Writer::default();
        if !is_first {
            to.flag(false);
        }
        let is_one = lot.one_of(3);
        to.flag(is_one);
        let ways = if is_one { 1 } else { count };
        let mut rice = Vec::new();
        let mut large = Vec::new();
        for _ in 0..ways {
            rice.push(lot.one_of(2));
            to.flag(*rice.last().unwrap());
            large.push(0);
            if !is_one && *rice.last().unwrap() {
                let own = lot.one_of(3);
                to.flag(own);
                if own {
                    let own = 5 + lot.up_to(6);
                    to.put(own - 1, bits);
                    *large.last_mut().unwrap() = own;
                }
            }
        }
        let mut sizes = Vec::new();
        for rice in &rice {
            let mut size = |most: u32| {
                let own = lot.up_to(most);
                to.put(own, bits);
                if *rice || own == 0 { own } else { own + 1 }
            };
            let first = if is_first { size(12) } else { 0 };
            sizes.push([first, size(9)]);
        }
        let samples = 1usize << self.piece;
        for channel in 0..count {
            let way = if is_one { 0 } else { channel };
            let first = match (is_first, is_one) {
                (false, _) => 0,
                (_, true) => *half.orders.iter().max().unwrap(),
                _ => half.orders[channel],
            };
            let first = long(first);
            (0..first).for_each(|_| number(lot, &mut to, rice[way], sizes[way][0]));
            let mut places = Vec::new();
            if large[way] > 0 {
                let own = lot.up_to(3).min(small(samples) / 2);
                to.put(own, self.piece);
                for _ in 0..own {
                    places.push(long(lot.up_to(small(samples - first - 1))));
                    to.put(small(*places.last().unwrap()), self.piece);
                }
            }
            for at in 0..samples - first {
                if places.contains(&at) {
                    to.put(lot.up_to((1 << large[way]) - 1), large[way]);
                } else {
                    number(lot, &mut to, rice[way], sizes[way][1]);
                }
            }
        }
        if index == 1 && is_first {
            to.put(9, 5);
            for _ in 0..7 * count {
                to.put(lot.up_to(1023), 10);
            }
        }
        to.align(1);
        to
    }
}

/// Writes any number of a size.
fn number(lot: &mut Lot, to: &mut Writer, is_rice: bool, size: u32) {
    if is_rice {
        let zeros = if lot.one_of(300) { lot.up_to(70) } else { lot.up_to(3) };
        for _ in 0..zeros {
            to.put(0, 1);
        }
        to.put(1, 1);
    }
    to.put(lot.up_to((1 << size) - 1), size);
}
