//! What is done with waves before they are sound: noise is shaped, filled in and shared, and waves are foretold (ISO/IEC 14496-3, 4.6.6 to
//! 4.6.13).

use crate::bits::Bits;
use crate::channel::{ALL_BANDS, Channel, NOISE, SAME, UPSIDE, has, quarters};
use crate::numbers::{Bands, SHORT_BANDS};
use crate::transform::single;
use std::f64::consts::PI;

/// Numbers of a filter at the most: for [`crate::config::Kind::Main`]. All others have up to 12, and those of short blocks 7 (4.6.9.4).
const ORDER: usize = 20;

/// What a block's filters are stored in: the bits of their count, of the bands of each and of its order, and the largest order.
pub(crate) type Sizes = (u8, u8, u8, usize);
/// Those of short blocks, and of long ones of USAC.
pub(crate) const SHORT_SIZES: Sizes = (1, 4, 3, 7);
pub(crate) const UNIFIED_SIZES: Sizes = (2, 6, 4, 15);

pub(crate) fn sizes(is_short: bool, is_main: bool) -> Sizes {
    if is_short { SHORT_SIZES } else { (2, 6, 5, if is_main { ORDER } else { 12 }) }
}

/// A filter that shapes the noise in a block's time, by filtering its waves.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Filter {
    /// Its bands.
    from: usize,
    to: usize,
    /// It goes from the last wave to the first.
    is_down: bool,
    order: usize,
    numbers: [f64; ORDER],
}

impl Filter {
    /// Reads those of a block (4.4.2.7, `tns_data`).
    pub(crate) fn read(
        filters: &mut [Self],
        bits: &mut Bits<'_>,
        sizes: Sizes,
        bands: usize,
    ) -> Option<()> {
        let count = bits.count(sizes.0);
        if count == 0 {
            return Some(());
        }
        let is_fine = bits.flag();
        let mut to = bands;
        for own in filters.iter_mut().take(count) {
            own.to = to;
            own.from = to.saturating_sub(bits.count(sizes.1));
            to = own.from;
            own.order = bits.count(sizes.2);
            if own.order > sizes.3 {
                return None;
            }
            if own.order == 0 {
                continue;
            }
            own.is_down = bits.flag();
            let is_less = bits.flag();
            let size = if is_fine { 4u8 } else { 3 };
            let stored = size.saturating_sub(u8::from(is_less));
            // (What a number of so many bits of both signs is the sine of: half a turn has all that are not stored smaller.)
            let steps = f64::from(1u8.wrapping_shl(u32::from(size).wrapping_sub(1)));
            let mut turns = [0.0f64; ORDER];
            for turn in turns.iter_mut().take(own.order) {
                let number = bits.number(stored);
                let half = 1i32.wrapping_shl(u32::from(stored).wrapping_sub(1));
                let number = (number ^ half).wrapping_sub(half);
                let all = if number < 0 { steps + 0.5 } else { steps - 0.5 };
                *turn = (f64::from(number) * PI / 2.0 / all).sin();
            }
            own.numbers = straight(&turns, own.order);
        }
        Some(())
    }

    /// Filters a block's waves; or does the opposite, if `is_back`.
    pub(crate) fn apply(&self, waves: &mut [f32], bands: &Bands, most: usize, is_back: bool) {
        let most = most.min(bands.shaped);
        let own = bands.start(self.from.min(most))..bands.start(self.to.min(most));
        let Some(waves) = waves.get_mut(own).filter(|_| self.order > 0) else { return };
        let numbers = self.numbers.get(..self.order).unwrap_or_default();
        if self.is_down {
            waves.reverse();
        }
        let mut last = [0.0f64; ORDER];
        for wave in waves.iter_mut() {
            let sum: f64 = last.iter().zip(numbers).map(|(last, by)| last * by).sum();
            let now = f64::from(*wave);
            let new = if is_back { now + sum } else { now - sum };
            let kept = if is_back { now } else { new };
            last.copy_within(..ORDER - 1, 1);
            last[0] = kept;
            *wave = single(new);
        }
        if self.is_down {
            waves.reverse();
        }
    }
}

/// The numbers of a filter whose steps' numbers are these (4.6.9.3).
fn straight(turns: &[f64; ORDER], order: usize) -> [f64; ORDER] {
    let mut own = [0.0f64; ORDER];
    for (count, turn) in turns.iter().enumerate().take(order) {
        let last = own;
        let back = last.iter().take(count).rev();
        for (to, back) in own.iter_mut().zip(back) {
            *to += turn * back;
        }
        if let Some(to) = own.get_mut(count) {
            *to = *turn;
        }
    }
    own
}

/// Numbers that look as if they were by lot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Noise(pub(crate) u32);

impl Noise {
    fn next(&mut self) -> f32 {
        // (Any numbers will do: these are those of "Numerical Recipes" for 32 bits.)
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let [one, two, ..] = self.0.to_be_bytes();
        f32::from(i16::from_be_bytes([one, two])) + 0.5
    }

    /// Fills waves with some that are as loud in all as is said, in fourth roots of 2.
    fn fill(&mut self, waves: &mut [f32], loud: i16) {
        let mut all = 0.0;
        for own in waves.iter_mut() {
            *own = self.next();
            all += *own * *own;
        }
        let by = quarters(loud.into()) / all.sqrt().max(f32::MIN_POSITIVE);
        for own in waves {
            *own *= by;
        }
    }
}

/// Which bands of a pair have something in common: a number for each group of blocks.
pub(crate) type Shared = [u64; 8];

/// The waves of a band of a block, as places among all of a channel.
pub(crate) fn places(bands: &Bands, band: usize, block: usize) -> std::ops::Range<usize> {
    let from = block.saturating_mul(bands.waves);
    let own = bands.of(band);
    from.saturating_add(own.start)..from.saturating_add(own.end)
}

/// Fills in the noise of one channel, or of two, of which the second has the same as the first where that is `shared` (4.6.13).
pub(crate) fn fill(
    first: &mut Channel,
    second: Option<&mut Channel>,
    shared: &Shared,
    bands: &[Bands; 2],
    noise: &mut Noise,
) {
    /// Where each band's noise began.
    type Seeds = [[u32; 8]; ALL_BANDS];
    let mut seeds: Seeds = [[0; 8]; ALL_BANDS];
    let mut is_second = false;
    for channel in std::iter::once(first).chain(second) {
        let own = *channel.bands(bands);
        for ((group, block, count), shared) in channel.info.groups().zip(shared) {
            for band in 0..channel.info.bands {
                let at = group.saturating_mul(SHORT_BANDS).saturating_add(band);
                if channel.kinds.get(at) != Some(&NOISE) {
                    continue;
                }
                let loud = channel.factors.get(at).copied().unwrap_or(0);
                for block in block..block.saturating_add(count) {
                    let seed = seeds.get_mut(at).and_then(|own| own.get_mut(block & 7));
                    let mut from = *noise;
                    if let Some(seed) = seed {
                        // (0 is what a band has whose first channel has no noise.)
                        if is_second && has(*shared, band) && *seed != 0 {
                            from = Noise(*seed);
                        } else {
                            *seed = from.0;
                        }
                    }
                    if let Some(waves) = channel.waves.get_mut(places(&own, band, block)) {
                        from.fill(waves, loud);
                    }
                    noise.0 = noise.0.wrapping_add(from.0 | 1);
                }
            }
        }
        is_second = true;
    }
}

/// Makes left and right of what both have and how they differ (4.6.8.1).
pub(crate) fn middle(left: &mut Channel, right: &mut Channel, shared: &Shared, bands: &[Bands; 2]) {
    let own = *left.bands(bands);
    for ((group, block, count), shared) in left.info.groups().zip(shared) {
        for band in 0..left.info.bands {
            let at = group.saturating_mul(SHORT_BANDS).saturating_add(band);
            let is_wave = |own: &Channel| own.kinds.get(at).is_some_and(|own| *own < NOISE);
            if !has(*shared, band) || !is_wave(left) || !is_wave(right) {
                continue;
            }
            for block in block..block.saturating_add(count) {
                let all = places(&own, band, block);
                let two = (left.waves.get_mut(all.clone()), right.waves.get_mut(all));
                let (Some(left), Some(right)) = two else { continue };
                for (left, right) in left.iter_mut().zip(right) {
                    (*left, *right) = (*left + *right, *left - *right);
                }
            }
        }
    }
}

/// Makes the right channel's bands that are the left one's, louder or less loud (4.6.8.2).
pub(crate) fn side(left: &Channel, right: &mut Channel, shared: &Shared, bands: &[Bands; 2]) {
    let own = *right.bands(bands);
    for ((group, block, count), shared) in right.info.groups().zip(shared) {
        for band in 0..right.info.bands {
            let at = group.saturating_mul(SHORT_BANDS).saturating_add(band);
            let kind = right.kinds.get(at).copied().unwrap_or(0);
            if kind != SAME && kind != UPSIDE {
                continue;
            }
            let less = i32::from(right.factors.get(at).copied().unwrap_or(0));
            let is_down = (kind == UPSIDE) != has(*shared, band);
            let by = quarters(less.wrapping_neg()) * if is_down { -1.0 } else { 1.0 };
            for block in block..block.saturating_add(count) {
                let all = places(&own, band, block);
                let two = (left.waves.get(all.clone()), right.waves.get_mut(all));
                let (Some(left), Some(right)) = two else { continue };
                for (left, right) in left.iter().zip(right) {
                    *right = *left * by;
                }
            }
        }
    }
}

/// What a wave of the next frame is foretold from (4.6.6), of [`crate::config::Kind::Main`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Past {
    last: [f32; 2],
    alike: [f32; 2],
    power: [f32; 2],
}

/// Waves that are foretold at the most: those of 40 bands at 48,000 samples a second.
pub(crate) const PASTS: usize = 672;
/// Every so many waves one begins anew at a time.
const RESETS: usize = 30;

impl Past {
    /// Of a channel that has had no sound yet: nothing is foretold.
    pub(crate) const NEW: Self = Self { last: [0.0; 2], alike: [0.0; 2], power: [1.0; 2] };

    /// Makes a wave what it is, if it is foretold, and learns from it. Numbers have 16 bits, so that all decoders have the same.
    fn next(&mut self, wave: &mut f32, is_foretold: bool) {
        /// How much of what was is left with each frame.
        const LESS: f32 = 0.953_125;
        const LEFT: f32 = 0.906_25;
        /// Those that are kept of a number's 32 bits, and half and nearly half of the last of them.
        const KEPT: u32 = 0xFFFF_0000;
        const HALF: u32 = 0x8000;
        let cut = |own: f32| f32::from_bits(own.to_bits() & KEPT);
        let near = |own: f32| f32::from_bits(own.to_bits().wrapping_add(HALF) & KEPT);
        let even = |own: f32| {
            let own = own.to_bits();
            let up = own.wrapping_add(HALF - 1).wrapping_add(own.wrapping_shr(16) & 1);
            f32::from_bits(up & KEPT)
        };
        let [first, second] = self.last;
        let by =
            |alike: f32, power: f32| if power > 1.0 { alike * even(LESS / power) } else { 0.0 };
        let [one, two] = [by(self.alike[0], self.power[0]), by(self.alike[1], self.power[1])];
        if is_foretold {
            *wave += near(one * first + two * second);
        }
        let error = *wave;
        let rest = error - one * first;
        self.alike =
            [cut(LEFT * self.alike[0] + first * error), cut(LEFT * self.alike[1] + second * rest)];
        self.power = [
            cut(LEFT * self.power[0] + (first * first).midpoint(error * error)),
            cut(LEFT * self.power[1] + (second * second).midpoint(rest * rest)),
        ];
        self.last = [cut(LESS * error), cut(LESS * (first - one * error))];
    }
}

/// Makes the waves of a frame that were foretold, and learns from all.
pub(crate) fn foretell(channel: &mut Channel, pasts: &mut [Past], bands: &[Bands; 2]) {
    if channel.info.is_short() {
        pasts.fill(Past::NEW);
        return;
    }
    let [long, _] = bands;
    let told = channel.info.foretold;
    for band in 0..long.foretold {
        let own = long.of(band);
        let all = (channel.waves.get_mut(own.clone()), pasts.get_mut(own));
        let (Some(waves), Some(pasts)) = all else { continue };
        for (wave, past) in waves.iter_mut().zip(pasts) {
            past.next(wave, has(told.bands, band));
        }
    }
    if let Some(from) = told.group.checked_sub(1) {
        for own in pasts.iter_mut().skip(from).step_by(RESETS) {
            *own = Past::NEW;
        }
    }
}
