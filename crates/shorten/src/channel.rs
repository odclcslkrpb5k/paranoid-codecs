//! One channel: its samples are told by how far they are from what those before them let expect.

use crate::Error;
use crate::bits::{Bits, Stop};
use crate::head::Head;

/// How a block's samples are told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Way {
    /// By how far they are from the mean of the last blocks.
    Mean,
    /// From the one before; from the line through the two before; and from the curve through the three before.
    One,
    Two,
    Three,
    /// From the sum of some before, each so many times as the block says.
    Sum,
    /// All are 0.
    Silent,
}

/// What is the same for a whole block.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Block {
    pub(crate) version: u8,
    pub(crate) long: usize,
    /// So many of the lowest bits of its samples were 0, and are not stored.
    pub(crate) up: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct Channel {
    /// Those before a block, and after them those of the block.
    samples: Vec<i32>,
    before: usize,
    /// The means of the last blocks, in a ring: where the oldest is; and the sum of all.
    means: Vec<i32>,
    oldest: usize,
    sum: i32,
    /// What the mean is where none are kept.
    middle: i32,
}

/// How many times each sample before is taken: no more than the samples before that are kept.
type Times = [i32; 64];

impl Channel {
    pub(crate) fn new(head: &Head) -> Result<Self, Error> {
        let mut own = Self {
            samples: Vec::new(),
            before: head.before,
            means: Vec::new(),
            oldest: 0,
            sum: 0,
            middle: head.middle,
        };
        let all = head.before.saturating_add(head.block);
        own.samples.try_reserve_exact(all).ok().ok_or(Error::OutOfMemory)?;
        own.samples.resize(all, 0);
        own.means.try_reserve_exact(head.means).ok().ok_or(Error::OutOfMemory)?;
        own.means.resize(head.means, head.middle);
        own.sum = own.means.iter().fold(0, |sum: i32, own| sum.wrapping_add(*own));
        Ok(own)
    }

    /// The mean of the last blocks.
    fn mean(&self, block: Block) -> i32 {
        let count = i32::try_from(self.means.len()).unwrap_or(0);
        let half = if block.version < 2 { 0 } else { count.wrapping_shr(1) };
        let Some(mean) = self.sum.wrapping_add(half).checked_div(count) else { return self.middle };
        if block.version < 2 { mean } else { mean.wrapping_shr(block.up.min(31)) }
    }

    /// Reads a block. Nothing of the channel has changed if it does not end well.
    pub(crate) fn read(&mut self, bits: &mut Bits<'_>, block: Block, way: Way) -> Result<(), Stop> {
        let mean = self.mean(block);
        let Some((before, own)) = self.samples.split_at_mut_checked(self.before) else {
            return Err(Stop::Wrong);
        };
        let own = own.get_mut(..block.long).ok_or(Stop::Wrong)?;
        let last = before.last_chunk::<3>().copied().unwrap_or_default();
        if way == Way::Silent {
            own.fill(0);
            return Ok(());
        }
        let low = bits.number(3)?;
        // (The first version counted one more.)
        let low = if block.version == 0 { low.checked_sub(1).ok_or(Stop::Wrong)? } else { low };
        if low > 30 {
            return Err(Stop::Wrong);
        }
        match way {
            Way::Mean | Way::Silent => {
                for own in own {
                    *own = bits.signed(low)?.wrapping_add(mean);
                }
            }
            Way::One => {
                let [_, _, mut a] = last;
                for own in own {
                    a = a.wrapping_add(bits.signed(low)?);
                    *own = a;
                }
            }
            Way::Two => {
                let [_, mut b, mut a] = last;
                for own in own {
                    let next = bits.signed(low)?.wrapping_add(a.wrapping_mul(2)).wrapping_sub(b);
                    (b, a) = (a, next);
                    *own = next;
                }
            }
            Way::Three => {
                let [mut c, mut b, mut a] = last;
                for own in own {
                    let line = a.wrapping_sub(b).wrapping_mul(3).wrapping_add(c);
                    let next = bits.signed(low)?.wrapping_add(line);
                    (c, b, a) = (b, a, next);
                    *own = next;
                }
            }
            Way::Sum => self.sums(bits, block, low, mean)?,
        }
        Ok(())
    }

    fn sums(&mut self, bits: &mut Bits<'_>, block: Block, low: u32, mean: i32) -> Result<(), Stop> {
        let count = usize::try_from(bits.number(2)?).map_err(|_too_much| Stop::Wrong)?;
        let mut times: Times = [0; 64];
        // (The nearest sample's comes first; here it is the last.)
        let times = times.get_mut(..count).filter(|_| count <= self.before).ok_or(Stop::Wrong)?;
        for own in times.iter_mut().rev() {
            *own = bits.signed(5)?;
        }
        // (With none before, it is the mean that is made smaller, as `FFmpeg` has it.)
        let first = match (count, block.version) {
            (0, _) => mean,
            (_, 0 | 1) => 0,
            // (A half more or less.)
            _ => 32,
        };
        // (Those before are taken by how far they are from the mean: that much less is the sum.)
        let all = times.iter().fold(0, |sum: i32, own| sum.wrapping_add(*own));
        let first = first.wrapping_sub(all.wrapping_mul(mean));
        let begin = self.before.saturating_sub(count);
        for at in begin..begin.saturating_add(block.long) {
            let Some(own) = self.samples.get_mut(at..=at.saturating_add(count)) else { break };
            let Some((to, before)) = own.split_last_mut() else { break };
            let all = before
                .iter()
                .zip(times.iter())
                .fold(first, |sum, (own, times)| sum.wrapping_add(own.wrapping_mul(*times)));
            let next = bits.signed(low)?.wrapping_add(all.wrapping_shr(5));
            *to = next.wrapping_add(mean);
        }
        Ok(())
    }

    /// Takes a block that was read for one that is over: the next goes on from it.
    pub(crate) fn go_on(&mut self, block: Block) {
        let long = i64::try_from(block.long).unwrap_or(i64::MAX);
        let half = if block.version < 2 { 0 } else { long.wrapping_shr(1) };
        let own = self.samples.iter().skip(self.before).take(block.long);
        let all = own.fold(half, |sum, own| sum.wrapping_add(i64::from(*own)));
        let mean = all.checked_div(long).unwrap_or(0);
        let up = if block.version < 2 { 0 } else { block.up };
        let [a, b, c, d, ..] = mean.checked_shl(up).unwrap_or(0).to_le_bytes();
        let mean = if up < 32 { i32::from_le_bytes([a, b, c, d]) } else { 0 };
        if let Some(oldest) = self.means.get_mut(self.oldest) {
            self.sum = self.sum.wrapping_sub(*oldest).wrapping_add(mean);
            *oldest = mean;
            self.oldest = self.oldest.wrapping_add(1);
            if self.oldest >= self.means.len() {
                self.oldest = 0;
            }
        }
    }

    /// The block's samples, `to` being all channels' from this one's first on. `most` is the loudest there can be.
    pub(crate) fn hand(&self, block: Block, channels: usize, to: &mut [i32], most: i32) {
        let own = self.samples.iter().skip(self.before).take(block.long);
        for (to, own) in to.iter_mut().step_by(channels.max(1)).zip(own) {
            let own = own.checked_shl(block.up).unwrap_or(0).wrapping_sub(self.middle);
            *to = own.clamp(!most, most);
        }
    }

    /// Those that are before the next block.
    pub(crate) fn keep(&mut self, block: Block) {
        for at in 0..self.before {
            let own = self.samples.get(at.wrapping_add(block.long)).copied().unwrap_or(0);
            if let Some(to) = self.samples.get_mut(at) {
                *to = own;
            }
        }
    }
}
