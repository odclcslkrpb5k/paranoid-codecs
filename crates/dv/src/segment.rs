//! Five macroblocks that share their room (SMPTE 314M, §5.4 to §5.6): what does not fit into a block's own part of it goes on in what others left
//! free, first within the macroblock and then within all five.

use crate::tables::{AREAS, CLASSES, CODE_BITS, CODES, PLACES, STEPS, WEIGHTS};
use paranoid_dct::fine;

/// Bytes of a video block of the stream, and where in it what belongs to a macroblock begins.
pub(crate) const BLOCK: usize = 80;
const HEAD: usize = 4;
/// Macroblocks that share their room.
pub(crate) const MACROBLOCKS: usize = 5;
/// Blocks of a macroblock, at the most.
pub(crate) const BLOCKS: usize = 6;
/// Bytes of a macroblock's blocks, without its first.
const OWN: usize = BLOCK - HEAD;
/// Bits of the first number of a block, with its kind and its class.
const FIRST_BITS: u32 = 12;
/// "The end of the block", of 4 bits.
const END: u64 = 0b0110;
/// So many noughts: 7 bits say that it is this, and 6 how many.
const LONG_RUN: u64 = 0b111_1110;
/// A number as it is: 7 bits say that it is this, 8 are the number and one its sign.
const LONG_LEVEL: u64 = 0b111_1111;
/// The largest a number can be before its weight is undone (§5.3.2: 9 bits and a sign).
const LARGEST: i32 = 511;
/// By how many bits [`WEIGHTS`] are too large: 10 of their own, and one less as a sample of 8 bits is half of what the transform takes for a value.
const WEIGHT_BITS: u32 = 9;
/// Bits of a sample.
const DEPTH: u32 = 8;

/// Bits that follow each other in one piece of the data, after some that were left from another.
#[derive(Clone, Copy, Debug)]
struct Bits<'a> {
    data: &'a [u8],
    /// The next that is not yet in `held`, and where it ends: in bits.
    at: usize,
    end: usize,
    /// The next bits, from the highest on, and how many.
    held: u64,
    count: u32,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8], at: usize, end: usize) -> Self {
        Self { data, at, end, held: 0, count: 0 }
    }

    /// Has 25 bits or more, if there are.
    fn fill(&mut self) {
        while self.count <= 56 && self.at < self.end {
            let skip = self.at & 7;
            let left = self.end.wrapping_sub(self.at).min(8usize.wrapping_sub(skip));
            let own = self.data.get(self.at.wrapping_shr(3)).copied().unwrap_or(0);
            let bits =
                u64::from(own).wrapping_shl(56).wrapping_shl(u32::try_from(skip).unwrap_or(0));
            let left_bits = u32::try_from(left).unwrap_or(0);
            // (Not what comes after the end.)
            let bits = bits & !u64::MAX.wrapping_shr(left_bits);
            self.held |= bits.wrapping_shr(self.count);
            self.count = self.count.wrapping_add(left_bits);
            self.at = self.at.wrapping_add(left);
        }
    }

    /// The next so many, from 1 to 32; noughts after the end.
    fn next(&self, count: u32) -> u64 {
        self.held.wrapping_shr(64u32.wrapping_sub(count))
    }

    /// Goes on by so many, if there are; fewer than 64.
    fn skip(&mut self, count: u32) -> bool {
        let is_there = count <= self.count;
        if is_there {
            self.held = self.held.wrapping_shl(count);
            self.count = self.count.wrapping_sub(count);
        }
        is_there
    }

    /// Where the next bit is in the data.
    fn place(&self) -> usize {
        self.at.saturating_sub(usize::try_from(self.count).unwrap_or(0))
    }
}

/// A number for the transform. (None that a file can have is larger.)
fn short(own: i32) -> i16 {
    i16::try_from(own).unwrap_or(0)
}

/// How a block's bits went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// It goes on elsewhere, after these bits that are not a whole code, and how many they are.
    Open(u64, u32),
    Ended,
    /// Its numbers are more than there is room for.
    Damaged,
}

/// One block of a macroblock.
#[derive(Clone, Copy, Debug)]
struct Block {
    numbers: [i16; 64],
    /// How many of them have been read.
    count: usize,
    /// Which line of the steps is its own; twice as much for class 3; its lines are of two fields.
    step: usize,
    is_double: bool,
    is_fields: bool,
    state: State,
}

impl Block {
    /// Before anything of it was read.
    const NONE: Self = Self {
        numbers: [0; 64],
        count: 0,
        step: 0,
        is_double: false,
        is_fields: false,
        state: State::Ended,
    };

    /// Its first number, and with it of which kind it is.
    fn begin(bits: &mut Bits<'_>, quantizer: usize) -> Self {
        bits.fill();
        let own = bits.next(FIRST_BITS);
        bits.skip(FIRST_BITS);
        let class = usize::try_from(own & 3).unwrap_or(0);
        let first = i32::try_from(own.wrapping_shr(3)).unwrap_or(0);
        let first = if first > 255 { first.wrapping_sub(512) } else { first };
        let mut block = Self::NONE;
        let [weights, _] = &WEIGHTS;
        let [weight, ..] = weights;
        block.numbers[0] = short(first.wrapping_mul(i32::from(*weight)).wrapping_shr(WEIGHT_BITS));
        block.count = 1;
        block.step = quantizer.saturating_add(CLASSES.get(class).copied().unwrap_or(0));
        block.is_double = class == 3;
        block.is_fields = own & 4 != 0;
        block.state = State::Open(0, 0);
        block
    }

    /// Reads on, until it ends or the bits do.
    fn go_on(&mut self, bits: &mut Bits<'_>) {
        let steps = STEPS.get(self.step).copied().unwrap_or_default();
        let kind = usize::from(self.is_fields);
        let (Some(places), Some(weights)) = (PLACES.get(kind), WEIGHTS.get(kind)) else { return };
        loop {
            bits.fill();
            if bits.next(4) == END && bits.count >= 4 {
                bits.skip(4);
                self.state = State::Ended;
                return;
            }
            let at = usize::try_from(bits.next(CODE_BITS)).unwrap_or(0);
            let code =
                CODES.get(at).copied().unwrap_or(crate::tables::Code { long: 0, run: 0, level: 0 });
            let (long, run, level) = if code.long > 0 {
                let sign = u32::from(code.level > 0);
                (
                    u32::from(code.long).wrapping_add(sign),
                    usize::from(code.run),
                    i32::from(code.level),
                )
            } else if bits.next(7) == LONG_RUN {
                (13, usize::try_from(bits.next(13) & 63).unwrap_or(0), 0)
            } else if bits.next(7) == LONG_LEVEL {
                (16, 0, i32::try_from(bits.next(16).wrapping_shr(1) & 255).unwrap_or(0))
            } else {
                // (Bits that begin no code are only there where they end within one.)
                (u32::MAX, 0, 0)
            };
            if long > bits.count {
                self.state = State::Open(bits.held, bits.count);
                bits.skip(bits.count);
                return;
            }
            let is_negative = level > 0 && bits.next(long) & 1 == 1;
            bits.skip(long);
            let to = self.count.saturating_add(run);
            let Some(place) = places.get(to).copied().map(usize::from) else {
                self.state = State::Damaged;
                return;
            };
            self.count = to.saturating_add(1);
            let area = AREAS
                .iter()
                .take_while(|end| to >= **end)
                .fold(0usize, |own, _| own.saturating_add(1));
            let step = steps.get(area).copied().unwrap_or(0);
            let size = level.wrapping_shl(u32::from(step).wrapping_add(u32::from(self.is_double)));
            let size =
                size.min(LARGEST).wrapping_mul(weights.get(place).copied().unwrap_or(0).into());
            // (To the nearest.)
            let size = size.wrapping_add(1 << (WEIGHT_BITS - 1)).wrapping_shr(WEIGHT_BITS);
            if let Some(number) = self.numbers.get_mut(place) {
                *number = short(if is_negative { size.wrapping_neg() } else { size });
            }
        }
    }

    fn samples(&self) -> [[u16; 8]; 8] {
        if self.is_fields {
            fine::fields(&self.numbers, DEPTH)
        } else if self.count > 1 {
            fine::samples(&self.numbers, DEPTH)
        } else {
            fine::flat(&self.numbers, DEPTH)
        }
    }
}

/// Bits gathered from where they were left free.
#[derive(Debug)]
struct Pool {
    data: [u8; OWN * MACROBLOCKS],
    end: usize,
}

impl Pool {
    fn new() -> Self {
        Self { data: [0; OWN * MACROBLOCKS], end: 0 }
    }

    /// Adds what is left of others.
    fn add(&mut self, mut own: Bits<'_>) {
        loop {
            own.fill();
            if own.count == 0 {
                return;
            }
            // As many as there is room for in this byte.
            let used = u32::try_from(self.end & 7).unwrap_or(0);
            let count = own.count.min(8u32.wrapping_sub(used));
            let bits = own.next(count).wrapping_shl(8u32.wrapping_sub(used).wrapping_sub(count));
            if let Some(to) = self.data.get_mut(self.end.wrapping_shr(3)) {
                *to |= u8::try_from(bits).unwrap_or(0);
            }
            own.skip(count);
            self.end = self.end.saturating_add(usize::try_from(count).unwrap_or(0));
        }
    }

    /// Lets those blocks read on that have not ended, one after the other: gives where the last of them stopped.
    fn feed<'b>(&self, blocks: impl Iterator<Item = &'b mut Block>) -> usize {
        let mut at = 0;
        for block in blocks {
            if at >= self.end {
                break;
            }
            if let State::Open(held, count) = block.state {
                let mut bits = Bits::new(&self.data, at, self.end);
                (bits.held, bits.count) = (held, count);
                block.go_on(&mut bits);
                at = bits.place();
            }
        }
        at
    }
}

/// How a macroblock's room is divided: where the part of each block begins, in bytes, and where the last ends. Those of no block are free for all.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Room {
    /// With whether a block begins there.
    pub(crate) parts: &'static [(usize, usize, bool)],
}

/// Of 4:1:1 and 4:2:0 (figure 30).
pub(crate) const SIX: Room = Room {
    parts: &[
        (0, 14, true),
        (14, 28, true),
        (28, 42, true),
        (42, 56, true),
        (56, 66, true),
        (66, 76, true),
    ],
};
/// Of 4:2:2 (figure 29): what is free there comes after two bytes that say "nothing" and "the end", as if they were a block. (Figure 31 has them
/// as free as well: decoders and what they read say otherwise.)
pub(crate) const FOUR: Room = Room {
    parts: &[
        (0, 14, true),
        (16, 28, false),
        (28, 42, true),
        (44, 56, false),
        (56, 66, true),
        (66, 76, true),
    ],
};

/// The samples of a macroblock's blocks, in their order.
pub(crate) type Samples = [[[u16; 8]; 8]; BLOCKS];

/// Decodes five macroblocks, each of a video block of the stream; gives each to `put` with its place among the five. False if any is damaged.
pub(crate) fn segment(
    data: &[[u8; BLOCK]; MACROBLOCKS],
    room: Room,
    mut put: impl FnMut(usize, &Samples),
) -> bool {
    let mut is_whole = true;
    let mut blocks = [[Block::NONE; BLOCKS]; MACROBLOCKS];
    let mut shared = Pool::new();
    for (own, blocks) in data.iter().zip(&mut blocks) {
        let [_, _, _, head, room_of @ ..] = own;
        // (The status 7 and 15 say that there was an error: §5.5, table 26.)
        is_whole &= !matches!(head.wrapping_shr(4), 7 | 15);
        let quantizer = usize::from(head & 15);
        let mut left = Pool::new();
        let mut to = blocks.iter_mut();
        for &(start, end, is_block) in room.parts {
            let mut bits = Bits::new(room_of, start.wrapping_mul(8), end.wrapping_mul(8));
            if is_block {
                let Some(block) = to.next() else { break };
                *block = Block::begin(&mut bits, quantizer);
                block.go_on(&mut bits);
                if block.state == State::Damaged {
                    // (What it left is nobody's.)
                    continue;
                }
            }
            left.add(bits);
        }
        let at = left.feed(blocks.iter_mut());
        shared.add(Bits::new(&left.data, at, left.end));
    }
    shared.feed(blocks.as_flattened_mut().iter_mut());
    for (blocks, number) in blocks.iter().zip(0..MACROBLOCKS) {
        // (That a block has not ended is no damage: §5.6 lets what does not fit be left out.)
        is_whole &= blocks.iter().all(|own| own.state != State::Damaged);
        put(number, &blocks.map(|own| own.samples()));
    }
    is_whole
}
