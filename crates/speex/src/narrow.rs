//! The sound up to 4000 Hz, which all streams have: 160 samples of a frame, in quarters.

use crate::bits::Bits;
use crate::filter::{Chance, TINY, between, fade, filter, lift, loud, real, scaled, send, single};
use crate::tables;
use crate::upper;

/// Samples of a quarter of a frame.
pub(crate) const PART: usize = 40;
/// The same of a frame.
pub(crate) const FRAME: usize = 4 * PART;
/// Lines of a frame.
const LINES: usize = 10;
/// How far back a voice is looked for: its pitch, in samples.
const LEAST: usize = 17;
/// The same at the most: what 7 bits add to the least.
const MOST: usize = 144;
/// Where a frame begins in what is kept: before it are two of the longest pitches, a quarter, and three samples on each side of two filters.
const START: usize = 2 * MOST + PART + 6;
/// What is kept, with as much after the frame as a filter looks ahead.
const KEPT: usize = START + FRAME + 6;
/// How near lines are to each other at the most.
const NEAR: f32 = 0.002;
/// The loudest that is taken over from before: it keeps damage from growing without end.
const LOUDEST: f32 = 32_000.0;

/// Why there is no frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The packet says that it has no more.
    Ended,
    /// There are not enough bits for one more.
    Short,
    /// It cannot be read.
    Damaged,
}

/// How a frame of some kind is written.
#[derive(Clone, Copy, Debug)]
struct Kind {
    /// The lines are finer, by 12 bits more.
    is_fine: bool,
    pitch: Pitch,
    /// How loud each quarter is, is told by so many bits.
    louder: u8,
    shapes: Shapes,
    /// How much of the pitch is made clearer at the end.
    clear: f32,
}

/// How much of what sound is taken over from before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pitch {
    /// One pitch and one gain for the frame.
    Frame,
    /// One pitch for the frame, and gains for each quarter.
    Gains,
    /// Both for each quarter, with 5 bits for gains.
    Few,
    /// The same with 7 bits.
    Many,
}

/// What is new in the sound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shapes {
    Noise,
    Twenty,
    TenOf16,
    TenOf32,
    Eight,
    FiveOf64,
    FiveOf256,
    /// Two of them, the second softer.
    Twice,
}

/// The kinds from 1 on. (0 is a frame of nothing.)
const KINDS: [Kind; 8] = [
    // 2150 bits a second: noise, and pulses.
    Kind { is_fine: false, pitch: Pitch::Frame, louder: 0, shapes: Shapes::Noise, clear: -1.0 },
    // 5950.
    Kind { is_fine: false, pitch: Pitch::Gains, louder: 0, shapes: Shapes::TenOf16, clear: 0.6 },
    // 8000.
    Kind { is_fine: false, pitch: Pitch::Few, louder: 1, shapes: Shapes::TenOf32, clear: 0.55 },
    // 11,000.
    Kind { is_fine: false, pitch: Pitch::Few, louder: 1, shapes: Shapes::Eight, clear: 0.45 },
    // 15,000.
    Kind { is_fine: true, pitch: Pitch::Many, louder: 3, shapes: Shapes::FiveOf64, clear: 0.25 },
    // 18,200.
    Kind { is_fine: true, pitch: Pitch::Many, louder: 3, shapes: Shapes::FiveOf256, clear: 0.15 },
    // 24,600.
    Kind { is_fine: true, pitch: Pitch::Many, louder: 3, shapes: Shapes::Twice, clear: 0.05 },
    // 3950, the last that was thought of.
    Kind { is_fine: false, pitch: Pitch::Frame, louder: 0, shapes: Shapes::Twenty, clear: 0.5 },
];

/// How loud a quarter is, of what its frame says, where one bit tells it.
const TWO_LOUDS: [f32; 2] = [0.70469, 1.05127];
/// The same where three bits do.
const EIGHT_LOUDS: [f32; 8] =
    [0.061_130, 0.163_546, 0.310_413, 0.428_220, 0.555_887, 0.719_055, 0.938_694, 1.326_874];
/// How much is left of the sound of frame after frame that is missing. After ten there is none.
const LEFT: [f32; 10] = [1.0, 0.961, 0.852, 0.698, 0.527, 0.368, 0.237, 0.141, 0.077, 0.039];

/// What a request asks for, by its number: so many bits.
const ASKED: [usize; 16] = [1, 1, 4, 4, 4, 4, 4, 4, 8, 8, 16, 16, 32, 32, 64, 64];
/// The request that says where a voice comes from, of a stream for two ears.
const SIDES: usize = 9;
/// How much of the sound both ears have, by two bits.
const SHARES: [f32; 4] = [0.25, 0.315, 0.397, 0.5];

/// The voice of the first kind: pulses, and what of them goes on into the next sample.
#[derive(Clone, Copy, Debug)]
struct Pulses {
    /// Samples until the next.
    next: usize,
    last: f32,
    noise: f32,
    mean: f32,
}

#[derive(Clone, Debug)]
pub(crate) struct Narrow {
    /// It is the lower part of a wide one.
    is_wide: bool,
    /// What the filter is given: that of the frame, and of some before.
    own: [f32; KEPT],
    chance: Chance,
    lines: [f32; LINES],
    /// What the frame before says nothing of.
    is_first: bool,
    /// Frames that were missing.
    lost: usize,
    pitch: usize,
    gain: f32,
    /// The gains of the last frames, and which one is the oldest.
    gains: ([f32; 3], usize),
    pulses: Pulses,
    /// Nobody speaks: what does not come is not missing.
    pub(crate) is_still: bool,
    filter: [f32; LINES],
    memory: [f32; LINES],
    lifted: [f32; 2],
    /// What the filter of each quarter leaves of the highest sounds.
    pub(crate) tops: [f32; 4],
    /// How much louder the left ear hears it than the right one, and how much both have.
    pub(crate) sides: (f32, f32),
}

impl Narrow {
    pub(crate) fn new(is_wide: bool) -> Self {
        Self {
            is_wide,
            own: [0.0; KEPT],
            chance: Chance::NEW,
            lines: [0.0; LINES],
            is_first: true,
            lost: 0,
            pitch: PART,
            gain: 0.0,
            gains: ([0.0; 3], 0),
            pulses: Pulses { next: 0, last: 0.0, noise: 0.0, mean: 0.0 },
            is_still: false,
            filter: [0.0; LINES],
            memory: [0.0; LINES],
            lifted: [0.0; 2],
            tops: [0.0; 4],
            sides: (1.0, 0.5),
        }
    }

    /// The samples from this place on.
    fn from<const N: usize>(&self, at: usize) -> [f32; N] {
        self.own.get(at..).and_then(|own| own.first_chunk()).copied().unwrap_or([0.0; N])
    }

    fn put(&mut self, at: usize, own: &[f32]) {
        for (to, own) in self.own.iter_mut().skip(at).zip(own) {
            *to = *own;
        }
    }

    /// How loud each quarter is.
    pub(crate) fn louds(&self) -> [f32; 4] {
        let own: [f32; FRAME] = self.from(START);
        let mut to = [0.0; 4];
        for (to, own) in to.iter_mut().zip(own.as_chunks::<PART>().0) {
            *to = loud(own);
        }
        to
    }

    /// What was a frame is before the next one now.
    fn turn(&mut self) {
        let rest: [f32; KEPT - FRAME] = self.from(FRAME);
        self.put(0, &rest);
    }

    /// The kind of the next frame: what is before it is read, or passed over.
    fn kind(&mut self, bits: &mut Bits<'_>) -> Result<usize, Stop> {
        loop {
            if bits.left() < 5 {
                return Err(Stop::Short);
            }
            // (Upper bands that nobody asked for: at most two.)
            let mut left = 2u8;
            while bits.flag() {
                left = left.checked_sub(1).ok_or(Stop::Damaged)?;
                let size = upper::SIZES.get(bits.get(3)).copied().flatten().ok_or(Stop::Damaged)?;
                bits.skip(size);
                if bits.left() < 5 {
                    return Err(Stop::Short);
                }
            }
            match bits.get(4) {
                own @ ..=8 => return Ok(own),
                13 => {
                    let size = bits.get(4).saturating_mul(8).saturating_add(5);
                    bits.skip(size);
                }
                14 => {
                    let asked = bits.get(4);
                    if asked == SIDES {
                        self.sides(bits);
                    } else {
                        bits.skip(ASKED.get(asked).copied().unwrap_or(0));
                    }
                }
                15 => return Err(Stop::Ended),
                _ => return Err(Stop::Damaged),
            }
        }
    }

    fn sides(&mut self, bits: &mut Bits<'_>) {
        let is_less = bits.flag();
        let own = 0.25 * f64::from(real(bits.get(5)));
        let share = SHARES.get(bits.get(2)).copied().unwrap_or(0.5);
        if !bits.is_over() {
            self.sides = (single(if is_less { -own } else { own }.exp()), share);
        }
    }

    /// Makes the sound of the next frame, and tells what is new in it.
    pub(crate) fn frame(
        &mut self,
        bits: &mut Bits<'_>,
        to: &mut [[f32; PART]; 4],
        new: &mut [[f32; PART]; 4],
    ) -> Result<(), Stop> {
        let number = self.kind(bits)?;
        *new = [[0.0; PART]; 4];
        let Some(kind) = number.checked_sub(1).and_then(|own| KINDS.get(own)) else {
            self.still(to);
            return Ok(());
        };
        self.turn();
        let lines = lines(bits, kind.is_fine);
        if self.lost > 0 {
            let far = self.lines.iter().zip(&lines).fold(0.0, |sum, (a, b)| sum + (a - b).abs());
            let by = single(0.6 * (-0.2 * f64::from(far)).exp());
            self.memory.iter_mut().for_each(|own| *own *= by);
        }
        if self.is_first || self.lost > 0 {
            self.lines = lines;
        }
        let is_one = matches!(kind.pitch, Pitch::Frame | Pitch::Gains);
        let pitch = if is_one { LEAST.saturating_add(bits.get(7)) } else { 0 };
        let gain =
            if kind.pitch == Pitch::Frame { scaled(0.066_667, real(bits.get(4))) } else { 0.0 };
        let all = single((f64::from(real(bits.get(5))) / 3.5).exp());
        if number == 1 {
            self.is_still = bits.get(4) == 15;
        } else {
            self.is_still = false;
        }
        let mut best = (PART, 0.0);
        let mut sum = 0.0;
        for ((at, before), new) in PLACES.into_iter().zip(new.iter_mut()) {
            self.put(at, &[0.0; PART]);
            let (old, pitch, gains) = if kind.pitch == Pitch::Frame {
                let gain = gain.min(0.99);
                (self.again(at, pitch, gain), pitch, [0.0, gain, 0.0])
            } else {
                self.taken(bits, kind.pitch, (at, before), pitch)
            };
            let one = one(&gains);
            sum += one;
            best = better(best, (pitch, one));
            let louder = match kind.louder {
                3 => EIGHT_LOUDS.get(bits.get(3)).copied().unwrap_or(0.0),
                1 => TWO_LOUDS.get(bits.get(1)).copied().unwrap_or(0.0),
                _ => 1.0,
            };
            let loud = louder * all;
            *new = self.shape(bits, kind.shapes).map(|own| own * loud);
            if kind.shapes == Shapes::Twice {
                let softer = 0.454_545 * loud;
                let more = shape(bits, &tables::FIVE_OF_64, 6);
                new.iter_mut().zip(more).for_each(|(to, own)| *to += own * softer);
            }
            let mut own = old;
            own.iter_mut().zip(new.iter()).for_each(|(to, new)| *to += new);
            if number == 1 {
                own = self.pulses.make(pitch, gain, all, new);
            }
            self.put(at, &own);
        }
        let mut sound: [f32; FRAME] = self.from(START - PART);
        if self.lost > 0 {
            // (As loud as the frame says that it is.)
            let mut own: [f32; FRAME] = self.from(START);
            let by = (all / (loud(&own) + 1.0)).min(2.0);
            for own in &mut own {
                *own *= by;
            }
            self.put(START, &own);
            sound = self.from(START - PART);
        } else if kind.clear > 0.0 {
            for (to, at) in
                sound.as_chunks_mut::<HALF>().0.iter_mut().zip([START - PART, START + PART])
            {
                *to = self.clear(at, best.0, kind.clear);
            }
        }
        self.speak(&lines, &sound, to);
        self.is_first = false;
        self.lost = 0;
        self.pitch = best.0;
        self.gain = 0.25 * sum;
        self.keep(self.gain);
        Ok(())
    }

    /// Sends a frame through the filter, which becomes that of its lines with each quarter.
    fn speak(&mut self, lines: &[f32; LINES], own: &[f32; FRAME], to: &mut [[f32; PART]; 4]) {
        let quarters = (0..4).zip(&mut self.tops);
        for ((quarter, top), (to, own)) in quarters.zip(to.iter_mut().zip(own.as_chunks().0)) {
            let next = filter(&between(&self.lines, lines, quarter, NEAR));
            let pairs = next.as_chunks::<2>().0;
            *top = pairs.iter().fold(1.0, |sum, [one, two]| sum + (two - one));
            *to = *own;
            send(to, &self.filter, &mut self.memory);
            self.filter = next;
        }
        lift(to.as_flattened_mut(), self.is_wide, &mut self.lifted);
        self.lines = *lines;
    }

    fn keep(&mut self, gain: f32) {
        let (gains, at) = &mut self.gains;
        if let Some(to) = gains.get_mut(*at) {
            *to = gain;
        }
        *at = at.saturating_add(1) % 3;
    }

    /// What is new, as loud as its shapes are.
    fn shape(&mut self, bits: &mut Bits<'_>, shapes: Shapes) -> [f32; PART] {
        match shapes {
            Shapes::Noise => {
                let mut to = [0.0; PART];
                for to in &mut to {
                    *to = self.chance.next(1.0);
                }
                to
            }
            Shapes::Twenty => shape(bits, &tables::TWENTY_OF_32, 5),
            Shapes::TenOf16 => shape(bits, &tables::TEN_OF_16, 4),
            Shapes::TenOf32 => shape(bits, &tables::TEN_OF_32, 5),
            Shapes::Eight => shape(bits, &tables::EIGHT_OF_128, 7),
            Shapes::FiveOf64 | Shapes::Twice => shape(bits, &tables::FIVE_OF_64, 6),
            Shapes::FiveOf256 => shape(bits, &tables::FIVE_OF_256, 8),
        }
    }

    /// The sound of a pitch before, and after that of itself.
    fn again(&mut self, at: usize, pitch: usize, gain: f32) -> [f32; PART] {
        let mut to = [0.0; PART];
        for (to, at) in to.iter_mut().zip(at..at.saturating_add(PART)) {
            *to = self.before(at, pitch) * gain;
            self.put(at, &[*to]);
        }
        to.map(sane)
    }

    fn before(&self, at: usize, back: usize) -> f32 {
        self.own.get(at.wrapping_sub(back)).copied().unwrap_or(0.0)
    }

    /// Three neighbours of the sound of a pitch before, that is told for the quarter; with it, and how much of each. `before` it are so many samples
    /// of its frame.
    fn taken(
        &self,
        bits: &mut Bits<'_>,
        kind: Pitch,
        (at, before): (usize, usize),
        pitch: usize,
    ) -> ([f32; PART], usize, [f32; 3]) {
        let pitch = if kind == Pitch::Gains { pitch } else { LEAST.saturating_add(bits.get(7)) };
        let row = if kind == Pitch::Many {
            tables::GAINS.get(bits.get(7))
        } else {
            tables::FEW_GAINS.get(bits.get(5))
        };
        let [first, second, third, _] = row.copied().unwrap_or([0; 4]);
        let mut gains = [first, second, third].map(|own| 0.015_625 * f32::from(own) + 0.5);
        if self.lost > 0 && pitch > before {
            // (Of sound that is made up there is not to be more than there was.)
            let most = if self.lost < 4 { self.gain } else { 0.5 * self.gain }.min(0.95);
            let one = one(&gains);
            if one > most {
                gains = gains.map(|own| most / one * own);
            }
        }
        let [first, second, third] = gains;
        let mut to = [0.0; PART];
        for (gain, back) in
            [(third, pitch.saturating_add(1)), (second, pitch), (first, pitch.saturating_sub(1))]
        {
            for (to, place) in to.iter_mut().zip(0..PART) {
                // (Where that is in this quarter, one pitch more. For the first pitches that does not reach to its end.)
                let twice = back.saturating_add(pitch);
                let own = if place < back {
                    self.before(at.saturating_add(place), back)
                } else if place < twice {
                    self.before(at.saturating_add(place), twice)
                } else {
                    0.0
                };
                *to += gain * own;
            }
        }
        (to.map(sane), pitch, gains)
    }

    /// Makes the pitch of half a frame clearer.
    fn clear(&self, at: usize, pitch: usize, by: f32) -> [f32; HALF] {
        let own: [f32; HALF] = self.from(at);
        let is_long = pitch > PART;
        let one = self.near(&own, at.wrapping_sub(pitch));
        let two = if is_long {
            self.near(&own, at.wrapping_sub(pitch.saturating_mul(2)))
        } else {
            self.near(&own, at.wrapping_add(pitch))
        };
        let root = |least: f32, own: f32| single(f64::from(least + own).sqrt());
        let loud_one = root(1000.0, product(&one, &one));
        let loud_two = root(1000.0, product(&two, &two));
        let loud_own = root(1.0, product(&own, &own));
        let same = |other: &[f32; HALF], loud: f32| {
            let same = product(other, &own).max(0.0);
            if same > loud * loud_own { 1.0 } else { same / loud_own / loud }
        };
        let (same_one, same_two) = (same(&one, loud_one), same(&two, loud_two));
        let least = single(0.4 * f64::from(by) + 0.07);
        let most = single(0.5 + 1.72 * (f64::from(least) - 0.07));
        let part = |same: f32| least / (1.0 - most * same * same).max(least);
        let (gain_one, gain_two) =
            (part(same_one) * (loud_own / loud_one), part(same_two) * (loud_own / loud_two));
        let (less, less_two) = if is_long { (0.7, 0.3) } else { (0.6, 0.6) };
        let (gain_one, gain_two) = (scaled(less, gain_one), scaled(less_two, gain_two));
        let mut to = own;
        for (to, (one, two)) in to.iter_mut().zip(one.iter().zip(&two)) {
            *to += gain_one * one + gain_two * two;
        }
        // (No louder than it was.)
        let new = loud(&to).max(1.0);
        let by = loud(&own).max(1.0).min(new) / new;
        to.map(|own| own * by)
    }

    /// What is most like these samples, of the seven places around this one and thirds between them.
    fn near(&self, own: &[f32; HALF], at: usize) -> [f32; HALF] {
        let mut like = [[0.0f32; 7]; 4];
        let [whole, thirds @ ..] = &mut like;
        for (to, more) in whole.iter_mut().zip(0..7usize) {
            *to = product(own, &self.from(at.wrapping_sub(3).wrapping_add(more)));
        }
        // (Beyond both ends there is nothing.)
        let mut wide = [0.0f32; 13];
        for (to, own) in wide.iter_mut().skip(3).zip(whole.iter()) {
            *to = *own;
        }
        for (to, third) in thirds.iter_mut().zip(&THIRDS) {
            for (to, own) in to.iter_mut().zip(wide.windows(7)) {
                *to = own.iter().zip(third).fold(0.0, |sum, (own, by)| sum + by * own);
            }
        }
        let mut best = (like[0][0], 0, 0);
        for (kind, row) in (0..4usize).zip(&like) {
            for (place, own) in (0..7usize).zip(row) {
                if *own > best.0 {
                    best = (*own, kind, place);
                }
            }
        }
        let from = at.wrapping_sub(3).wrapping_add(best.2);
        match best.1.checked_sub(1).and_then(|own| THIRDS.get(own)) {
            None => self.from(from),
            Some(third) => {
                let own: [f32; HALF + 6] = self.from(from.wrapping_sub(3));
                let mut to = [0.0; HALF];
                for (to, own) in to.iter_mut().zip(own.windows(7)) {
                    *to = own.iter().zip(third).fold(0.0, |sum, (own, by)| sum + own * by);
                }
                to
            }
        }
    }

    /// The sound of a frame that says that there is none: noise, and softer.
    pub(crate) fn still(&mut self, to: &mut [[f32; PART]; 4]) {
        self.turn();
        let mut soft = self.filter;
        fade(&mut soft, 0.93);
        let own: [f32; FRAME] = self.from(START);
        let loud = loud(&own);
        let own = own.map(|_| self.chance.next(loud));
        self.put(START, &own);
        self.is_first = true;
        for (to, own) in to.as_flattened_mut().iter_mut().zip(own) {
            *to = own;
        }
        send(to.as_flattened_mut(), &soft, &mut self.memory);
        self.lost = 0;
    }

    /// The sound of a frame that is missing.
    pub(crate) fn lost(&mut self, to: &mut [[f32; PART]; 4]) {
        if self.is_still {
            self.still(to);
            return;
        }
        let left = LEFT.get(self.lost).copied().unwrap_or(0.0);
        let [a, b, c] = self.gains.0;
        let middle = a.min(b).max(a.max(b).min(c));
        self.gain = self.gain.min(middle);
        let gain = left * self.gain.min(0.85) + TINY;
        let own: [f32; FRAME] = self.from(START);
        let noise = loud(&own) * (left * (1.0 - gain * gain));
        self.turn();
        let pitch = self.pitch.saturating_add_signed(whole(
            self.chance.next(real(self.lost.saturating_add(1).min(LEFT.len()))),
        ));
        let pitch = pitch.clamp(LEAST, MOST);
        for at in START..START + FRAME {
            let own = gain * (self.before(at, pitch) + TINY) + self.chance.next(noise);
            self.put(at, &[own]);
        }
        fade(&mut self.filter, 0.98);
        let own: [f32; FRAME] = self.from(START - PART);
        for (to, own) in to.as_flattened_mut().iter_mut().zip(own) {
            *to = own;
        }
        send(to.as_flattened_mut(), &self.filter, &mut self.memory);
        // (As in a narrow stream, in a wide one too.)
        lift(to.as_flattened_mut(), false, &mut self.lifted);
        self.is_first = false;
        self.lost = self.lost.saturating_add(1);
        self.keep(gain);
    }
}

/// Where the quarters of a frame begin, and how many samples of it are before each.
const PLACES: [(usize, usize); 4] =
    [(START, 0), (START + PART, PART), (START + 2 * PART, 2 * PART), (START + 3 * PART, 3 * PART)];
/// Half a frame.
const HALF: usize = 2 * PART;
/// What lies between samples, half way and a third or so to both sides: how much of each of seven.
const THIRDS: [[f32; 7]; 3] = [
    [-0.011_915, 0.046_995, -0.152_373, 0.614_108, 0.614_108, -0.152_373, 0.046_995],
    [-0.032_485_5, 0.085_976_8, -0.204_298_6, 0.964_029_7, 0.208_642, -0.030_205_4, -0.006_364_6],
    [-0.006_364_6, -0.030_205_4, 0.208_642, 0.964_029_7, -0.204_298_6, 0.085_976_8, -0.032_485_5],
];

/// To a whole number, toward 0.
#[expect(clippy::cast_possible_truncation, clippy::as_conversions, reason = "cut, as is meant")]
fn whole(own: f32) -> isize {
    own as isize
}

/// Never louder than [`LOUDEST`], and always a number.
fn sane(own: f32) -> f32 {
    if own.is_nan() { 0.0 } else { own.clamp(-LOUDEST, LOUDEST) }
}

/// How much is taken over in all.
fn one([first, second, third]: &[f32; 3]) -> f32 {
    let side = |own: f32| if own > 0.0 { own } else { -0.5 * own };
    second.abs() + side(*first) + side(*third)
}

/// The sum of products, by fours.
fn product(one: &[f32; HALF], two: &[f32; HALF]) -> f32 {
    let fours = one.as_chunks::<4>().0.iter().zip(two.as_chunks::<4>().0);
    fours.fold(0.0, |sum, ([a, b, c, d], [e, f, g, h])| sum + (a * e + b * f + c * g + d * h))
}

/// The pitch of a frame, and how much of it there is: that of a quarter, if it is better than the best before. A pitch that is a part of the other is
/// taken more easily.
fn better(best: (usize, f32), own: (usize, f32)) -> (usize, f32) {
    let is_times = |one: usize, two: usize| {
        [(2, 3), (3, 4), (4, 5)]
            .iter()
            .any(|(by, near)| two.saturating_mul(*by).abs_diff(one) < *near)
    };
    let is_part = is_times(best.0, own.0);
    let is_more = is_times(own.0, best.0);
    let is_better = own.1 > best.1 && !is_more
        || own.1 > scaled(0.6, best.1) && is_part
        || scaled(0.67, own.1) > best.1 && is_more;
    if is_better { (own.0, own.1.max(best.1)) } else { best }
}

/// The lines of a frame.
fn lines(bits: &mut Bits<'_>, is_fine: bool) -> [f32; LINES] {
    let mut to = [0.0; LINES];
    for (to, at) in to.iter_mut().zip(0..LINES) {
        *to = 0.25 * real(at) + 0.25;
    }
    upper::add(&mut to, &tables::LINES, bits, upper::BY_256);
    let (low, high) = to.split_at_mut(LINES / 2);
    upper::add(low, &tables::LOW, bits, upper::BY_512);
    if is_fine {
        upper::add(low, &tables::LOW_FINER, bits, BY_1024);
    }
    upper::add(high, &tables::HIGH, bits, upper::BY_512);
    if is_fine {
        upper::add(high, &tables::HIGH_FINER, bits, BY_1024);
    }
    to
}

/// A 1024th, as libspeex has it.
const BY_1024: f64 = 0.000_976_56;

/// Shapes of so many samples, one after the other, each by its number of so many bits.
pub(crate) fn shape<const N: usize>(
    bits: &mut Bits<'_>,
    rows: &[[i8; N]],
    size: u8,
) -> [f32; PART] {
    let mut to = [0.0; PART];
    for to in to.as_chunks_mut::<N>().0 {
        let row = rows.get(bits.get(size)).copied().unwrap_or([0; N]);
        *to = row.map(|own| 0.03125 * f32::from(own));
    }
    to
}

impl Pulses {
    /// A quarter of pulses, with as much noise as leaves room for them.
    fn make(&mut self, pitch: usize, gain: f32, loud: f32, new: &[f32; PART]) -> [f32; PART] {
        let part = (1.5 * (gain - 0.2)).clamp(0.0, 1.0);
        let high = single(f64::from(real(pitch.saturating_mul(2))).sqrt()) * (part * loud);
        let mut to = [0.0; PART];
        while let Some(to) = to.get_mut(self.next) {
            *to = high;
            self.next = self.next.saturating_add(pitch.max(1));
        }
        self.next = self.next.saturating_sub(PART);
        for (to, new) in to.iter_mut().zip(new) {
            let pulse = *to;
            let noise = (1.0 - 0.85 * part) * new - 0.15 * part * self.noise;
            let own = 0.7 * pulse + 0.3 * self.last + noise;
            (self.last, self.noise) = (pulse, *new);
            self.mean = 0.8 * self.mean + 0.2 * own;
            *to = own - self.mean;
        }
        to
    }
}
