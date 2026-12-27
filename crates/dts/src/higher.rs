//! Twice as many samples a second (X96, 6.3): what the core lacks in some of its 32 bands, and 32 more above them.

use crate::bits::Bits;
use crate::book::Books;
use crate::core::CHANNELS;
use crate::filter::{BANDS, WIDE, fit, times};
use crate::head::{EIGHT, Head};
use crate::numbers::{FINE_STEPS, STEPS};
use crate::set::{self, Channel, END, KINDS, PAST, TIMES, WAYS, Which};
use crate::substream::is_whole;
use crate::vectors;

/// What it begins with.
pub(crate) const MARK: u32 = 0x1D95_F262;
/// Sets of channels at the most.
const SETS: usize = 4;
/// The first number by chance, and what makes the next one of each: as decoders do.
pub(crate) const FIRST_CHANCE: u32 = 1;
const CHANCE: [u32; 2] = [1_103_515_245, 12345];
/// Streams of this revision have nothing for the bands of the core.
const NEW: u32 = 8;
/// The greatest number of the first band that something is told of.
const FIRST_MOST: usize = 27;
/// Numbers of a band that one vector stands for.
const VECTOR: usize = 16;
/// `RATE` of sound with finer steps, less what a frame's head makes of it, is [`Head::is_fine`]. Kinds of levels that have codes otherwise.
const FEW_KINDS: usize = 6;

/// The bands of a channel.
#[derive(Clone, Debug)]
pub(crate) struct High {
    pub(crate) waves: [[i32; PAST + TIMES]; WIDE],
    /// How each band is stored, and how loud it is; the vector that it is foretold by; and how much it has of another channel's.
    sizes: [usize; WIDE],
    scales: [i32; WIDE],
    foretold: [Option<u16>; WIDE],
    joint: [i32; WIDE],
}

impl High {
    #[expect(
        clippy::large_stack_arrays,
        reason = "a constant: it is copied to where channels are kept"
    )]
    pub(crate) const NEW: Self = Self {
        waves: [[0; PAST + TIMES]; WIDE],
        sizes: [0; WIDE],
        scales: [0; WIDE],
        foretold: [None; WIDE],
        joint: [0; WIDE],
    };

    /// Forgets the numbers before a frame.
    pub(crate) fn forget(&mut self) {
        for own in &mut self.waves {
            *own.first_chunk_mut::<PAST>().unwrap_or(&mut [0; PAST]) = [0; PAST];
        }
    }
}

/// What a frame says that is for all of its channels.
#[derive(Debug)]
pub(crate) struct To<'a> {
    pub(crate) head: &'a Head,
    pub(crate) books: &'a Books,
    pub(crate) parts: &'a [usize],
    pub(crate) chance: &'a mut u32,
}

/// Which channels a set has, and how its bands are stored.
#[derive(Clone, Copy, Debug)]
struct Set {
    which: Which,
    /// Sizes have four bits and not three.
    is_large: bool,
    /// The first band that something is told of.
    first: usize,
}

impl To<'_> {
    /// Reads all of it: `from` is the bit where it begins in a frame of the core, after the mark and the size; if it is `None`, it is a part
    /// of its own, which has a head.
    pub(crate) fn read(
        mut self,
        data: &[u8],
        from: Option<usize>,
        all: &mut [Channel],
        highs: &mut [High],
    ) -> Option<()> {
        let mut bits = Bits::new(data);
        if !self.head.goes_on {
            highs.iter_mut().for_each(High::forget);
        }
        if let Some(from) = from {
            bits.at = from;
            let revision = revision(&mut bits)?;
            let which = Which { before: 0, is_apart: false, end: None };
            self.set(&mut bits, revision, which, all, highs)?;
            return (!bits.is_over()).then_some(());
        }
        if bits.read(32) != MARK {
            return None;
        }
        let mut end = bits.count(6).checked_add(1)?.checked_mul(8)?;
        if !is_whole(&bits, 32, end) {
            return None;
        }
        let revision = revision(&mut bits)?;
        let has_sum = bits.flag();
        let sets = bits.count(2).checked_add(1)?;
        let (mut sizes, mut counts) = ([0; SETS], [0; SETS]);
        for to in sizes.iter_mut().take(sets) {
            *to = bits.count(12).checked_add(1)?;
        }
        for to in counts.iter_mut().take(sets) {
            *to = bits.count(3).checked_add(1)?;
        }
        if bits.at > end {
            return None;
        }
        let mut before = 0usize;
        for (size, count) in sizes.iter().zip(counts).take(sets) {
            bits.at = end;
            let last = before.checked_add(count)?;
            if let (Some(all), Some(highs)) = (all.get_mut(..last), highs.get_mut(..last)) {
                let head_end = bits.count(7).checked_add(1)?.checked_mul(8)?.checked_add(end)?;
                if has_sum && !is_whole(&bits, end, head_end) {
                    return None;
                }
                let which = Which { before, is_apart: before > 0, end: Some(head_end) };
                self.set(&mut bits, revision, which, all, highs)?;
            }
            before = last;
            end = end.checked_add(size.checked_mul(8)?)?;
            if bits.at > end {
                return None;
            }
        }
        (!bits.is_over()).then_some(())
    }

    /// Reads a set of channels, which ends where `all` does.
    fn set(
        &mut self,
        bits: &mut Bits<'_>,
        revision: u32,
        which: Which,
        all: &mut [Channel],
        highs: &mut [High],
    ) -> Option<()> {
        let mut set = Set { which, is_large: bits.flag(), first: BANDS };
        if revision < NEW {
            set.first = Some(bits.count(5)).filter(|own| *own <= FIRST_MOST)?;
        }
        plan(bits, &set, all)?;
        if let Some(end) = which.end {
            (bits.at <= end).then(|| bits.at = end)?;
        } else if self.head.has_sums {
            bits.skip(16);
        }
        let mut at = PAST;
        for count in self.parts {
            self.side(bits, &set, all, highs)?;
            self.waves(bits, &set, all, highs, (at, *count))?;
            at = at.checked_add(count.checked_mul(EIGHT)?)?;
        }
        // What is not told is silent, and what follows is foretold out of the last ones.
        for own in which.before..all.len() {
            let last = last_band(all, own)?;
            for (band, own) in highs.get_mut(own)?.waves.iter_mut().enumerate() {
                if band < set.first || band >= last {
                    own.fill(0);
                    continue;
                }
                let past = *own.get(self.head.times..)?.first_chunk::<PAST>()?;
                own.get_mut(at..)?.fill(0);
                *own.first_chunk_mut()? = past;
            }
        }
        Some(())
    }

    /// Reads what a part of the frame says of its channels.
    fn side(
        &self,
        bits: &mut Bits<'_>,
        set: &Set,
        all: &[Channel],
        highs: &mut [High],
    ) -> Option<()> {
        let before = set.which.before;
        let plans = all.iter().map(|own| own.plan).skip(before);
        let bands = |bands: usize| bands.saturating_sub(set.first);
        for (own, plan) in highs.iter_mut().skip(before).zip(plans.clone()) {
            own.foretold = [None; WIDE];
            for to in own.foretold.iter_mut().skip(set.first).take(bands(plan.bands)) {
                *to = bits.flag().then_some(0);
            }
        }
        for to in highs.iter_mut().skip(before).flat_map(|own| own.foretold.iter_mut().flatten()) {
            *to = u16::try_from(bits.read(12)).ok()?;
        }
        // (By the books for levels of 17 and of 33 kinds.)
        let (kind, long, most) = if set.is_large { (7, 4, 15) } else { (5, 3, 7) };
        let first = WAYS.get(kind)?.1;
        for (own, plan) in highs.iter_mut().skip(before).zip(plans.clone()) {
            let mut size = 0i32;
            for to in own.sizes.iter_mut().skip(set.first).take(bands(plan.bands)) {
                if plan.size_book < 7 {
                    let book = self.books.levels.get(first.wrapping_add(plan.size_book))?;
                    size = size.wrapping_add(book.read(bits));
                } else {
                    size = bits.read(long).cast_signed();
                }
                *to = usize::try_from(size).ok().filter(|own| *own <= most)?;
            }
        }
        for (own, plan) in highs.iter_mut().skip(before).zip(plans.clone()) {
            let mut last = 0;
            for to in own.scales.iter_mut().skip(set.first).take(bands(plan.bands)) {
                *to = set::scale(bits, self.books, plan.scale_book, &mut last)?;
            }
        }
        let mut joint = [None; CHANNELS];
        for (to, _) in joint.iter_mut().zip(plans.clone()).filter(|own| own.1.source.is_some()) {
            *to = Some(bits.count(3)).filter(|own| *own < 7);
            (*to)?;
        }
        for ((own, plan), book) in highs.iter_mut().skip(before).zip(plans).zip(joint) {
            let Some(book) = book else { continue };
            let last = all.get(plan.source?)?.plan.bands;
            for to in own.joint.iter_mut().take(last).skip(plan.bands) {
                *to = set::joint_scale(bits, self.books, book)?;
            }
        }
        if self.head.has_sums {
            bits.skip(16);
        }
        (!bits.is_over()).then_some(())
    }

    /// Reads the numbers of a part of the frame: `count` times eight, from `at` on.
    fn waves(
        &mut self,
        bits: &mut Bits<'_>,
        set: &Set,
        all: &[Channel],
        highs: &mut [High],
        (at, count): (usize, usize),
    ) -> Option<()> {
        let before = set.which.before;
        let long = count.checked_mul(EIGHT)?;
        let end = at.checked_add(long).filter(|own| *own <= PAST + TIMES)?;
        for (own, channel) in highs.iter_mut().skip(before).zip(all.iter().skip(before)) {
            let told = own.sizes.iter().zip(own.scales).zip(&mut own.waves);
            for ((size, scale), to) in told.take(channel.plan.bands).skip(set.first) {
                let to = to.get_mut(at..end)?;
                match size {
                    // (Noise as loud as what was there.)
                    0 if scale > 1 => to.iter_mut().for_each(|to| {
                        *to = times(chance(self.chance), scale, 31);
                    }),
                    0 => to.fill(0),
                    1 => {
                        for to in to.chunks_mut(VECTOR) {
                            for (to, own) in to.iter_mut().zip(vectors::high(bits.count(10))?) {
                                let own = i32::from(*own).wrapping_mul(scale);
                                *to = fit(own.wrapping_add(8).wrapping_shr(4));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        let steps = if self.head.is_fine { &FINE_STEPS } else { &STEPS };
        for eight in 0..count {
            let at = eight.checked_mul(EIGHT)?.checked_add(at)?;
            for (own, channel) in highs.iter_mut().skip(before).zip(all.iter().skip(before)) {
                if bits.is_over() {
                    return None;
                }
                let told = own.sizes.iter().zip(own.scales).zip(&mut own.waves);
                for ((size, scale), to) in told.take(channel.plan.bands).skip(set.first) {
                    let Some(size) = size.checked_sub(1).filter(|own| *own > 0) else { continue };
                    let (levels, _) = set::levels(bits, self.books, &channel.plan, size)?;
                    let to = to.get_mut(at..)?.first_chunk_mut::<EIGHT>()?;
                    *to = set::worth(&levels, *steps.get(size)?, scale);
                }
            }
            let is_last = eight.wrapping_add(1) == count;
            if (is_last || self.head.has_marks) && bits.read(16) != END {
                return None;
            }
        }
        for own in highs.iter_mut().skip(before) {
            for (to, vector) in own.waves.iter_mut().zip(&own.foretold) {
                let Some(vector) = vector else { continue };
                let to = to.get_mut(at.checked_sub(PAST)?..end)?;
                set::foretell(to, *vectors::past(usize::from(*vector))?);
            }
        }
        for own in before..all.len() {
            let plan = all.get(own)?.plan;
            let Some(from) = plan.source else { continue };
            let last = all.get(from)?.plan.bands;
            for band in plan.bands..last {
                for at in at..end {
                    let sound = *highs.get(from)?.waves.get(band)?.get(at)?;
                    let own = highs.get_mut(own)?;
                    let by = *own.joint.get(band)?;
                    *own.waves.get_mut(band)?.get_mut(at)? = fit(times(sound, by, 17));
                }
            }
        }
        Some(())
    }
}

fn revision(bits: &mut Bits<'_>) -> Option<u32> {
    Some(bits.read(4)).filter(|own| (1..=NEW).contains(own))
}

/// The next number by chance, from -2^30 on and less than 2^30.
fn chance(last: &mut u32) -> i32 {
    *last = last.wrapping_mul(CHANCE[0]).wrapping_add(CHANCE[1]);
    (*last & 0x7FFF_FFFF).cast_signed().wrapping_sub(1 << 30)
}

/// Up to which band a channel has something, that of another one included.
fn last_band(all: &[Channel], own: usize) -> Option<usize> {
    let plan = all.get(own)?.plan;
    let other = plan.source.and_then(|own| all.get(own)).map_or(0, |own| own.plan.bands);
    Some(plan.bands.max(other))
}

/// Reads how the channels of a set are stored.
fn plan(bits: &mut Bits<'_>, set: &Set, all: &mut [Channel]) -> Option<()> {
    let count = all.len();
    let which = Which { is_apart: set.which.before > 0, ..set.which };
    let all = all.get_mut(which.before..)?;
    for own in &mut *all {
        own.plan.bands = bits.count(6).checked_add(1).filter(|own| *own >= BANDS)?;
    }
    for own in &mut *all {
        set::source_of(bits, count, which, &mut own.plan.source)?;
    }
    for own in &mut *all {
        own.plan.scale_book = Some(bits.count(3)).filter(|own| *own < 6)?;
    }
    for own in &mut *all {
        own.plan.size_book = bits.count(3);
    }
    let kinds = if set.is_large { KINDS } else { FEW_KINDS };
    for (kind, (ways, _)) in WAYS.iter().enumerate().take(kinds) {
        let long = ways.wrapping_add(1).trailing_zeros();
        for to in all.iter_mut().filter_map(|own| own.plan.ways.get_mut(kind)) {
            *to = bits.count(long);
        }
    }
    Some(())
}
