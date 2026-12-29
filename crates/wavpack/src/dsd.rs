//! How sound of one bit a sample is stored (`unpack_dsd.c`): eight at once, each time of all channels one after the other.

use crate::size;

/// The most tables there are: one for each way that the last five bits of the byte before can be.
const TABLES: usize = 32;
/// So many numbers there are for each table at the most, taken together.
const LONGEST: usize = 1280;

/// Tables of how often each byte comes after some others.
#[derive(Clone, Debug, Default)]
pub(crate) struct Tables {
    /// By the byte before: of how many numbers each byte has, and all bytes below it.
    counts: Vec<[(u32, u32); 256]>,
    /// Where the numbers of each table begin; and which byte a number is of.
    starts: [usize; TABLES],
    bytes: Vec<u8>,
}

/// A number that is told step by step: it is between two others, which come nearer.
struct Range<'a> {
    rest: &'a [u8],
    low: u32,
    high: u32,
    own: u32,
}

impl<'a> Range<'a> {
    fn new(own: &'a [u8]) -> Option<Self> {
        let (own, rest) = own.split_first_chunk::<4>()?;
        Some(Self { rest, low: 0, high: u32::MAX, own: u32::from_be_bytes(*own) })
    }

    /// Goes on by the bytes that are sure.
    #[inline]
    fn go(&mut self) -> Option<()> {
        while (self.low ^ self.high) & 0xFF00_0000 == 0 {
            let (own, rest) = self.rest.split_first()?;
            self.rest = rest;
            self.own = self.own.wrapping_shl(8) | u32::from(*own);
            self.high = self.high.wrapping_shl(8) | 0xFF;
            self.low = self.low.wrapping_shl(8);
        }
        Some(())
    }
}

/// Makes the bytes of a block, of one channel or two. `None` if they are not what they were.
pub(crate) fn read(own: &[u8], to: &mut [i32], is_one: bool, tables: &mut Tables) -> Option<()> {
    let ([_, way], own) = own.split_first_chunk::<2>()?;
    match way {
        0 if own.len() == to.len() => {
            to.iter_mut().zip(own).for_each(|(to, own)| *to = i32::from(*own));
            Some(())
        }
        1 => {
            let (own, mask) = tables.read(own)?;
            tables.make(own, to, is_one, mask)
        }
        3 => {
            let ([start, grows], mut own) = own.split_first_chunk::<2>()?;
            // (There is only one such.)
            if u32::from(*grows) != GROWS {
                return None;
            }
            let mut chances = chances((*start).into());
            let mut next = || {
                let (first, rest) = own.split_first_chunk::<7>()?;
                own = rest;
                Some(Guess::new(*first))
            };
            if is_one {
                let guesses = [next()?];
                make(Range::new(own)?, &mut chances, guesses, to.as_chunks_mut::<1>().0)
            } else {
                let guesses = [next()?, next()?];
                make(Range::new(own)?, &mut chances, guesses, to.as_chunks_mut::<2>().0)
            }
        }
        _ => None,
    }
}

impl Tables {
    /// What comes after them, and which bits of the byte before choose one.
    fn read<'a>(&mut self, own: &'a [u8]) -> Option<(&'a [u8], u8)> {
        let ([bits, most], mut own) = own.split_first_chunk::<2>()?;
        let count = 1usize.checked_shl((*bits).into()).filter(|own| *own <= TABLES)?;
        let all = count.checked_mul(256)?;
        self.counts.clear();
        self.counts.try_reserve_exact(count).ok()?;
        self.counts.resize(count, [(0, 0); 256]);
        self.bytes.clear();
        self.bytes.try_reserve_exact(count.checked_mul(LONGEST)?).ok()?;
        self.bytes.resize(count.checked_mul(LONGEST)?, 0);
        let mut to = self.counts.iter_mut().flatten().map(|own| &mut own.0);
        if *most == u8::MAX {
            let (first, rest) = own.split_at_checked(all)?;
            to.zip(first).for_each(|(to, own)| *to = u32::from(*own));
            own = rest;
        } else {
            // Those above the largest are so many zeros; and a zero ends it.
            let mut left = all;
            while left > 0 {
                let (first, rest) = own.split_first()?;
                own = rest;
                if *first == 0 {
                    return None;
                }
                let zeros = usize::from(first.saturating_sub(*most));
                if zeros > 0 {
                    left = left.saturating_sub(zeros);
                    to.by_ref().take(zeros).for_each(|to| *to = 0);
                } else {
                    left = left.saturating_sub(1);
                    *to.next()? = (*first).into();
                }
            }
            let (end, rest) = own.split_first()?;
            if *end != 0 {
                return None;
            }
            own = rest;
        }
        let mut bytes = self.bytes.as_mut_slice();
        let mut start = 0usize;
        for (counts, to) in self.counts.iter_mut().zip(&mut self.starts) {
            *to = start;
            let mut below = 0u32;
            for (own, byte) in counts.iter_mut().zip(0..=u8::MAX) {
                own.1 = below;
                below = below.wrapping_add(own.0);
                let (first, rest) = bytes.split_at_mut_checked(size(own.0))?;
                first.fill(byte);
                bytes = rest;
            }
            start = start.wrapping_add(size(below));
        }
        let mask = u8::try_from(count.wrapping_sub(1)).ok()?;
        Some((own, mask))
    }

    fn make(&self, own: &[u8], to: &mut [i32], is_one: bool, mask: u8) -> Option<()> {
        let mut range = Range::new(own)?;
        // (The last bytes: that of the channel that is next, and the other's.)
        let mut past = [0u8; 2];
        for to in to {
            let which = usize::from(past[0] & mask);
            let counts = self.counts.get(which)?;
            let (last, below) = counts[255];
            let all = below.wrapping_add(last);
            let mut by = range.high.wrapping_sub(range.low).checked_div(all)?;
            if by == 0 {
                let (own, rest) = range.rest.split_first_chunk::<4>()?;
                (range.rest, range.own) = (rest, u32::from_be_bytes(*own));
                (range.low, range.high) = (0, u32::MAX);
                by = u32::MAX.checked_div(all)?;
            }
            let number = range.own.wrapping_sub(range.low).checked_div(by)?;
            if number >= all {
                return None;
            }
            let at = self.starts.get(which)?.wrapping_add(size(number));
            let byte = *self.bytes.get(at)?;
            let (count, below) = *counts.get(usize::from(byte))?;
            range.low = range.low.wrapping_add(below.wrapping_mul(by));
            range.high = range.low.wrapping_add(count.wrapping_mul(by)).wrapping_sub(1);
            *to = byte.into();
            past = if is_one { [byte; 2] } else { [past[1], byte] };
            range.go()?;
        }
        Some(())
    }
}

/// How much faster than the last each chance falls, in 256ths (`RATE_S`).
const GROWS: u32 = 20;
/// Certain, and impossible, in 2^24ths: how a chance moves on, by a 256th of what is left to it.
const ALWAYS: i32 = 0x0100_00FE;
/// (See above.)
const NEVER: i32 = 0x0001_0000;

fn nearer(own: &mut i32, to: i32) {
    *own = own.wrapping_add(to.wrapping_sub(*own).wrapping_shr(8));
}

/// How likely a one is at first, by what is guessed (`init_ptable`).
fn chances(start: u32) -> [i32; 256] {
    let mut all = [0; 256];
    // (A half, and a bit.)
    let mut own = 0x80_8000;
    let mut rate = start.wrapping_mul(256);
    (0..start).for_each(|_| nearer(&mut own, NEVER));
    let (low, high) = all.split_at_mut(128);
    for (low, high) in low.iter_mut().zip(high.iter_mut().rev()) {
        (*low, *high) = (own, 0x0100_FFFFi32.wrapping_sub(own));
        if own > NEVER {
            rate = rate.wrapping_add(rate.wrapping_mul(GROWS).wrapping_add(128).wrapping_shr(8));
            // (After some thousands it stands still.)
            let times = rate.wrapping_add(64).wrapping_shr(7).min(1 << 13);
            (0..times).for_each(|_| nearer(&mut own, NEVER));
        }
    }
    all
}

/// One, as the filters have it: 2^20.
const ONE: i32 = 1 << 20;

/// What the next bit of a channel is guessed by: how it was of late, by filters that are slower and slower (`DSDfilters`).
#[derive(Clone, Copy)]
struct Guess {
    fast: i32,
    chain: [i32; 4],
    slope: i32,
    factor: i32,
}

impl Guess {
    fn new(own: [u8; 7]) -> Self {
        let [fast, first, second, third, fourth, low, high] = own;
        let filled = |own: u8| i32::from(own).wrapping_shl(12);
        let chain = [first, second, third, fourth].map(filled);
        let factor = i16::from_le_bytes([low, high]).into();
        Self { fast: filled(fast), chain, slope: 0, factor }
    }

    #[inline]
    fn guess(&self) -> i32 {
        let more = self.slope.wrapping_mul(self.factor).wrapping_shr(2);
        self.fast.wrapping_sub(self.chain[3]).wrapping_add(more)
    }

    #[inline]
    fn learn(&mut self, guess: i32, is_one: bool) {
        let own = if is_one { ONE } else { 0 };
        let sign = if is_one { -1 } else { 0 };
        // (Whether the slope helps: it is right on one side of it, and wrong on the other.)
        let up = guess.wrapping_add(self.slope.wrapping_mul(8));
        let down = up.wrapping_sub(self.slope.wrapping_mul(16));
        if up ^ down < 0 {
            self.factor = self.factor.wrapping_add(if up ^ sign < 0 { -1 } else { 1 });
        }
        let near = |from: i32, to: i32, by: u32| from.wrapping_sub(to).wrapping_shr(by);
        let [a, b, c, d] = &mut self.chain;
        self.fast = self.fast.wrapping_add(near(own, self.fast, 6));
        *a = a.wrapping_add(near(own, *a, 4));
        *b = b.wrapping_add(near(*a, *b, 4));
        *c = c.wrapping_add(near(*b, *c, 4));
        let step = near(*c, *d, 4);
        *d = d.wrapping_add(step);
        self.slope = self.slope.wrapping_add(near(step, self.slope, 3));
    }
}

fn make<const N: usize>(
    mut range: Range<'_>,
    chances: &mut [i32; 256],
    mut guesses: [Guess; N],
    to: &mut [[i32; N]],
) -> Option<()> {
    for to in to {
        *to = [0; N];
        for _ in 0..8 {
            for (to, guess) in to.iter_mut().zip(&mut guesses) {
                let own = guess.guess();
                let [_, middle, ..] = own.to_le_bytes();
                let chance = chances.get_mut(usize::from(middle))?;
                let part = chance.wrapping_shr(16).cast_unsigned();
                let split = range.high.wrapping_sub(range.low).wrapping_shr(8).wrapping_mul(part);
                let split = range.low.wrapping_add(split);
                let is_one = range.own <= split;
                if is_one {
                    range.high = split;
                } else {
                    range.low = split.wrapping_add(1);
                }
                nearer(chance, if is_one { ALWAYS } else { NEVER });
                range.go()?;
                guess.learn(own, is_one);
                *to = to.wrapping_shl(1) | i32::from(is_one);
            }
        }
        for guess in &mut guesses {
            let less = guess.factor.wrapping_add(512).wrapping_shr(10);
            guess.factor = guess.factor.wrapping_sub(less);
        }
    }
    Some(())
}
