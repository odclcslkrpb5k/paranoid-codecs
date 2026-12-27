//! Channels that are not heard by themselves but are added to others (ISO/IEC 14496-3, 4.4.2.3 and 4.6.8.3).

use crate::bits::Bits;
use crate::books::Books;
use crate::channel::ALL_BANDS;
use crate::config::{Kind, Sort};
use crate::numbers::{Bands, SHORT_BANDS};
use crate::shape::{self, Noise, Shared};
use crate::transform::single;
use crate::voice::Voice;
use crate::{OutOfMemory, grow};

/// Elements that one is added to at the most.
const TARGETS: usize = 8;
/// How loud it is in each of their channels.
const GAINS: usize = 2 * TARGETS;

/// When it is added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum When {
    /// Before the noise of the others is shaped.
    First,
    /// After that.
    Shaped,
    /// As sound.
    Sound,
}

/// What it is added to.
#[derive(Clone, Copy, Debug)]
struct Target {
    sort: Sort,
    tag: u8,
    /// For which of its channels, and which number of gains each has.
    channels: [Option<usize>; 2],
}

/// Such a channel.
#[derive(Clone, Debug)]
pub(crate) struct Coupler {
    pub(crate) voice: Voice,
    pub(crate) when: When,
    targets: [Option<Target>; TARGETS],
    /// How loud each band is, for each channel that it is added to.
    gains: Vec<[f32; ALL_BANDS]>,
}

impl Coupler {
    pub(crate) fn new(kind: Kind) -> Result<Self, OutOfMemory> {
        let mut gains = Vec::new();
        grow(&mut gains, GAINS, [0.0; ALL_BANDS])?;
        Ok(Self { voice: Voice::new(kind)?, when: When::First, targets: [None; TARGETS], gains })
    }

    pub(crate) fn read(
        &mut self,
        bits: &mut Bits<'_>,
        books: &Books,
        kind: Kind,
        bands: &[Bands; 2],
        noise: &mut Noise,
    ) -> Option<()> {
        let is_sound = bits.flag();
        let count = bits.count(3).saturating_add(1);
        self.targets = [None; TARGETS];
        let mut lists = 0usize;
        for to in self.targets.iter_mut().take(count) {
            let sort = if bits.flag() { Sort::Pair } else { Sort::One };
            let tag = bits.small(4);
            let first = lists;
            lists = lists.saturating_add(1);
            let channels = match sort {
                Sort::Pair => match bits.read(2) {
                    0 => [Some(first), Some(first)],
                    1 => [None, Some(first)],
                    2 => [Some(first), None],
                    _ => {
                        lists = lists.saturating_add(1);
                        [Some(first), Some(first.saturating_add(1))]
                    }
                },
                Sort::One | Sort::Low => [Some(first), None],
            };
            *to = Some(Target { sort, tag, channels });
        }
        let is_shaped = bits.flag();
        self.when = match (is_sound, is_shaped) {
            (true, _) => When::Sound,
            (false, true) => When::Shaped,
            (false, false) => When::First,
        };
        let has_signs = bits.flag();
        // (A step is an eighth of twice as loud, a quarter, half, or all of it.)
        let step = f64::from(1u8.wrapping_shl(bits.read(2))) / 8.0;
        let loud = |steps: i32| single((-step * f64::from(steps)).exp2());
        let channel = &mut self.voice.channel;
        channel.read(bits, books, kind, bands, None)?;
        shape::fill(channel, None, &Shared::default(), bands, noise);
        if !self.voice.pasts.is_empty() {
            shape::foretell(channel, &mut self.voice.pasts, bands);
        }
        for (list, gains) in self.gains.iter_mut().enumerate().take(lists) {
            let is_same = list == 0 || is_sound || bits.flag();
            let mut all = if list > 0 && is_same { books.steps.step(bits, 60) } else { 0 };
            gains.fill(loud(all));
            if is_sound {
                continue;
            }
            for (group, _, _) in channel.info.groups() {
                let from = group.saturating_mul(SHORT_BANDS);
                let own = from..from.saturating_add(channel.info.bands);
                let kinds = channel.kinds.get(own.clone())?;
                for (kind, to) in kinds.iter().zip(gains.get_mut(own)?) {
                    // (What shaping leaves in a band that had nothing is not added.)
                    if *kind == 0 {
                        *to = 0.0;
                        continue;
                    }
                    if is_same {
                        continue;
                    }
                    all = all.saturating_add(books.steps.step(bits, 60));
                    *to = if has_signs {
                        let sign = if all & 1 == 1 { -1.0 } else { 1.0 };
                        sign * loud(all.wrapping_shr(1))
                    } else {
                        loud(all)
                    };
                }
            }
        }
        (!bits.is_over()).then_some(())
    }

    /// How loud it is in a channel, by band: that of an element with a number, the first or the second.
    fn gains(&self, sort: Sort, tag: u8, second: usize) -> impl Iterator<Item = &[f32; ALL_BANDS]> {
        let own =
            self.targets.iter().flatten().filter(move |own| own.sort == sort && own.tag == tag);
        own.filter_map(move |own| self.gains.get(own.channels.get(second).copied()??))
    }

    /// Adds its waves to those of a channel.
    pub(crate) fn add(&self, to: &mut Voice, bands: &[Bands; 2]) {
        let Some((sort, tag, second)) = to.name else { return };
        let channel = &self.voice.channel;
        let own = channel.bands(bands);
        for gains in self.gains(sort, tag, second) {
            for (group, block, count) in channel.info.groups() {
                for band in 0..channel.info.bands {
                    let at = group.saturating_mul(SHORT_BANDS).saturating_add(band);
                    let by = gains.get(at).copied().unwrap_or(0.0);
                    for block in block..block.saturating_add(count) {
                        let all = shape::places(own, band, block);
                        let two = (to.channel.waves.get_mut(all.clone()), channel.waves.get(all));
                        let (Some(to), Some(own)) = two else { continue };
                        for (to, own) in to.iter_mut().zip(own) {
                            *to += own * by;
                        }
                    }
                }
            }
        }
    }

    /// Adds its sound to that of a channel.
    pub(crate) fn add_sound(&self, to: &mut Voice) {
        let Some((sort, tag, second)) = to.name else { return };
        for gains in self.gains(sort, tag, second) {
            let by = gains.first().copied().unwrap_or(0.0);
            for (to, own) in to.sound.iter_mut().zip(&self.voice.sound) {
                *to += own * by;
            }
        }
    }
}
