//! Blocks of waves to sound that overlaps, and back (ISO/IEC 14496-3, 4.6.11).

use crate::channel::{Info, Sequence};
use crate::numbers::SHORTS;
use crate::transform::{Cosines, LONG, real, single};
use crate::{OutOfMemory, grow};
use std::f64::consts::PI;

/// How steep the steep windows are: that of long blocks and that of short ones.
const ALPHAS: [f64; 2] = [4.0, 6.0];
/// The loudest sound of 16 bits, which is 1 here.
const LOUDEST: f32 = 32_768.0;

/// The Bessel function of the first kind and order 0 of `2 * sqrt(own)`, which is a sum: further terms are too small to count.
fn bessel(own: f64) -> f64 {
    let mut term = 1.0;
    let mut sum = 1.0;
    for at in 1..64u32 {
        term *= own / f64::from(at) / f64::from(at);
        sum += term;
    }
    sum
}

/// The first half of a window, that goes up, of so many samples.
pub(crate) fn slope(count: usize, alpha: Option<f64>) -> Result<Vec<f32>, OutOfMemory> {
    let mut own = Vec::new();
    grow(&mut own, count, 0.0)?;
    let Some(alpha) = alpha else {
        for (at, to) in own.iter_mut().enumerate() {
            *to = single((PI / 2.0 / real(count) * (real(at) + 0.5)).sin());
        }
        return Ok(own);
    };
    let kaiser = |at: usize| {
        let along = 2.0 * real(at) / real(count) - 1.0;
        let own = PI * alpha / 2.0;
        bessel(own * own * (1.0 - along * along))
    };
    let all: f64 = (0..=count).map(kaiser).sum();
    let mut sum = 0.0;
    for (at, to) in own.iter_mut().enumerate() {
        sum += kaiser(at);
        *to = single((sum / all).sqrt());
    }
    Ok(own)
}

/// What there is before a frame, and what is to be kept of it.
#[derive(Debug, Default)]
pub(crate) struct Ends<'a> {
    /// The frame comes after speech: its slope is that of a seam. If `Some(true)` nothing is to be heard of it before the middle of that.
    pub(crate) speech: Option<bool>,
    /// Gets what the frame has of the next one, as it is before its last slope, if there is a place for it.
    pub(crate) bare: &'a mut [f32],
}

/// The windows and the transforms of frames of one length.
#[derive(Clone, Debug)]
pub(crate) struct Windows {
    samples: usize,
    long: Cosines,
    short: Cosines,
    /// The slopes: of long blocks and of short ones, each the round one and the steep one.
    slopes: [[Vec<f32>; 2]; 2],
    /// The slope after speech.
    seam: Vec<f32>,
}

impl Windows {
    pub(crate) fn new(samples: usize) -> Result<Self, OutOfMemory> {
        let short = samples.wrapping_shr(3);
        let [long_steep, short_steep] = ALPHAS;
        Ok(Self {
            samples,
            long: Cosines::new(samples)?,
            short: Cosines::new(short)?,
            slopes: [
                [slope(samples, None)?, slope(samples, Some(long_steep))?],
                [slope(short, None)?, slope(short, Some(short_steep))?],
            ],
            seam: slope(samples.wrapping_shr(2), None)?,
        })
    }

    fn slope(&self, is_short: bool, is_steep: bool) -> &[f32] {
        let [long, short] = &self.slopes;
        let [round, steep] = if is_short { short } else { long };
        if is_steep { steep } else { round }
    }

    /// One half of a long block's window, that goes up. If the block beside it is short, all of it but the middle is 0 or 1.
    fn half(&self, own: &[f32]) -> [f32; LONG] {
        let flat = self.samples.saturating_sub(own.len()).wrapping_shr(1);
        let mut all = [1.0; LONG];
        all.iter_mut().take(flat).for_each(|own| *own = 0.0);
        for (to, own) in all.iter_mut().skip(flat).zip(own) {
            *to = *own;
        }
        all
    }

    /// Both halves of a long block's window, the second from its end; the frame before ended with a window that `was_steep`.
    fn halves(&self, info: &Info, was_steep: bool) -> [[f32; LONG]; 2] {
        [
            self.half(
                self.slope(matches!(info.sequence, Sequence::Stop | Sequence::Both), was_steep),
            ),
            self.half(
                self.slope(
                    matches!(info.sequence, Sequence::Start | Sequence::Both),
                    info.is_steep,
                ),
            ),
        ]
    }

    /// Makes the sound of a frame, `rest` being what the one before has of it, and then what this one has of the next.
    pub(crate) fn sound(
        &self,
        waves: &[f32; LONG],
        info: &Info,
        was_steep: bool,
        rest: &mut [f32; LONG],
        to: &mut [f32; LONG],
        mut ends: Ends<'_>,
    ) {
        *to = *rest;
        rest.fill(0.0);
        if info.is_short() {
            self.shorts(waves, info, was_steep, rest, to, &mut ends);
            return;
        }
        let mut own = *waves;
        self.long.turn(&mut own);
        let own = own.get(..self.samples).unwrap_or_default();
        let by = 1.0 / single(real(self.samples)) / LOUDEST;
        let [mut up, down] = self.halves(info, was_steep);
        if let Some(is_cut) = ends.speech {
            up = self.half(&self.seam);
            let cut = if is_cut { self.samples.wrapping_shr(1) } else { 0 };
            up.iter_mut().take(cut).for_each(|own| *own = 0.0);
        }
        let down = down.get(..self.samples).unwrap_or_default().iter().rev();
        let (first, second) = own.split_at_checked(own.len().wrapping_shr(1)).unwrap_or_default();
        let half = second.iter().copied().chain(second.iter().rev().map(|own| -own));
        for ((to, own), up) in to.iter_mut().zip(half).zip(&up) {
            *to += own * up * by;
        }
        let half = first.iter().rev().chain(first);
        for (to, own) in ends.bare.iter_mut().zip(half.clone()) {
            *to = -own * by;
        }
        for ((to, own), down) in rest.iter_mut().zip(half).zip(down) {
            *to = -own * down * by;
        }
    }

    /// The same of eight short blocks.
    fn shorts(
        &self,
        waves: &[f32; LONG],
        info: &Info,
        was_steep: bool,
        rest: &mut [f32; LONG],
        to: &mut [f32; LONG],
        ends: &mut Ends<'_>,
    ) {
        let count = self.samples.wrapping_shr(3);
        let cut = if ends.speech == Some(true) { count.wrapping_shr(1) } else { 0 };
        let by = 1.0 / single(real(count)) / LOUDEST;
        let before = self.samples.saturating_sub(count).wrapping_shr(1);
        // Both frames' sound, one after the other.
        let both = to.iter_mut().take(self.samples).chain(rest.iter_mut());
        let mut all = [0.0f32; 2 * LONG];
        for (block, waves) in waves.chunks_exact(count.max(1)).take(SHORTS).enumerate() {
            let mut own = [0.0; LONG / SHORTS];
            let Some(own) = own.get_mut(..count) else { return };
            own.copy_from_slice(waves);
            self.short.turn(own);
            let (first, second) = own.split_at_checked(count.wrapping_shr(1)).unwrap_or_default();
            let up = self.slope(true, if block == 0 { was_steep } else { info.is_steep });
            let down = self.slope(true, info.is_steep);
            let start = before.saturating_add(block.saturating_mul(count));
            let mut to = all.iter_mut().skip(start);
            let half = second.iter().copied().chain(second.iter().rev().map(|own| -own));
            let half =
                half.enumerate().map(|(at, own)| if block > 0 || at >= cut { own } else { 0.0 });
            for ((to, own), up) in to.by_ref().take(count).zip(half).zip(up) {
                *to += own * up * by;
            }
            let half = first.iter().rev().chain(first);
            if block.saturating_add(1) == SHORTS {
                for (to, own) in ends.bare.iter_mut().skip(before).zip(half.clone()) {
                    *to = -own * by;
                }
            }
            for ((to, own), down) in to.zip(half).zip(down.iter().rev()) {
                *to -= own * down * by;
            }
        }
        for (to, own) in both.zip(all) {
            *to += own;
        }
        for (to, own) in ends.bare.iter_mut().zip(rest).take(before) {
            *to = *own;
        }
        ends.bare.iter_mut().skip(before.saturating_add(count)).for_each(|own| *own = 0.0);
    }

    /// The waves that some sound has in a long block, whose window is that of a frame.
    pub(crate) fn waves(
        &self,
        sound: &[f32; 2 * LONG],
        info: &Info,
        was_steep: bool,
        to: &mut [f32; LONG],
    ) {
        let [up, down] = self.halves(info, was_steep);
        let half = self.samples.wrapping_shr(1);
        let (first, second) = sound.split_at_checked(self.samples).unwrap_or_default();
        let second = second.get(..self.samples).unwrap_or_default();
        let mut one = [0.0; LONG];
        for ((to, own), up) in one.iter_mut().zip(first).zip(&up) {
            *to = own * up;
        }
        let mut two = [0.0; LONG];
        let down = down.get(..self.samples).unwrap_or_default().iter().rev();
        for ((to, own), down) in two.iter_mut().zip(second).zip(down) {
            *to = own * down;
        }
        let (one, two) = (one.get(..self.samples), two.get(..self.samples));
        let (one, two) = (one.unwrap_or_default(), two.unwrap_or_default());
        let (a, b) = one.split_at_checked(half).unwrap_or_default();
        let (c, d) = two.split_at_checked(half).unwrap_or_default();
        let low = c.iter().rev().zip(d).map(|(c, d)| -c - d);
        let high = a.iter().zip(b.iter().rev()).map(|(a, b)| a - b);
        for (to, own) in to.iter_mut().zip(low.chain(high)) {
            *to = own * 2.0 * LOUDEST;
        }
        self.long.turn(to);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sound that is cut into waves by any of the windows and made of them again is what it was.
    #[test]
    fn waves_of_sound_are_that_sound() {
        for samples in [768usize, 960, 1024] {
            let windows = Windows::new(samples).unwrap();
            let sound: Vec<f32> =
                (0..samples * 5).map(|at| single((real(at) * 0.37).sin())).collect();
            let mut rest = [0.0; LONG];
            let mut was_steep = false;
            let blocks = [
                (Sequence::Long, true),
                (Sequence::Long, false),
                (Sequence::Long, true),
                (Sequence::Long, true),
            ];
            for (at, (sequence, is_steep)) in blocks.into_iter().enumerate() {
                let info = Info { sequence, is_steep, ..Info::default() };
                let mut own = [0.0; 2 * LONG];
                for (to, own) in
                    own.iter_mut().zip(sound.iter().skip(at * samples)).take(2 * samples)
                {
                    *to = *own;
                }
                let mut waves = [0.0; LONG];
                windows.waves(&own, &info, was_steep, &mut waves);
                let mut out = [0.0; LONG];
                windows.sound(&waves, &info, was_steep, &mut rest, &mut out, Ends::default());
                was_steep = is_steep;
                for (own, exact) in out.iter().zip(own).take(samples).filter(|_| at > 0) {
                    assert!((own - exact).abs() < 1e-5, "{samples} {at}: {own} {exact}");
                }
            }
        }
    }
}
