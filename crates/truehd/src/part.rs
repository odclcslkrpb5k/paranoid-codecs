//! A substream: what it says of its channels, and what they are before they are put together.

use crate::bits::Bits;
use crate::head::{CHANNELS, Head, SAMPLES};
use crate::sums;

/// What a substream begins anew with, and the bit after it, which says what kind of noise it has.
const ANEW: u32 = 0x31EA >> 1;
/// Channels that are put together at the most, if noise of two channels is with them: they have the places after these.
const WITH_NOISE: usize = 6;
/// Steps in which channels are put together, at the most.
pub(crate) const STEPS: usize = 8;
/// Samples before one that are weighed to foretell it, and errors of those before it.
const PAST: usize = 8;
const ERRORS: usize = 4;
/// Samples of a block, unless it is said.
const BLOCK: usize = 8;
/// Bits of a sample as it is stored, unless it is said.
const PLAIN: u32 = 24;
/// The bit that a weight of 1 has.
const POINT: u32 = 14;
/// What the end of a stream is marked with.
const END: u32 = 0xD234;
/// By how much what is xor-ed out of all bytes is another number.
const ODD: u8 = 0xA9;
/// Kinds of codes: 7 numbers below the one that is most common, which has another place in each, and some above it.
const KINDS: usize = 3;

/// The numbers of all channels at each time.
pub(crate) type Room = [[i32; CHANNELS]; SAMPLES];

/// How a channel is foretold: how many numbers are weighed, and by how much each.
#[derive(Clone, Copy, Debug)]
struct Weights<const N: usize> {
    count: usize,
    by: [i32; N],
    /// The last of them, the newest first.
    past: [i32; N],
    /// By how many bits the sum is made less.
    less: u32,
}

impl<const N: usize> Weights<N> {
    const NEW: Self = Self { count: 0, by: [0; N], past: [0; N], less: 0 };

    fn sum(&self) -> i64 {
        let all = self.by.iter().zip(&self.past).take(self.count);
        all.fold(0, |sum, (by, own)| sum.wrapping_add(i64::from(*by).wrapping_mul(i64::from(*own))))
    }

    fn add(&mut self, own: i32) {
        self.past.rotate_right(1);
        self.past[0] = own;
    }

    /// Reads it. Only errors can be told what came before.
    fn read(&mut self, bits: &mut Bits<'_>, is_errors: bool) -> Option<()> {
        self.count = Some(bits.count(4)).filter(|own| *own <= N)?;
        if self.count == 0 {
            return Some(());
        }
        self.less = bits.read(4);
        let long = bits.read(5);
        let more = bits.read(3);
        if long == 0 || long.wrapping_add(more) > 16 {
            return None;
        }
        for to in self.by.iter_mut().take(self.count) {
            *to = bits.signed(long).wrapping_shl(more);
        }
        if bits.flag() {
            if !is_errors {
                return None;
            }
            let long = bits.read(4);
            let more = bits.read(4);
            for to in self.past.iter_mut().take(self.count) {
                *to = bits.signed(long).wrapping_shl(more);
            }
        }
        Some(())
    }
}

/// How a channel is stored.
#[derive(Clone, Copy, Debug)]
struct Channel {
    past: Weights<PAST>,
    errors: Weights<ERRORS>,
    /// What is added to all numbers.
    middle: i32,
    /// Its kind of codes, from 1 on, and how many bits a number has that is not one, or after one.
    kind: usize,
    long: u32,
    /// How many of its lowest bits are 0.
    zeros: u32,
}

impl Channel {
    const NEW: Self = Self {
        past: Weights::NEW,
        errors: Weights::NEW,
        middle: 0,
        kind: 0,
        long: PLAIN,
        zeros: 0,
    };

    /// It is stored as it is. (What came before stays: it can be weighed again.)
    fn begin(&mut self) {
        (self.past.count, self.errors.count) = (0, 0);
        (self.middle, self.kind, self.long, self.zeros) = (0, 0, PLAIN, 0);
    }

    /// Reads how it is stored.
    fn read(&mut self, bits: &mut Bits<'_>, said: u32) -> Option<()> {
        if said & 8 != 0 && bits.flag() {
            self.past.read(bits, false)?;
        }
        if said & 4 != 0 && bits.flag() {
            self.errors.read(bits, true)?;
        }
        let has_both = self.past.count > 0 && self.errors.count > 0;
        if self.past.count.saturating_add(self.errors.count) > PAST
            || has_both && self.past.less != self.errors.less
        {
            return None;
        }
        if said & 2 != 0 && bits.flag() {
            self.middle = bits.signed(15);
        }
        self.kind = bits.count(2);
        self.long = bits.read(5);
        (self.kind == 0 || self.long <= PLAIN).then_some(())
    }

    /// What is added to each number, for how many bits it has that are not a code.
    fn shift(&self, plain: u32) -> i32 {
        let one = |bits: u32| 1i32.checked_shl(bits).unwrap_or(0);
        match u32::try_from(self.kind).unwrap_or(0) {
            // (The middle of what so many bits can be.)
            0 => self.middle.wrapping_sub(plain.checked_sub(1).map_or(0, one)),
            kind => {
                let half = plain.wrapping_add(2).checked_sub(kind).map_or(0, one);
                self.middle.wrapping_sub(one(plain).wrapping_mul(7)).wrapping_sub(half)
            }
        }
    }

    /// Makes samples of what was stored of them.
    fn foretell(&mut self, all: &mut [[i32; CHANNELS]], channel: usize) {
        let mask = (-1i32).wrapping_shl(self.zeros);
        let less = if self.past.count > 0 { self.past.less } else { self.errors.less };
        for own in all.iter_mut().filter_map(|own| own.get_mut(channel)) {
            let known = self.past.sum().wrapping_add(self.errors.sum()).wrapping_shr(less);
            // (Only the lowest 32 bits matter.)
            let known = low(known);
            *own = known.wrapping_add(*own) & mask;
            self.past.add(*own);
            self.errors.add(own.wrapping_sub(known));
        }
    }
}

/// The lowest 32 bits of a number.
pub(crate) fn low(own: i64) -> i32 {
    let [a, b, c, d, ..] = own.to_le_bytes();
    i32::from_le_bytes([a, b, c, d])
}

/// Reads a code: how far above the lowest number it is, which is 7 below the most common one of its kind.
#[inline]
fn code(bits: &mut Bits<'_>, kind: usize) -> Option<i32> {
    // How many bits those in the middle have after the first, which is 1.
    let long = u32::try_from(KINDS.checked_sub(kind)?).ok()?;
    let next = bits.next();
    if next.leading_zeros() == 0 {
        let own = bits.read(long.wrapping_add(1)) & 1u32.wrapping_shl(long).wrapping_sub(1);
        return Some(own.cast_signed().wrapping_add(7));
    }
    // "01" and then 0s are above them, and "00" and then 0s below: each 0 is one further.
    let is_above = next.wrapping_shl(1).leading_zeros() == 0;
    let zeros = next.wrapping_shl(2).leading_zeros();
    if zeros > 6 {
        return None;
    }
    bits.skip(usize::try_from(zeros.wrapping_add(3)).ok()?);
    let zeros = zeros.cast_signed();
    let first = 7i32.wrapping_add(1i32.wrapping_shl(long));
    Some(if is_above { first.wrapping_add(zeros) } else { 6i32.wrapping_sub(zeros) })
}

/// A step in which channels are put together: one of them becomes the sum of all, each times its weight.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Step {
    pub(crate) to: usize,
    pub(crate) by: [i32; CHANNELS],
    /// The lowest bit of each sample is stored.
    pub(crate) has_bits: bool,
    /// By how many bits noise is made more, or 0 if there is none.
    pub(crate) noise: u32,
}

/// Whether a substream can be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Unknown,
    /// It began anew, and nothing after that was other than it was.
    Known,
    /// The stream ends here.
    Ended,
}

/// What is known of a substream.
#[derive(Clone, Debug)]
pub(crate) struct Part {
    pub(crate) state: State,
    /// Channels that it has: the first, and the last.
    pub(crate) first: usize,
    pub(crate) last: usize,
    /// How many channels are put together, and to which of those that are played each belongs.
    pub(crate) count: usize,
    pub(crate) order: [usize; CHANNELS],
    /// Noise is a table's, and not of two channels of its own.
    pub(crate) has_table: bool,
    /// By how many bits noise of its own channels is made more; and what the next noise is made of.
    pub(crate) noise: u32,
    pub(crate) seed: u32,
    has_sizes: bool,
    /// Which things a block can say.
    said: u32,
    block: usize,
    /// How many bits are added below each channel.
    pub(crate) more: [u32; CHANNELS],
    channels: [Channel; CHANNELS],
    pub(crate) steps: [Step; STEPS],
    pub(crate) used: usize,
    /// The lowest bits for each step, at each time: a bit for each step.
    pub(crate) bits: [u8; SAMPLES],
    /// Samples of this access unit.
    pub(crate) samples: usize,
    /// The sum over all samples since it began anew, and what it is to be, if that was told now.
    pub(crate) sum: Option<u32>,
    pub(crate) told: Option<u32>,
}

impl Part {
    pub(crate) const NEW: Self = Self {
        state: State::Unknown,
        first: 0,
        last: 0,
        count: 0,
        order: [0; CHANNELS],
        has_table: false,
        noise: 0,
        seed: 0,
        has_sizes: false,
        said: 0,
        block: BLOCK,
        more: [0; CHANNELS],
        channels: [Channel::NEW; CHANNELS],
        steps: [Step { to: 0, by: [0; CHANNELS], has_bits: false, noise: 0 }; STEPS],
        used: 0,
        bits: [0; SAMPLES],
        samples: 0,
        sum: None,
        told: None,
    };

    pub(crate) fn zeros(&self, channel: usize) -> u32 {
        self.channels.get(channel).map_or(0, |own| own.zeros)
    }

    /// Reads what a substream has for an access unit. `None` if it is not what it was.
    pub(crate) fn read(
        &mut self,
        data: &[u8],
        has_sum: bool,
        head: &Head,
        room: &mut Room,
    ) -> Option<()> {
        (self.samples, self.told) = (0, None);
        let mut data = data;
        if has_sum {
            let (own, [odd, sum]) = data.split_last_chunk::<2>()?;
            if sums::odd(own) ^ odd != ODD || sums::bytes(own) != u32::from(*sum) {
                return None;
            }
            data = own;
        }
        let mut bits = Bits::new(data);
        loop {
            if bits.flag() {
                if bits.flag() {
                    self.begin(&mut bits, head)?;
                }
                if self.state != State::Known {
                    return None;
                }
                self.settings(&mut bits, head)?;
            }
            if self.state != State::Known {
                return None;
            }
            self.block(&mut bits, head, room)?;
            if bits.is_over() {
                return None;
            }
            if bits.flag() {
                break;
            }
        }
        bits.at = bits.at.checked_add(15)? & !15;
        let left = data.len().checked_mul(8)?.checked_sub(bits.at)?;
        if left >= 32 {
            if bits.read(16) != END {
                return None;
            }
            let own = bits.count(16);
            if head.is_old {
                Some(own).filter(|own| u32::try_from(*own) == Ok(END))?;
            } else if own & 0x2000 != 0 {
                self.samples = self.samples.saturating_sub(own & 0x1FFF);
            }
            self.state = State::Ended;
        }
        (bits.at == data.len().checked_mul(8)?).then_some(())
    }

    /// Which channels a substream has that begins anew with these bytes: the first, and the last.
    pub(crate) fn span(data: &[u8]) -> Option<(usize, usize)> {
        let mut bits = Bits::new(data);
        let is_new = bits.read(15) == ANEW | 3 << 13;
        bits.skip(17);
        is_new.then_some((bits.count(4), bits.count(4)))
    }

    /// Begins anew.
    fn begin(&mut self, bits: &mut Bits<'_>, head: &Head) -> Option<()> {
        self.state = State::Unknown;
        let from = bits.at;
        if bits.read(13) != ANEW {
            return None;
        }
        self.has_table = bits.flag();
        // When it is to be heard.
        bits.skip(16);
        self.first = bits.count(4);
        self.last = bits.count(4);
        self.count = bits.count(4).checked_add(1)?;
        let most = if self.has_table { CHANNELS } else { WITH_NOISE };
        // (It can have none of its own: the first is after the last then.)
        if self.count > most || self.last >= CHANNELS || self.first > self.last.checked_add(1)? {
            return None;
        }
        if head.is_old && self.has_table {
            return None;
        }
        self.noise = bits.read(4);
        self.seed = bits.read(23);
        bits.skip(19);
        self.has_sizes = bits.flag();
        self.told = Some(bits.read(8));
        bits.skip(16);
        for to in self.order.iter_mut().take(self.count) {
            *to = bits.count(6);
        }
        if sums::anew(bits.data, from, bits.at) != bits.read(8) || bits.is_over() {
            return None;
        }
        self.said = 0xFF;
        self.block = BLOCK;
        self.used = 0;
        self.more = [0; CHANNELS];
        self.channels.iter_mut().for_each(Channel::begin);
        self.state = State::Known;
        Some(())
    }

    /// Reads what a block says of itself and of those after it.
    fn settings(&mut self, bits: &mut Bits<'_>, head: &Head) -> Option<()> {
        if self.said & 1 != 0 && bits.flag() {
            self.said = bits.read(8);
        }
        if self.said & 0x80 != 0 && bits.flag() {
            self.block = Some(bits.count(9)).filter(|own| (BLOCK..=head.samples).contains(own))?;
        }
        if self.said & 0x40 != 0 && bits.flag() {
            self.steps(bits)?;
        }
        if self.said & 0x20 != 0 && bits.flag() {
            for to in self.more.iter_mut().take(self.count) {
                // (It is a number that can be less than 0; no stream is known that has one.)
                *to = Some(bits.read(4)).filter(|own| *own < 8)?;
            }
        }
        let last = self.last.checked_add(1)?;
        if self.said & 0x10 != 0 && bits.flag() {
            for own in self.channels.iter_mut().take(last) {
                own.zeros = bits.read(4);
            }
        }
        for own in self.channels.iter_mut().take(last).skip(self.first) {
            if bits.flag() {
                own.read(bits, self.said)?;
            }
            if own.kind > 0 && own.long < own.zeros {
                return None;
            }
        }
        (!bits.is_over()).then_some(())
    }

    /// Reads how channels are put together.
    fn steps(&mut self, bits: &mut Bits<'_>) -> Option<()> {
        self.used = 0;
        let used = Some(bits.count(4)).filter(|own| *own <= STEPS)?;
        let noise = if self.has_table { 0 } else { 2 };
        let count = self.count.checked_add(noise)?;
        for step in self.steps.iter_mut().take(used) {
            step.to = Some(bits.count(4)).filter(|own| *own < self.count)?;
            let point = Some(bits.read(4)).filter(|own| *own <= POINT)?;
            step.has_bits = bits.flag();
            step.by = [0; CHANNELS];
            for to in step.by.iter_mut().take(count) {
                if bits.flag() {
                    *to =
                        bits.signed(point.wrapping_add(2)).wrapping_shl(POINT.wrapping_sub(point));
                }
            }
            step.noise = if self.has_table { bits.read(4) } else { 0 };
        }
        self.used = used;
        Some(())
    }

    /// Reads the numbers of a block, and makes samples of them.
    fn block(&mut self, bits: &mut Bits<'_>, head: &Head, room: &mut Room) -> Option<()> {
        let end = self.samples.checked_add(self.block).filter(|own| *own <= head.samples)?;
        if self.has_sizes {
            bits.skip(16);
        }
        let last = self.last.checked_add(1)?;
        let channels = self.channels.get_mut(self.first..last)?;
        let mut ways = [(0, 0, 0, 0); CHANNELS];
        for (to, own) in ways.iter_mut().zip(&*channels) {
            let plain = own.long.saturating_sub(own.zeros);
            *to = (own.kind, plain, own.shift(plain), own.zeros);
        }
        let ways = ways.get(..channels.len())?;
        let rows = room.get_mut(self.samples..end)?;
        for (row, lowest) in rows.iter_mut().zip(self.bits.get_mut(self.samples..end)?) {
            *lowest = 0;
            let mut one = 1u8;
            for step in self.steps.iter().take(self.used) {
                if step.has_bits && bits.flag() {
                    *lowest |= one;
                }
                one = one.wrapping_shl(1);
            }
            for (to, (kind, plain, shift, zeros)) in row.iter_mut().skip(self.first).zip(ways) {
                let mut own = if *kind > 0 { code(bits, *kind)? } else { 0 };
                if *plain > 0 {
                    own = own.wrapping_shl(*plain) | bits.read(*plain).cast_signed();
                }
                *to = own.wrapping_add(*shift).wrapping_shl(*zeros);
            }
        }
        for (own, channel) in channels.iter_mut().zip(self.first..last) {
            own.foretell(rows, channel);
        }
        if self.has_sizes {
            bits.skip(8);
        }
        self.samples = end;
        Some(())
    }
}
