//! `RealAudio` 2, "28.8": ITU-T G.728 with frames of 160 samples. Only shapes of five samples are told, and how loud they are; the filters that make sound
//! of them are found from the sound before, as the encoder did. Numbers in parentheses are blocks of the Recommendation.

use crate::backward_numbers::{LOUD, SHAPES, SOUND};
use crate::{LOUDEST, narrow};

/// Bytes of a frame.
pub(crate) const SIZE: usize = 38;
/// Samples of a frame.
pub(crate) const LONG: usize = VECTORS * FIVE;
/// Shapes of a frame.
const VECTORS: usize = 32;
/// Samples of a shape.
const FIVE: usize = 5;
/// The filters are made anew after so many shapes, first after half of them.
const CYCLE: usize = 8;
/// Coefficients of the filter of sound: G.728 has 50.
const ORDER: usize = 36;
/// And of that of loudness.
const FEW: usize = 10;
/// Samples that the first is made of: those that are new, those that count by their own number, and as many before them as it has coefficients.
const HEARD: usize = CYCLE * FIVE + SOUND.len() - 1 + ORDER;
/// The same for the second.
const FELT: usize = CYCLE + LOUD.len() - 1 + FEW;
/// So much of what is older is left after each cycle.
const LEFT: f64 = 0.5625;
/// How loud a shape is: of the bits, the third is its sign.
const GAINS: [f64; 4] = [0.515_625, 0.902_343_75, 1.579_101_562_5, 2.763_427_734_375];
/// Where loudness is counted from, in decibels.
const MEAN: f64 = 32.0;
/// The loudest that is expected.
const MOST: f64 = 60.0;
/// The loudness of the faintest sound that counts, of five samples, where the largest has 1.
const FAINT: f64 = 5.0 / 16_777_216.0;
/// The unit of shapes and that of sound together: parts of 2,048, and of 4,096.
const UNIT: f64 = 1.0 / 8_388_608.0;
/// Noise that is thought to be there, as a filter would else be too sure.
const NOISE: f64 = 257.0 / 256.0;
/// Each coefficient of sound is made smaller by this, once more than the one before.
const FADE: f64 = 253.0 / 256.0;
/// And each of loudness.
const FADE_LOUD: f64 = 29.0 / 32.0;

/// How a filter is found: `N` numbers of the past, `O` coefficients.
#[derive(Clone, Debug)]
struct Filter<const N: usize, const O: usize> {
    /// The latest numbers, the newest last.
    past: [f64; N],
    /// How much each of those counts.
    window: [f64; N],
    /// What is left of all older ones: how like the sound is to itself so many samples earlier.
    older: [f64; O],
    /// And of the sound itself.
    whole: f64,
    /// Coefficients, for the newest number first.
    own: [f64; O],
    fades: [f64; O],
}

impl<const N: usize, const O: usize> Filter<N, O> {
    /// By the numbers that count as is told, the newest first; from the last of them on it falls, to `LEFT` as a square after `cycle` numbers.
    fn new(told: &[u16], cycle: f64, fade: f64) -> Self {
        let mut window = [0.0; N];
        let fall = LEFT.powf(0.5 / cycle);
        let (mut told, mut last) = (told.iter(), 0.0);
        for to in window.iter_mut().rev() {
            last = told.next().map_or(last * fall, |own| f64::from(*own) / 32_768.0);
            *to = last;
        }
        let (mut fades, mut own) = ([0.0; O], 1.0);
        for to in &mut fades {
            own *= fade;
            *to = own;
        }
        Self { past: [0.0; N], window, older: [0.0; O], whole: 0.0, own: [0.0; O], fades }
    }

    /// What is to come by what was.
    #[inline]
    fn next(&self) -> f64 {
        self.past.iter().rev().zip(&self.own).fold(0.0, |all, (past, own)| all - past * own)
    }

    #[inline]
    fn push(&mut self, own: f64) {
        let mut last = own;
        for to in self.past.iter_mut().rev() {
            std::mem::swap(to, &mut last);
        }
    }

    /// Makes the coefficients anew, after `cycle` new numbers (36 to 38, 49 to 51).
    fn find(&mut self, cycle: usize) {
        let mut seen = [0.0; N];
        for ((to, past), window) in seen.iter_mut().zip(&self.past).zip(&self.window) {
            *to = past * window;
        }
        // (Those that will be older next time are kept as sums: they come after the first `O`, which only are looked back to.)
        let like = |from: usize, to: usize, by: usize| {
            let own = seen.iter().skip(from).take(to);
            let before = seen.iter().skip(from.saturating_sub(by));
            own.zip(before).fold(0.0, |all, (own, before)| all + own * before)
        };
        let rest = O.saturating_add(cycle);
        self.whole = self.whole * LEFT + like(O, cycle, 0);
        let whole = (self.whole + like(rest, N, 0)) * NOISE;
        let mut all = [0.0; O];
        for ((to, older), by) in all.iter_mut().zip(&mut self.older).zip(1..=O) {
            *older = *older * LEFT + like(O, cycle, by);
            *to = *older + like(rest, N, by);
        }
        if let Some(own) = solve(whole, &all) {
            for ((to, own), fade) in self.own.iter_mut().zip(own).zip(&self.fades) {
                *to = own * fade;
            }
        }
    }
}

/// Levinson's and Durbin's way from likeness to coefficients. `None` if there are none that are sure not to grow.
fn solve<const O: usize>(whole: f64, like: &[f64; O]) -> Option<[f64; O]> {
    let (mut own, mut left) = ([0.0f64; O], whole);
    (like.last().copied()? != 0.0).then_some(())?;
    for (count, like_now) in (0..O).zip(like) {
        (left > 0.0).then_some(())?;
        let known = own.iter().take(count);
        // (The likeness to what is one sample further with each coefficient less.)
        let before = like.iter().take(count).rev();
        let by = known.zip(before).fold(-like_now, |all, (own, like)| all - own * like) / left;
        left *= 1.0 - by * by;
        let last = own;
        let turned = last.iter().take(count).rev();
        for (to, turned) in own.iter_mut().zip(turned) {
            *to += by * turned;
        }
        *own.get_mut(count)? = by;
    }
    (left >= 0.0).then_some(own)
}

#[derive(Clone, Debug)]
pub(crate) struct Backward {
    sound: Filter<HEARD, ORDER>,
    /// How much louder than `MEAN` the shapes were.
    loud: Filter<FELT, FEW>,
    own: [f32; LONG],
}

impl Backward {
    pub(crate) fn new() -> Self {
        Self {
            sound: Filter::new(&SOUND, 40.0, FADE),
            loud: Filter::new(&LOUD, 8.0, FADE_LOUD),
            own: [0.0; LONG],
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new();
    }

    /// The sound of a frame. False if some of it is not what it was.
    pub(crate) fn frame(&mut self, frame: &[u8]) -> (&[f32], bool) {
        let Some(frame) = frame.first_chunk::<SIZE>() else {
            self.own.fill(0.0);
            return (&self.own, false);
        };
        let (mut at, mut is_good) = (0usize, true);
        // (The first bit of a byte is its lowest.)
        let mut read = |bits: u32| {
            let mut two = [0u8; 2];
            for (to, own) in two.iter_mut().zip(frame.iter().skip(at.wrapping_shr(3))) {
                *to = *own;
            }
            let own = u16::from_le_bytes(two).wrapping_shr(u32::try_from(at & 7).unwrap_or(0));
            at = at.wrapping_add(usize::try_from(bits).unwrap_or(0));
            usize::from(own & 1u16.wrapping_shl(bits).wrapping_sub(1))
        };
        for (number, to) in (0..VECTORS).zip(self.own.as_chunks_mut::<FIVE>().0) {
            let gain = read(3);
            let size = GAINS.get(gain & 3).copied().unwrap_or(0.0);
            let size = if gain > 3 { -size } else { size };
            let shape = SHAPES.get(read(if number & 1 == 0 { 6 } else { 7 })).unwrap_or(&[0; FIVE]);
            // (46 to 48.)
            let loud = (MEAN + self.loud.next()).clamp(0.0, MOST);
            let size = 10f64.powf(loud / 20.0) * size * UNIT;
            let mut all = 0.0;
            for (to, own) in to.iter_mut().zip(shape) {
                let own = f64::from(*own) * size;
                all += own * own;
                let own = own + self.sound.next();
                self.sound.push(own);
                *to = narrow(own);
            }
            self.loud.push(10.0 * (all.max(FAINT) / FAINT).log10() - MEAN);
            if number % CYCLE == CYCLE / 2 - 1 {
                self.sound.find(CYCLE * FIVE);
                self.loud.find(CYCLE);
            }
        }
        if self.own.iter().any(|own| own.is_nan() || own.abs() > LOUDEST) {
            // (No encoder made this. What comes after it is not to suffer.)
            self.reset();
            is_good = false;
        }
        (&self.own, is_good)
    }
}
