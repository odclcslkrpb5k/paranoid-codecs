//! Writes streams of WMA Lossless in which all that is free is drawn by lot.
#![expect(
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::indexing_slicing,
    reason = "a test: made sound, where a failure is a test failure"
)]

use crate::made::{Lot, Stream};
use crate::packed::{Bits, Plan, packed};

/// What nobody has published, and streams can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unknown {
    None,
    /// Numbers told in another way than by ones and a rest.
    Numbers,
    /// A further filter.
    Filter,
    /// Nothing but samples as they are: that is known, and there are files of it.
    Plain,
}

struct Writer<'a> {
    plan: &'a Plan,
    /// What this frame has.
    unknown: Unknown,
    lot: &'a mut Lot,
    bits: Bits,
    /// How large numbers are at present: for each channel, times a power of two.
    averages: Vec<u32>,
    scale: usize,
    is_halved: bool,
}

/// Bits that are wanted for as many numbers as this.
fn above(count: usize) -> usize {
    usize::try_from(count.next_power_of_two().ilog2()).unwrap()
}

impl Writer<'_> {
    fn under(&mut self, count: usize) -> usize {
        usize::try_from(self.lot.next()).unwrap() % count
    }

    /// A bit that is set once in so many times.
    fn once_in(&mut self, count: usize) -> bool {
        let own = self.under(count) == 0;
        self.bits.0.push(own);
        own
    }

    fn any(&mut self, count: usize) -> usize {
        let own = usize::try_from(self.lot.next()).unwrap() & ((1 << count) - 1);
        self.bits.put(own, count);
        own
    }

    fn deep(&self) -> usize {
        self.plan.deep.into()
    }

    /// Writes how a frame is divided, and says it.
    fn parts(&mut self) -> Vec<usize> {
        let (long, all) = (self.plan.long, 1usize << (self.plan.flags >> 3 & 7));
        let least = long / all;
        let is_same = self.once_in(2);
        let mut parts = Vec::new();
        let mut at = 0;
        while at < long {
            let is_last = at == long - least;
            if !is_same && all > 1 && !is_last && self.plan.channels > 1 {
                // (All channels have each block.)
                for _ in 0..self.plan.channels {
                    self.bits.put(1, 1);
                }
            }
            let own = if is_last { 1 } else { 1 + self.under((long - at) / least) };
            if !is_last {
                self.bits.put(own - 1, above(all));
            }
            parts.push(own * least);
            at += own * least;
        }
        parts
    }

    fn frame(&mut self, is_anew: bool, is_last: bool) {
        let is_all_plain = self.unknown == Unknown::Plain;
        let parts = self.parts();
        if self.plan.flags & 0x80 != 0 {
            self.any(8);
        }
        // (`FFmpeg` doesn't cut the beginning.)
        self.bits.0.push(is_last);
        if is_last {
            self.bits.put(0b01, 2);
            let own = 1 + self.under(self.plan.long / 2);
            self.bits.put(own, above(self.plan.long) + 1);
        }
        for (at, count) in parts.into_iter().enumerate() {
            let is_anew = !is_all_plain && ((is_anew && at == 0) || self.under(8) == 0);
            self.block(count, is_anew);
        }
    }

    fn block(&mut self, count: usize, is_anew: bool) {
        self.bits.0.push(is_anew);
        if is_anew {
            self.begin();
        }
        // (Where they fit in half a packet.)
        let is_plain = count * self.plan.channels * self.deep() < self.plan.align * 4
            && self.under(9) == 0
            || self.unknown == Unknown::Plain;
        self.bits.0.push(is_plain);
        let mut coded = Vec::new();
        if !is_plain {
            for _ in 0..self.plan.channels {
                coded.push(!self.once_in(9));
                let last = self.bits.0.len() - 1;
                self.bits.0[last] ^= true;
            }
            if self.plan.flags & 0x100 != 0 {
                self.bits.put(usize::from(self.unknown == Unknown::Filter), 1);
            }
        }
        let mut zeros = 0;
        if self.once_in(5) {
            zeros = self.under(self.deep());
            self.bits.put(zeros, 5);
        }
        if is_plain {
            for _ in 0..count * self.plan.channels {
                self.any(self.deep() - zeros);
            }
            return;
        }
        for (channel, is_coded) in coded.into_iter().enumerate() {
            if is_coded {
                self.channel(channel, count, is_anew);
            }
        }
    }

    /// Writes how long the filters are, and what they are to know already.
    fn begin(&mut self) {
        let channels = self.plan.channels;
        self.averages.fill(0);
        self.bits.put(usize::from(self.unknown == Unknown::Numbers), 1);
        let has_fixed = self.once_in(3);
        self.is_halved = self.once_in(2);
        let has_join = self.once_in(3);
        if has_fixed {
            let order = 1 + self.any(4);
            let scale = self.any(4);
            for _ in 0..order {
                self.any(scale);
            }
        }
        if has_join {
            let order = 2 * (1 + self.any(4));
            let scale = self.any(4);
            if self.once_in(2) {
                let width = 2 + self.width(scale);
                for _ in 0..order * channels * channels + channels * (channels - 1) / 2 {
                    self.any(width);
                }
            }
        }
        let is_told = self.once_in(2);
        for _ in 0..channels {
            let count = 1 + self.any(3);
            let orders: Vec<usize> = (0..count).map(|_| 1 + self.under(32)).collect();
            for own in &orders {
                self.bits.put(own - 1, 7);
            }
            let scales: Vec<usize> = orders.iter().map(|_| self.any(4)).collect();
            if is_told {
                for (order, scale) in orders.iter().zip(scales) {
                    let count = 1 + self.under(order * 8);
                    self.bits.put(count - 1, above(order * 8));
                    let width = 2 + self.width(scale);
                    for _ in 0..count {
                        self.any(width);
                    }
                }
            }
        }
        self.scale = self.any(3);
        // (Mostly no larger than told.)
        if self.under(3) == 0 {
            self.any(8);
        } else {
            self.bits.put(0, 8);
        }
    }

    /// Writes how many bits a coefficient has, but for two.
    fn width(&mut self, scale: usize) -> usize {
        let own = self.under(scale + 1);
        self.bits.put(own, above(scale + 1));
        own
    }

    /// Writes what was not foreseen in a channel.
    fn channel(&mut self, channel: usize, count: usize, is_anew: bool) {
        if self.once_in(6) {
            self.any(usize::try_from(count.ilog2()).unwrap());
        }
        let deep = self.deep();
        let mut left = count;
        if is_anew {
            let own = self.under(1 << (self.lot.0 % 9));
            self.bits.put(own, deep);
            self.averages[channel] = u32::try_from(own << (self.scale + 1)).unwrap();
            self.any(deep);
            if self.is_halved {
                self.any(1);
            }
            left -= 1;
        }
        for _ in 0..left {
            let average = self.averages[channel];
            let mean = usize::try_from((average + (1 << self.scale)) >> (self.scale + 1)).unwrap();
            let width = if mean <= 1 { 0 } else { above(mean) };
            // (As large as the last ones, about; and seldom far larger, but not when they are large already.)
            let mut own = self.under(if mean > 600 { mean } else { 2 * mean + 2 });
            let mut ones = own >> width;
            if mean < 100 && self.under(2000) == 0 {
                ones = 32 + self.under(100);
                own = ones << width;
            }
            self.bits.0.extend((0..ones.min(32)).map(|_| true));
            self.bits.put(0, 1);
            if ones >= 32 {
                let long = 7 + self.under(4);
                self.bits.put(long - 1, 5);
                self.bits.put(ones - 32, long);
            }
            own &= (1 << width) - 1;
            self.bits.put(own, width);
            let own = u32::try_from((ones << width) + own).unwrap();
            self.averages[channel] = own + average - (average >> self.scale);
        }
    }
}

/// A stream by lot. Decoding can begin with the first frame, and with one of some.
pub(crate) fn drawn(lot: &mut Lot, plan: &Plan) -> Stream {
    drawn_with(lot, plan, Unknown::None)
}

/// The same with something that nobody knows in some frames, but not in the first ones.
pub(crate) fn drawn_with(lot: &mut Lot, plan: &Plan, unknown: Unknown) -> Stream {
    let mut frames = Vec::new();
    let (mut averages, mut scale, mut is_halved) = (vec![0; plan.channels], 0, false);
    for number in 0..plan.frames {
        let is_anew = number % 5 == 0;
        let mut writer = Writer {
            plan,
            unknown: if number >= 60 || unknown == Unknown::Plain {
                unknown
            } else {
                Unknown::None
            },
            lot,
            bits: Bits::default(),
            averages,
            scale,
            is_halved,
        };
        writer.frame(is_anew, plan.has_cuts && number + 1 == plan.frames);
        if plan.flags & 0x40 != 0 {
            // (Something that nobody knows.)
            writer.any(1);
        }
        (averages, scale, is_halved) = (writer.averages, writer.scale, writer.is_halved);
        frames.push((is_anew, writer.bits));
    }
    packed(paranoid_wma::LOSSLESS, plan, frames)
}
