//! Puts sound without loss together (8.4 to 8.6): what each sample is more than was foretold, what the core has of it, its lowest bits, and
//! both halves of the pitches.

use crate::core::Core;
use crate::factors::HALVES;
use crate::filter::{fit, round, times};
use crate::lossless::{BEFORE, CHANNELS, Half, Lossless, SETS, Set};
use std::ops::Range;

/// Bits of a sample of the core.
const DEPTH: u32 = 24;
/// Of the numbers of [`HALVES`] the first four are for both halves at the same time, times 2^22; and of the others each is for one of
/// eight times, times 2^23.
const SAME: usize = 4;
const SAME_POINT: u32 = 22;
const TIMES_POINT: u32 = 23;

/// Where all samples of a channel are, and those before them.
fn plane(from: usize, channel: usize, stride: usize) -> Option<Range<usize>> {
    let from = channel.checked_mul(stride)?.checked_add(from)?;
    Some(from..from.checked_add(stride)?)
}

impl Half {
    /// How many of `count` channels as they are stored come before a channel.
    fn slot(&self, channel: usize, count: usize) -> Option<usize> {
        self.order.iter().take(count).position(|own| *own == channel)
    }

    /// Gives samples back what was foretold, and puts the channels of each two together.
    fn undo(&self, all: &mut [i32], count: usize, stride: usize) -> Option<()> {
        let mut channels = all.chunks_exact_mut(stride);
        let how = self.orders.iter().zip(&self.past).zip(self.fixed);
        for (own, ((order, past), fixed)) in channels.by_ref().take(count).zip(how) {
            let own = own.get_mut(BEFORE..)?;
            if *order > 0 {
                foretell(own, past.get(..*order)?);
                continue;
            }
            for _ in 0..fixed {
                let mut sum = 0i32;
                for own in &mut *own {
                    sum = sum.wrapping_add(*own);
                    *own = sum;
                }
            }
        }
        for (two, by) in all.chunks_exact_mut(stride.checked_mul(2)?).zip(self.pairs) {
            let (one, two) = two.split_at_mut_checked(stride)?;
            for (to, own) in two.iter_mut().zip(one).skip(BEFORE).filter(|_| by != 0) {
                let more = own.wrapping_mul(by).wrapping_add(4).wrapping_shr(3);
                *to = to.wrapping_add(more);
            }
        }
        Some(())
    }
}

/// Foretells samples out of those before them. The numbers say how much a sample has of one before it once those between are taken away:
/// they are made into how much it has of each first.
fn foretell(to: &mut [i32], past: &[i32]) {
    let mut by = [0i32; 16];
    let mut last = by;
    for (count, own) in (0usize..16).zip(past) {
        let known = last.iter().take(count).rev();
        for ((to, one), two) in by.iter_mut().zip(&last).zip(known) {
            *to = one.wrapping_add(times(*own, *two, 16));
        }
        if let Some(to) = by.get_mut(count) {
            *to = *own;
        }
        last = by;
    }
    let order = past.len();
    let by = by.get(..order).unwrap_or_default();
    for at in order..to.len() {
        let known = to.get(at.wrapping_sub(order)..at).unwrap_or_default();
        let sum = known.iter().rev().zip(by).fold(0i64, |sum, (one, two)| {
            sum.wrapping_add(i64::from(*one).wrapping_mul((*two).into()))
        });
        if let Some(to) = to.get_mut(at) {
            *to = to.wrapping_sub(fit(round(sum, 16)));
        }
    }
}

impl Set {
    /// Whether its channels are what the core lacks, or at least one of them.
    fn needs_core(&self) -> bool {
        usize::try_from(self.whole.count_ones()).unwrap_or(0) != self.channels
    }
}

impl Lossless {
    /// Whether it has channels that are what the core lacks, and others that are in them.
    pub(crate) fn is_tied(&self) -> bool {
        self.head.sets > 1 && self.used().iter().any(Set::needs_core)
    }

    /// Forgets all samples: what is played is the core, as far as it has these channels.
    pub(crate) fn play_core(&mut self, core: &Core) {
        self.high.fill(0);
        (self.head.has_lows, self.head.fixed_lows) = (false, 0);
        for own in self.sets.iter_mut().take(self.head.sets) {
            for half in &mut own.half {
                (half.low_bits, half.lost) = ([0; CHANNELS], [0; CHANNELS]);
            }
            for (at, speaker) in (0u32..).zip(own.speakers).take(own.channels) {
                if core.of(speaker).is_some() {
                    own.whole &= !1usize.wrapping_shl(at);
                }
            }
            own.is_mixed = own.is_first && own.is_mixed;
        }
    }

    /// Makes samples out of what was read, but for putting both halves together. `None` if the core does not fit.
    pub(crate) fn undo(&mut self, core: Option<&Core>) -> Option<()> {
        let stride = self.head.samples.checked_add(BEFORE)?;
        let mut from = 0usize;
        for at in 0..self.head.sets {
            let set = *self.sets.get(at)?;
            let next = self.next_mixed(at).and_then(|own| self.sets.get(own)).map(|own| own.louder);
            for (index, half) in set.half.iter().enumerate().take(set.halves) {
                let long = set.channels.checked_mul(stride)?;
                let to = from.checked_add(long)?;
                let all = self.high.get_mut(from..to)?;
                half.undo(all, set.channels, stride)?;
                if index == 0 && set.needs_core() {
                    lacking(all, &set, core?, next.as_ref(), |channel| {
                        half.moved(&self.head, channel)
                    })?;
                }
                // The lowest bits.
                for channel in 0..set.channels {
                    let moved = half.moved(&self.head, channel);
                    if index == 0 && !self.head.has_lows || moved == 0 {
                        continue;
                    }
                    let own = plane(0, half.slot(channel, set.channels)?, stride)?;
                    let own = all.get_mut(own)?.get_mut(BEFORE..)?;
                    for own in &mut *own {
                        *own = own.wrapping_shl(moved);
                    }
                    if *half.low_bits.get(channel)? > 0 {
                        let lost = *half.lost.get(channel)?;
                        let lows = self.lows.get(plane(from, channel, stride)?)?.get(BEFORE..)?;
                        for (to, own) in own.iter_mut().zip(lows) {
                            *to = to.wrapping_add(own.wrapping_shl(lost));
                        }
                    }
                }
                from = to;
            }
        }
        for at in 1..self.head.sets {
            self.unmix(at, stride)?;
        }
        Some(())
    }

    /// Takes the channels of a set out of those before it.
    fn unmix(&mut self, at: usize, stride: usize) -> Option<()> {
        let own = *self.sets.get(at)?;
        if !own.is_in_others() {
            return Some(());
        }
        for other_at in 0..at {
            let other = *self.sets.get(other_at)?;
            for (index, half) in own.half.iter().enumerate().take(own.halves) {
                if !half.is_mixed || !other.is_member {
                    continue;
                }
                for channel in 0..other.channels {
                    let shares = *own.mixed.get(other.before.checked_add(channel)?)?;
                    for (from, share) in shares.iter().enumerate().take(own.channels) {
                        // What comes before the upper half is that of the lower one, by its channels as they are.
                        let to = self.plane_of(other_at, index, channel, stride)?;
                        let from_plane = self.plane_of(at, index, from, stride)?;
                        self.take((to, from_plane), BEFORE..stride, *share)?;
                        if index == 1 {
                            let to = self.before_of(other_at, channel, stride)?;
                            let from = self.before_of(at, from, stride)?;
                            self.take((to, from), 0..BEFORE, *share)?;
                        }
                    }
                }
            }
        }
        Some(())
    }

    fn take(
        &mut self,
        (to, from): (Range<usize>, Range<usize>),
        part: Range<usize>,
        share: i32,
    ) -> Option<()> {
        if share == 0 {
            return Some(());
        }
        let [to, from] = self.high.get_disjoint_mut([to, from]).ok()?;
        let (to, from) = (to.get_mut(part.clone())?, from.get(part)?);
        for (to, own) in to.iter_mut().zip(from) {
            *to = to.wrapping_sub(times(*own, share, 15));
        }
        Some(())
    }

    /// How many channels of both halves are before a set.
    fn skipped(&self, set: usize) -> usize {
        let all = self.sets.iter().take(set).map(|own| own.channels.wrapping_mul(own.halves));
        all.fold(0, usize::wrapping_add)
    }

    /// Where the samples of a channel in a half are.
    fn plane_of(
        &self,
        set: usize,
        half: usize,
        channel: usize,
        stride: usize,
    ) -> Option<Range<usize>> {
        let own = self.sets.get(set)?;
        let slot = own.half.get(half)?.slot(channel, own.channels)?;
        let first = half.checked_mul(own.channels)?.checked_add(self.skipped(set))?;
        plane(0, first.checked_add(slot)?, stride)
    }

    /// Where what comes before the lower half is.
    fn before_of(&self, set: usize, channel: usize, stride: usize) -> Option<Range<usize>> {
        plane(0, self.skipped(set).checked_add(channel)?, stride)
    }

    /// Writes the samples of a channel of a set, with as many bits as its room has. To be done once for each.
    pub(crate) fn write<'a>(
        &mut self,
        (set, channel): (usize, usize),
        mut to: impl Iterator<Item = &'a mut i32>,
    ) -> Option<()> {
        let stride = self.head.samples.checked_add(BEFORE)?;
        let own = *self.sets.get(set)?;
        let more = own.output().checked_sub(own.depth)?;
        let most = i32::MAX.wrapping_shr(32u32.wrapping_sub(own.output()));
        let out = |own: i32| own.wrapping_shl(more).max(!most).min(most);
        let lower = self.plane_of(set, 0, channel, stride)?;
        if own.halves == 1 {
            for (own, to) in self.high.get(lower)?.iter().skip(BEFORE).zip(&mut to) {
                *to = out(*own);
            }
            return Some(());
        }
        let before = self.high.get(self.before_of(set, channel, stride)?)?;
        let before: [i32; BEFORE] = *before.first_chunk()?;
        let upper = self.plane_of(set, 1, channel, stride)?;
        let [lower, upper] = self.high.get_disjoint_mut([lower, upper]).ok()?;
        // (What came before was needed by nobody else: the place is this channel's, or that of one that was written or has it still.)
        let mut kept = [0; BEFORE];
        for ((own, kept), before) in lower.iter_mut().zip(&mut kept).zip(before) {
            (*kept, *own) = (*own, before);
        }
        halves(lower, upper.get_mut(BEFORE..)?);
        for (own, more) in upper.iter().skip(BEFORE).zip(lower.iter().skip(1)) {
            for own in [own, more] {
                *to.next()? = out(*own);
            }
        }
        for (own, kept) in lower.iter_mut().zip(kept) {
            *own = kept;
        }
        Some(())
    }
}

impl Set {
    /// Bits of its samples as they are played.
    pub(crate) fn output(&self) -> u32 {
        if self.room == 16 { 16 } else { DEPTH }
    }
}

/// Adds what the core has of the channels that need it.
fn lacking(
    all: &mut [i32],
    set: &Set,
    core: &Core,
    louder: Option<&[i32; SETS * CHANNELS]>,
    moved: impl Fn(usize) -> u32,
) -> Option<()> {
    let stride = core.samples().checked_add(BEFORE)?;
    if core.rate() != set.rate || stride.checked_mul(set.channels)? != all.len() {
        return None;
    }
    for channel in 0..set.channels {
        if set.whole.wrapping_shr(u32::try_from(channel).ok()?) & 1 == 1 {
            continue;
        }
        let sound = core.of(*set.speakers.get(channel)?)?;
        let less = DEPTH.checked_sub(set.depth)?.checked_add(moved(channel))?;
        if less > DEPTH {
            return None;
        }
        let half = 1i32.wrapping_shl(less).wrapping_shr(1);
        let to = all.get_mut(plane(0, set.half[0].slot(channel, set.channels)?, stride)?)?;
        let to = to.iter_mut().skip(BEFORE).zip(sound);
        // (The core was made quieter for what is mixed into it.)
        if let Some(louder) = louder {
            let louder = *louder.get(set.before.checked_add(channel)?)?;
            for (to, own) in to {
                let own = times(*own, louder, 16).wrapping_add(half).wrapping_shr(less);
                *to = to.wrapping_add(fit(own));
            }
        } else {
            for (to, own) in to {
                *to = to.wrapping_add(own.wrapping_add(half).wrapping_shr(less));
            }
        }
    }
    Some(())
}

/// Takes the halves of the pitches out of each other: of two samples one is then in `upper`, and the next in `lower`, whose first is the
/// second of all. `lower` has [`BEFORE`] more in front.
fn halves(lower: &mut [i32], upper: &mut [i32]) {
    let take =
        |to: &mut i32, own: i32, by: i32, point| *to = to.wrapping_sub(times(own, by, point));
    let (same, times) = HALVES.split_first_chunk::<SAME>().unwrap_or((&[0; SAME], &[]));
    for (lower, upper) in lower.iter_mut().skip(BEFORE).zip(&mut *upper) {
        for two in same.as_chunks::<2>().0 {
            take(lower, *upper, two[0], SAME_POINT);
            take(upper, *lower, two[1], SAME_POINT);
        }
    }
    let (ones, twos) = times.split_first_chunk::<BEFORE>().unwrap_or((&[0; BEFORE], &[]));
    for ((one, two), skip) in ones.iter().zip(twos).zip((1..=BEFORE).rev()) {
        for (lower, upper) in lower.iter_mut().skip(skip).zip(&mut *upper) {
            take(lower, *upper, *one, TIMES_POINT);
            take(upper, *lower, *two, TIMES_POINT);
            take(lower, *upper, *one, TIMES_POINT);
        }
    }
}
