//! Music where a frame is missing: its last pitch goes on, ever quieter, and after a tenth of a second there is only noise.
//!
//! No standard says how. It is as the reference has it, which it needs for a change from music to speech as well.

use crate::music::{Music, Tools};
use crate::numbers::WINDOW;
use crate::packet::SHORT;
use crate::shares::Form;
use crate::waves::{KEPT, OVERLAP};

/// Numbers of the filter that tells what the sound's shape is.
pub(crate) const ORDER: usize = 24;
/// Samples that the pitch and the shape are looked for in.
const PAST: usize = 1024;
/// The pitch is one of these.
const LONGEST: usize = 720;
const SHORTEST: usize = 100;
/// Half of the samples kept: every other one is enough to find a pitch.
const HALVED: usize = KEPT / 2;

impl Music {
    /// Makes the sound of a missing frame.
    pub(crate) fn conceal(&mut self, tools: &Tools, form: &Form, to: &mut [&mut [f32]]) {
        /// After 100 ms there is only noise.
        const LONG: u32 = 40;
        if self.missing >= LONG || form.from != 0 || self.is_young {
            self.hiss(tools, form, to.len());
        } else {
            self.go_on(form, to.len());
            self.is_made = true;
        }
        self.missing = self.missing.saturating_add(1u32.wrapping_shl(form.length)).min(10_000);
        self.give(form, to);
    }

    /// Lets the pitch go on.
    fn go_on(&mut self, form: &Form, count: usize) {
        let samples = SHORT.wrapping_shl(form.length);
        let is_first = self.missing == 0;
        if is_first {
            self.lag = self.find(count);
        }
        let fade = if is_first { 1.0 } else { 0.8 };
        let lag = self.lag.clamp(SHORTEST, LONGEST);
        let length = lag.saturating_mul(2).min(PAST);
        let start = KEPT.saturating_sub(samples);
        for (sound, filter) in self.sounds.iter_mut().zip(&mut self.filters).take(count) {
            let past = sound.own.get(KEPT - PAST - ORDER..KEPT).unwrap_or_default();
            if is_first {
                *filter = shape(past.get(ORDER..).unwrap_or_default());
            }
            // (What the filter would have to be given to make the sound.)
            let mut given = [0.0f32; PAST];
            let given = given.get_mut(..length).unwrap_or_default();
            let from = PAST.saturating_sub(length);
            for (to, own) in
                given.iter_mut().zip(past.get(from..).unwrap_or_default().windows(ORDER + 1))
            {
                let Some((now, before)) = own.split_last() else { continue };
                *to = now + dot(before.iter().rev().zip(&*filter));
            }
            let half = length >> 1;
            let (old, new) = given.split_at_checked(half).unwrap_or_default();
            let square = |own: &[f32]| 1.0 + dot(own.iter().zip(own));
            let (old, new) = (square(old), square(new));
            let decay = (new.min(old) / old).sqrt();
            sound.pass(samples);
            let mut loud = fade * decay;
            let (mut at, mut squares) = (0usize, 0.0f32);
            let period = given.get(length.saturating_sub(lag)..).unwrap_or_default();
            let end = samples.saturating_add(OVERLAP);
            for place in 0..end {
                if at >= lag {
                    at = at.saturating_sub(lag);
                    loud *= decay;
                }
                if let Some(to) = sound.own.get_mut(start.saturating_add(place)) {
                    *to = loud * period.get(at).copied().unwrap_or(0.0);
                }
                let before = start.saturating_sub(lag).saturating_add(at);
                let before = sound.own.get(before).copied().unwrap_or(0.0);
                squares += before * before;
                at = at.saturating_add(1);
            }
            let made = sound.own.get_mut(start.saturating_sub(ORDER)..).unwrap_or_default();
            for at in 0..end {
                let own = made.get_mut(at..at.saturating_add(ORDER + 1)).unwrap_or_default();
                let Some((now, before)) = own.split_last_mut() else { continue };
                *now -= dot(before.iter().rev().zip(&*filter));
            }
            quieten(made.get_mut(ORDER..).unwrap_or_default(), squares);
        }
    }

    /// The pitch of the last sound.
    fn find(&self, count: usize) -> usize {
        let mut own = [0.0f32; HALVED];
        for sound in self.sounds.iter().take(count) {
            let get = |at: usize| sound.own.get(at).copied().unwrap_or(0.0);
            for (to, at) in own.iter_mut().zip((0..KEPT).step_by(2)) {
                let before = if at == 0 { 0.0 } else { get(at.saturating_sub(1)) };
                *to += 0.25 * (before + get(at.saturating_add(1))) + 0.5 * get(at);
            }
        }
        flatten(&mut own);
        // (First of every fourth, and then near both that fit best.)
        let mut fourth = [0.0f32; HALVED / 2];
        for (to, own) in fourth.iter_mut().zip(own.iter().step_by(2)) {
            *to = *own;
        }
        let far = (LONGEST - SHORTEST) / 4;
        let mut fits = [0.0f32; (LONGEST - SHORTEST) / 2];
        let now = fourth.get(LONGEST / 4..).unwrap_or_default();
        for (at, to) in (0..far).zip(&mut fits) {
            *to = dot(now.iter().zip(fourth.get(at..).unwrap_or_default()));
        }
        let near = best(fits.get(..far).unwrap_or_default(), &fourth, now.len());
        let now = own.get(LONGEST / 2..).unwrap_or_default();
        for (at, to) in (0..usize::MAX).zip(&mut fits) {
            let is_near = near.iter().any(|own| own.saturating_mul(2).abs_diff(at) <= 2);
            *to = if is_near {
                dot(now.iter().zip(own.get(at..).unwrap_or_default())).max(-1.0)
            } else {
                0.0
            };
        }
        let [own, _] = best(&fits, &own, now.len());
        let twice = own.saturating_mul(2);
        let mut far = twice;
        if let Some([a, b, c]) =
            own.checked_sub(1).and_then(|at| fits.get(at..own.saturating_add(2)))
        {
            if c - a > 0.7 * (b - a) {
                far = twice.saturating_sub(1);
            } else if a - c > 0.7 * (b - c) {
                far = twice.saturating_add(1);
            }
        }
        LONGEST.saturating_sub(far)
    }
}

/// The sum of products.
fn dot<'a>(pairs: impl Iterator<Item = (&'a f32, &'a f32)>) -> f32 {
    pairs.fold(0.0, |all, (one, two)| all + one * two)
}

/// Which two places fit best, for how loud the sound is there.
fn best(fits: &[f32], sound: &[f32], count: usize) -> [usize; 2] {
    let square = |at: usize| sound.get(at).map_or(0.0, |own| own * own);
    let mut loud = (0..count).fold(1.0f32, |all, at| all + square(at));
    let (mut first, mut second) = ((-1.0f32, 0.0f32, 0usize), (-1.0f32, 0.0f32, 1usize));
    for (at, fit) in (0..usize::MAX).zip(fits) {
        if *fit > 0.0 {
            // (Smaller, so that no square is too large.)
            let own = fit * 1e-12;
            let own = own * own;
            if own * second.1 > second.0 * loud {
                if own * first.1 > first.0 * loud {
                    second = first;
                    first = (own, loud, at);
                } else {
                    second = (own, loud, at);
                }
            }
        }
        loud = (loud + square(at.saturating_add(count)) - square(at)).max(1.0);
    }
    [first.2, second.2]
}

/// How samples are like those so many before, for 0 to `N` less 1.
fn alike<const N: usize>(own: &[f32], narrow: f32) -> [f32; N] {
    let mut all = [0.0f32; N];
    for (at, to) in (0..N).zip(&mut all) {
        *to = dot(own.iter().zip(own.get(at..).unwrap_or_default()));
        // (A little more of the first, and less of the others: then the filter's peaks are wider.)
        let far = narrow * f32::from(u16::try_from(at).unwrap_or(0));
        *to -= *to * far * far;
    }
    all[0] *= 1.0001;
    all
}

/// The filter that foretells the sound best (by Levinson and Durbin), upside down.
fn foretell<const N: usize>(alike: &[f32]) -> [f32; N] {
    let mut own = [0.0f32; N];
    let first = alike.first().copied().unwrap_or(0.0);
    if first <= 1e-10 {
        return own;
    }
    let mut left = first;
    for at in 0..N {
        let next = alike.get(at.saturating_add(1)).copied().unwrap_or(0.0);
        let before = alike.get(1..=at).unwrap_or_default();
        let sum = next + dot(own.iter().zip(before.iter().rev()));
        let part = -(sum / left);
        let mut old = own;
        let old = old.get_mut(..at).unwrap_or_default();
        old.reverse();
        for (to, old) in own.iter_mut().zip(&*old) {
            *to += part * old;
        }
        if let Some(to) = own.get_mut(at) {
            *to = part;
        }
        left -= part * part * left;
        if left <= 0.001 * first {
            break;
        }
    }
    own
}

/// The filter that foretells the last sound.
fn shape(past: &[f32]) -> [f32; ORDER] {
    let mut own = [0.0f32; PAST];
    for (to, own) in own.iter_mut().zip(past) {
        *to = *own;
    }
    for (to, window) in own.iter_mut().zip(&WINDOW) {
        *to *= window;
    }
    for (to, window) in own.iter_mut().rev().zip(&WINDOW) {
        *to *= window;
    }
    foretell(&alike::<{ ORDER + 1 }>(&own, 0.008))
}

/// Makes all of the spectrum about as loud, for a pitch to be found.
fn flatten(own: &mut [f32; HALVED]) {
    let mut filter = foretell::<4>(&alike::<5>(own, 0.008));
    let mut less = 1.0f32;
    for own in &mut filter {
        less *= 0.9;
        *own *= less;
    }
    let [a, b, c, d] = filter;
    let taps = [a + 0.8, b + 0.8 * a, c + 0.8 * b, d + 0.8 * c, 0.8 * d];
    let mut before = [0.0f32; 5];
    for own in own {
        let now = *own;
        *own += dot(before.iter().zip(&taps));
        before.rotate_right(1);
        before[0] = now;
    }
}

/// Makes what was made no louder than what it was made of: and nothing, if it is much louder, as then something went wrong.
fn quieten(own: &mut [f32], squares: f32) {
    let made = dot(own.iter().zip(&*own));
    // (Also where it is no number.)
    let is_well = squares > 0.2 * made;
    if !is_well {
        own.fill(0.0);
    } else if squares < made {
        let by = ((squares + 1.0) / (made + 1.0)).sqrt();
        let windows = WINDOW.iter().copied().chain(std::iter::repeat(1.0));
        for (own, window) in own.iter_mut().zip(windows) {
            *own *= 1.0 - window * (1.0 - by);
        }
    }
}
