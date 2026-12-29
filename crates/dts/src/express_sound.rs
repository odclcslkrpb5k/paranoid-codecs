//! Bands and tones of DTS Express to sound: loudnesses joined, noise for what was left out, predictions, and two transforms (9.6.3.4 to 9.6.4).

use crate::express_bands::{
    ALL, BANDS, Chance, Channel, FIRST_OF, ORDER, PAST, Pair, SIDES, TIMES, Ways, second_of,
};
use crate::express_numbers::{SHARES, WINDOW};
use crate::express_tones::{STEPS, Tones, louds};
use std::f64::consts::PI;

/// Waves of a band in a part of a frame.
const WAVES: usize = 4;
/// Waves of all bands.
pub(crate) const MOST: usize = BANDS * WAVES;
/// Half as many: the pairs that the long transform is made with.
const PAIRS: usize = MOST / 2;
/// Loudnesses that there are, and as many as a byte has: the others are nothing.
const LOUDS: usize = 256;
/// Samples that have a loudness of the first and third list.
const LONG: usize = 16;

/// A number of two parts.
type Pairs = (f32, f32);

fn real(own: usize) -> f64 {
    u32::try_from(own).map_or(0.0, f64::from)
}

/// To 32 bits.
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "rounded, as is meant")]
pub(crate) fn single(own: f64) -> f32 {
    own as f32
}

/// The numbers that it needs.
#[derive(Clone, Debug)]
pub(crate) struct Table {
    louds: [f32; LOUDS],
    sides: [f32; SIDES],
    /// The rising half of the window, for as many waves as there are.
    pub(crate) window: [f32; MOST],
    /// By how much waves are turned before and after, and in the steps of the fast transform.
    around: [Pairs; PAIRS],
    turns: [Pairs; PAIRS],
    waves: usize,
    /// How loud all is.
    all: f32,
}

impl Table {
    /// For so many waves in all, and so many more bits of the number of a band than three.
    pub(crate) fn new(waves: usize, range: u32) -> Self {
        /// What samples of 24 bits are divided by, but for the root of how many bands there are: found by `FFmpeg`, as the text does not say it.
        const LEAST: f64 = 1.0 / 131_072.0;
        let turn = |part: f64| {
            let (sine, cosine) = (2.0 * PI * part).sin_cos();
            (single(cosine), single(sine))
        };
        let mut all = [0.0; LOUDS];
        all.iter_mut().zip(louds()).for_each(|(to, own)| *to = own);
        let mut window = [0.0; MOST];
        // (For fewer waves it is the same curve, at the middle of as many samples of it as one now stands for.)
        let step = MOST.checked_div(waves.max(1)).unwrap_or(1).max(1);
        for (to, own) in window.iter_mut().zip(WINDOW.chunks(step)) {
            let half = step.wrapping_shr(1);
            let two = [own.get(half.wrapping_sub(1)).or(own.first()), own.get(half)];
            *to = two.into_iter().flatten().sum::<f32>() / 2.0;
        }
        Self {
            louds: all,
            sides: sides(),
            window,
            around: std::array::from_fn(|at| turn(-(8.0 * real(at) + 1.0) / (16.0 * real(waves)))),
            turns: std::array::from_fn(|at| turn(-real(at) / real(waves.max(2) / 2))),
            waves,
            all: single(LEAST * f64::from(1u32.wrapping_shl(2u32.saturating_sub(range))).sqrt()),
        }
    }

    /// The cosine transform of the fourth kind: `y[n] = sum of x[k] * cos(pi / N * (n + 1/2) * (k + 1/2))`.
    fn turn(&self, values: &mut [f32; MOST]) {
        let half = self.waves.wrapping_shr(1);
        let mut from = [(0.0f32, 0.0f32); PAIRS];
        let mut to = from;
        let at = |own: &[f32; MOST], at: usize| own.get(at).copied().unwrap_or(0.0);
        for ((own, by), n) in from.iter_mut().zip(&self.around).zip(0..half) {
            let even = n.wrapping_mul(2);
            let odd = self.waves.wrapping_sub(1).wrapping_sub(even);
            *own = times((at(values, even), at(values, odd)), *by);
        }
        let mut parts = half.wrapping_shr(1);
        let mut span = 1usize;
        while parts > 0 {
            let (one, other) = from.split_at_mut_checked(half.wrapping_shr(1)).unwrap_or_default();
            // (Each step halves how long its parts are: two values far from each other become two that are side by side.)
            for part in 0..parts {
                let by = part.wrapping_mul(span);
                let by = self.turns.get(by).copied().unwrap_or((1.0, 0.0));
                for own in 0..span {
                    let here = part.wrapping_mul(span).wrapping_add(own);
                    let (Some(one), Some(other)) = (one.get(here), other.get(here)) else {
                        continue;
                    };
                    let there = here.wrapping_add(part.wrapping_mul(span));
                    let sum = (one.0 + other.0, one.1 + other.1);
                    let less = times((one.0 - other.0, one.1 - other.1), by);
                    if let Some(to) = to.get_mut(there) {
                        *to = sum;
                    }
                    if let Some(to) = to.get_mut(there.wrapping_add(span)) {
                        *to = less;
                    }
                }
            }
            std::mem::swap(&mut from, &mut to);
            (parts, span) = (parts.wrapping_shr(1), span.wrapping_mul(2));
        }
        for ((own, by), n) in from.iter().zip(&self.around).zip(0..half) {
            let own = times(*own, *by);
            let even = n.wrapping_mul(2);
            let odd = self.waves.wrapping_sub(1).wrapping_sub(even);
            if let Some(to) = values.get_mut(even) {
                *to = own.0;
            }
            if let Some(to) = values.get_mut(odd) {
                *to = -own.1;
            }
        }
    }
}

#[inline]
fn times(one: Pairs, other: Pairs) -> Pairs {
    (one.0 * other.0 - one.1 * other.1, one.1 * other.0 + one.0 * other.1)
}

/// How loud a side of a band is by its number: the 17th is as the band is. (The text does not have them.)
fn sides() -> [f32; SIDES] {
    /// As the band is: what `SAME` is the place of.
    const USUAL: usize = 16;
    /// From here on it is half as loud with each number down to the first; between, with two.
    const LOUDER: usize = 6;
    /// From here on the other way it is half as loud with each number again.
    const FAINTER: usize = 26;
    let mut to: [f32; SIDES] = std::array::from_fn(|at| {
        let own = real(at);
        let steps = if at == 0 {
            4.75
        } else if at <= LOUDER {
            5.75 - own
        } else if at < USUAL {
            2.75 - own / 2.0
        } else if at == USUAL {
            -5.0
        } else if at <= FAINTER {
            3.25 - own / 2.0
        } else {
            16.25 - own
        };
        single((steps + 5.0).exp2())
    });
    to[SIDES - 1] = 0.0;
    to
}

/// How loud each eighth of a band is, out of the first and the third list (9.6.3.4).
fn joined(channel: &Channel, band: usize) -> Option<[u8; 8]> {
    let list = *FIRST_OF.get(band)?;
    let (one, by) = (channel.first.get(list)?, *SHARES.get(list)?.get(band)?);
    let next = list.wrapping_add(1);
    let (two, more) = (channel.first.get(next)?, SHARES.get(next).and_then(|own| own.get(band)));
    let more = i32::from(more.copied().unwrap_or(0));
    let third = band.checked_sub(4).and_then(|at| channel.third.get(at).zip(channel.means.get(at)));
    let (third, mean) = third.map_or(([0; 8], 0), |(own, mean)| (*own, *mean));
    let mut own = one.iter().zip(two).zip(third);
    Some(std::array::from_fn(|_| {
        let ((one, two), less) = own.next().unwrap_or(((&0, &0), 0));
        let sum = i32::from(*one)
            .wrapping_mul(by.into())
            .wrapping_add(i32::from(*two).wrapping_mul(more));
        sum.wrapping_shr(7).wrapping_sub(mean).wrapping_sub(less).to_le_bytes()[0]
    }))
}

/// Noise for the bands of a channel that were left out: from the tenth on it is as loud as those from the third to the sixth.
pub(crate) fn fill(channel: &mut Channel, ways: &Ways, chance: &mut Chance) {
    /// From here on noise follows other bands.
    const FOLLOWS: usize = 10;
    let mut like = [0.0f32; TIMES];
    for (band, noise) in (0..ways.bands).zip(ways.noise) {
        if band == FOLLOWS {
            for band in channel.samples.as_chunks::<ALL>().0.iter().skip(2).take(WAVES) {
                like.iter_mut().zip(band.iter().skip(PAST)).for_each(|(to, own)| *to += own.abs());
            }
        }
        if channel.has(band) {
            continue;
        }
        let from = band.wrapping_mul(ALL).wrapping_add(PAST);
        let to = channel.samples.get_mut(from..from.wrapping_add(TIMES)).unwrap_or_default();
        for (to, like) in to.iter_mut().zip(&like) {
            *to = match band {
                0 | 1 => 0.0,
                ..FOLLOWS => chance.next() * noise,
                _ => (like * 0.25 + 0.5) * (chance.next() * noise),
            };
        }
    }
}

/// Makes the samples of all bands of one or two channels as loud as they are to be, takes two apart that are told as one, and adds what is
/// foretold.
pub(crate) fn shape(channels: &mut [Channel], pair: &Pair, ways: &Ways, table: &Table) {
    for band in 0..ways.bands {
        for channel in channels.iter_mut() {
            louder(channel, band, table);
        }
        if let [one, other] = channels {
            apart((one, other), band, pair, ways);
        }
        if band < 3 {
            for own in channels.iter_mut() {
                foretell(own, band);
            }
        }
    }
    if let [one, other] = channels
        && pair.has_sides
    {
        for band in ways.one.0..ways.bands {
            if !other.has(band) {
                side(one, band, ways, table);
                side(other, band, ways, table);
            }
        }
    }
}

fn band(own: &mut Channel, band: usize) -> &mut [f32] {
    let from = band.wrapping_mul(ALL).wrapping_add(PAST);
    own.samples.get_mut(from..from.wrapping_add(TIMES)).unwrap_or_default()
}

fn louder(channel: &mut Channel, at: usize, table: &Table) {
    let louds = joined(channel, at).unwrap_or_default();
    // (The second list is for two samples each.)
    let second = channel.second.get(second_of(at)).filter(|_| at >= 4).copied().unwrap_or([0; 64]);
    let of = |own: u8| table.louds.get(usize::from(own)).copied().unwrap_or(0.0);
    let parts = band(channel, at).as_chunks_mut::<LONG>().0.iter_mut();
    for ((to, loud), less) in parts.zip(louds).zip(second.as_chunks::<8>().0) {
        for (to, less) in to.as_chunks_mut::<2>().0.iter_mut().zip(less) {
            // (Less than nothing is nothing as well: the numbers go round.)
            let own = i32::from(loud).wrapping_sub(i32::from(*less));
            let by = u8::try_from(own).map_or(0.0, of);
            to[0] *= by;
            to[1] *= by;
        }
    }
}

fn apart((one, other): (&mut Channel, &mut Channel), at: usize, pair: &Pair, ways: &Ways) {
    let is_there = other.has(at);
    let sums = pair.sums.get(at).copied().unwrap_or(0);
    let turns = pair.turns.get(at).copied().unwrap_or(0);
    let parts = band(one, at).as_chunks_mut::<LONG>().0.iter_mut();
    let parts = parts.zip(band(other, at).as_chunks_mut::<LONG>().0);
    for (eighth, (one, other)) in (0u32..8).zip(parts) {
        let [is_sum, is_turned] = [sums, turns].map(|own| own.wrapping_shr(eighth) & 1 == 1);
        let both = one.iter_mut().zip(other.iter_mut());
        if at < ways.one.0 {
            if is_sum && is_there {
                both.for_each(|(one, other)| {
                    (*one, *other) = (f32::midpoint(*one, *other), (*one - *other) * 0.5);
                });
            }
        } else if is_there {
            if is_turned {
                let by = if is_sum { -1.0 } else { 1.0 };
                both.for_each(|(one, other)| (*one, *other) = (*other, *one * by));
            }
        } else {
            let by = if is_sum && pair.has_sides { -1.0 } else { 1.0 };
            both.for_each(|(one, other)| *other = *one * by);
        }
    }
}

/// Adds to each sample what the eight before it foretell.
fn foretell(channel: &mut Channel, at: usize) {
    if !channel.has(at) {
        return;
    }
    let Some(all) = channel.foretold.get(at).copied() else { return };
    let from = at.wrapping_mul(ALL);
    let Some(own) = channel.samples.get_mut(from..from.wrapping_add(ALL)) else { return };
    let mut past = [0.0f32; ORDER];
    past.iter_mut().zip(own.iter().take(PAST).rev()).for_each(|(to, own)| *to = *own);
    for (to, time) in own.iter_mut().skip(PAST).zip(0usize..) {
        // (Each half of a frame begins 16 samples late.)
        let by = match time {
            0..16 => &all[0],
            16..80 => &all[1],
            _ => &all[2],
        };
        for (past, by) in past.iter().zip(by) {
            *to -= past * by;
        }
        past.rotate_right(1);
        past[0] = *to;
    }
}

/// How loud one side is in a band that both share, going from each quarter of a frame to the next.
fn side(channel: &mut Channel, at: usize, ways: &Ways, table: &Table) {
    let four = at.wrapping_sub(ways.one.0).wrapping_shr(2);
    let Some(all) = channel.sides.get(four).copied() else { return };
    let all = all.map(|own| table.sides.get(usize::from(own)).copied().unwrap_or(0.0));
    let ends = all.iter().zip(all.iter().skip(1));
    for (to, (last, next)) in band(channel, at).as_chunks_mut::<32>().0.iter_mut().zip(ends) {
        for (to, along) in to.iter_mut().zip(0u8..) {
            let along = f32::from(along) / 32.0;
            *to *= (1.0 - along) * last + along * next;
        }
    }
}

/// The waves of all bands in a part of a frame: four of eight samples each.
fn waves(samples: &[f32], step: usize, to: &mut [f32; MOST]) {
    /// The short window (table 9-34).
    const SHORT: [f32; 4] = [0.022_810_893, 0.417_997_73, 0.908_448_07, 0.999_739_8];
    /// Sines and cosines of a sixteenth of half a turn and of three, by the root of an eighth.
    const TURNS: [f32; 4] = [0.068_974_845, 0.346_759_97, 0.293_968_9, 0.196_423_74];
    /// What waves of bands beside each other have of each other (9.6.4).
    const BESIDE: [f32; 2] = [0.308_658_28, 0.038_060_234];
    /// The first band whose upper waves the next one has something of.
    const FROM: usize = 12;
    let first = step.wrapping_mul(WAVES).wrapping_add(PAST - WAVES);
    let mut count = 0usize;
    for (band, to) in samples.as_chunks::<ALL>().0.iter().zip(to.as_chunks_mut::<WAVES>().0) {
        count = count.wrapping_add(1);
        let Some(own) = band.get(first..).and_then(<[f32]>::first_chunk::<8>) else { continue };
        let a = own[0] * SHORT[0] - own[3] * SHORT[3];
        let b = own[1] * SHORT[1] - own[2] * SHORT[2];
        let c = own[6] * SHORT[1] + own[5] * SHORT[2];
        let d = own[7] * SHORT[0] + own[4] * SHORT[3];
        let [one, two, three, four] = TURNS;
        to[0] = one * b - two * c + four * a - three * d;
        to[1] = one * d - two * a - four * b - three * c;
        to[2] = three * b + two * d - four * c + one * a;
        to[3] = three * a - two * b + four * d - one * c;
    }
    let bands = to.as_chunks_mut::<WAVES>().0;
    for at in FROM..count.saturating_sub(1) {
        let two = bands.get_mut(at..).and_then(|own| own.first_chunk_mut::<2>());
        let Some([low, high]) = two else { continue };
        for (by, (low, high)) in BESIDE.into_iter().zip(low.iter_mut().rev().zip(high)) {
            let (a, b) = (*low * by, *high * by);
            *low += b - a;
            *high -= b + a;
        }
    }
}

/// Makes the sound of a channel. `rest` is what is left of the frame before, and then of this one.
pub(crate) fn sound(
    (channel, which): (&mut Channel, usize),
    tones: &mut Tones,
    table: &Table,
    rest: &mut [f32; MOST],
    to: &mut [f32],
) {
    let count = table.waves;
    let half = count.wrapping_shr(1);
    for (to, step) in to.chunks_exact_mut(count.max(1)).zip(0..STEPS) {
        let mut own = [0.0; MOST];
        waves(&channel.samples, step, &mut own);
        tones.sound(which, step, &mut own);
        table.turn(&mut own);
        // What the transform gives for twice as many samples is the same forwards and backwards, or but for the sign.
        let (low, high) = own.split_at_checked(half).unwrap_or_default();
        let high = high.get(..half).unwrap_or_default();
        let early = high.iter().copied().chain(high.iter().rev().map(|own| -own));
        let late = low.iter().rev().chain(low);
        for (((to, own), by), rest) in to.iter_mut().zip(early).zip(&table.window).zip(&*rest) {
            *to = (own * by) * table.all + rest;
        }
        let falls = table.window.iter().take(count).rev();
        for ((to, own), by) in rest.iter_mut().zip(late).zip(falls) {
            *to = -own * by * table.all;
        }
    }
    for band in channel.samples.as_chunks_mut::<ALL>().0 {
        let last = band.last_chunk::<PAST>().copied().unwrap_or([0.0; PAST]);
        band.iter_mut().zip(last).for_each(|(to, own)| *to = own);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As by the sum that it stands for.
    #[test]
    fn waves_are_turned_as_by_the_sum() {
        for (waves, range) in [(32, 0), (64, 1), (128, 2)] {
            let table = Table::new(waves, range);
            let mut own = [0.0; MOST];
            for (to, at) in own.iter_mut().zip(0..waves) {
                *to = single((real(at) * 1.7).sin());
            }
            let was = own;
            table.turn(&mut own);
            for (n, own) in own.iter().enumerate().take(waves) {
                let sum: f64 = (0..waves)
                    .map(|k| {
                        let turn = PI / real(waves) * (real(n) + 0.5) * (real(k) + 0.5);
                        f64::from(was[k]) * turn.cos()
                    })
                    .sum();
                assert!((f64::from(*own) - sum).abs() < 1e-4, "{waves} {n}: {own} {sum}");
            }
        }
    }

    /// The window and itself backwards are one together, or what was split would not be whole again.
    #[test]
    fn windows_add_up() {
        for (waves, range) in [(32, 0), (64, 1), (128, 2)] {
            let table = Table::new(waves, range);
            for at in 0..waves {
                let two = [table.window[at], table.window[waves - 1 - at]];
                let sum = two[0] * two[0] + two[1] * two[1];
                assert!((sum - 1.0).abs() < 2e-3, "{waves} {at}: {sum}");
            }
        }
    }

    #[test]
    fn sides_are_as_loud_as_the_band_in_the_middle() {
        let own = sides();
        for (at, told) in
            [(1, 26.908_686), (6, 0.840_896), (15, 0.037_162_7), (17, 0.026_278), (26, 0.001_161_3)]
        {
            assert!((own[at] / 32.0 / told - 1.0).abs() < 1e-3, "{at}: {}", own[at] / 32.0);
        }
        assert!((own[16] - 1.0).abs() < 1e-6 && own[33] == 0.0);
    }
}
