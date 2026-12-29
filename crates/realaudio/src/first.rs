//! `RealAudio` 1, "14.4": 20 bytes for 160 samples of speech, 8,000 a second. Four parts each have an echo of the sound before and two shapes, which
//! a filter makes sound of. All of it is whole numbers, and what they lose is part of the format; so are its overflows.

use crate::first_numbers::{
    ENERGY, FIRST_SHAPES, FIRST_SIZES, GAINS, SECOND_SHAPES, SECOND_SIZES, TURNS,
};
use std::mem::replace;

/// Bytes of a frame.
pub(crate) const SIZE: usize = 20;
/// Coefficients of a filter.
const ORDER: usize = 10;
/// Samples of a part.
const PART: usize = 40;
/// Samples of a frame.
const LONG: usize = 4 * PART;
/// Samples before a part that an echo can reach.
const HELD: usize = 146;
/// An echo is so much older than its number says; there is none for 0.
const LEAST: usize = 19;
/// Bits that tell each part of the filter.
const BITS: [u32; ORDER] = [6, 5, 5, 4, 4, 3, 3, 3, 3, 2];
/// What stands for 1 where a filter is told: parts of 2 to the 12th.
const ONE: i32 = 1 << 12;
/// The same for what is divided by such a number.
const ONES: i32 = 1 << 24;
/// What is added so that the filter's sums are made whole upwards.
const UP: i32 = ONE - 1;
/// A sample out of the filter is a fourth of what is heard.
const HEARD: i32 = 4;

/// Reads numbers; the first bit of a byte is its highest.
struct Bits<'a> {
    own: std::slice::Iter<'a, u8>,
    held: u32,
    count: u32,
}

impl Bits<'_> {
    /// The next so many, 8 at the most.
    fn take(&mut self, count: u32) -> usize {
        if self.count < count {
            let next = self.own.next().copied().unwrap_or(0);
            self.held = self.held.wrapping_shl(8) | u32::from(next);
            self.count = self.count.wrapping_add(8);
        }
        self.count = self.count.wrapping_sub(count);
        let own = self.held.wrapping_shr(self.count) & 1u32.wrapping_shl(count).wrapping_sub(1);
        usize::try_from(own).unwrap_or(0)
    }
}

/// A product in parts of 4,096.
fn by(one: i32, two: i32) -> i32 {
    one.wrapping_mul(two).wrapping_shr(12)
}

/// 4,096 times the square root, as exact as 12 bits of what it is of.
fn root(mut own: u32) -> u32 {
    let mut moved = 2u32;
    while own >= 1 << 12 {
        moved = moved.wrapping_add(1);
        own = own.wrapping_shr(2);
    }
    own.wrapping_shl(20).isqrt().wrapping_shl(moved)
}

/// The coefficients of a filter that turns back so much in each of its parts.
fn filter(turns: &[i32; ORDER]) -> [i32; ORDER] {
    let mut own = [0i32; ORDER];
    for (count, turn) in (0..ORDER).zip(turns) {
        let last = own;
        for (to, other) in own.iter_mut().zip(last.iter().take(count).rev()) {
            *to = to.wrapping_add(by(*turn, *other));
        }
        if let Some(to) = own.get_mut(count) {
            *to = turn.wrapping_mul(16);
        }
    }
    own.map(|own| own.wrapping_shr(4))
}

/// The other way. `None` if the filter's sound would grow for ever, or could.
fn turns(filter: &[i32; ORDER]) -> Option<[i32; ORDER]> {
    let mut left = *filter;
    let mut own = [0i32; ORDER];
    for (count, to) in (0..ORDER).zip(&mut own).rev() {
        let turn = left.get(count).copied()?;
        (-ONE..ONE).contains(&turn).then_some(())?;
        *to = turn;
        let rest = ONE.wrapping_sub(by(turn, turn));
        let factor = ONES.checked_div(if rest == 0 { -2 } else { rest })?;
        let last = left;
        for (to, other) in left.iter_mut().zip(last.iter().take(count).rev()) {
            *to = by(to.wrapping_sub(by(turn, *other)), factor);
        }
    }
    Some(own)
}

/// How loud the sound must be before such a filter so that it is as loud after it as is meant, in parts of 1,024.
fn before(turns: &[i32; ORDER]) -> u32 {
    let (mut own, mut moved) = (1u32 << 16, 10u32);
    for turn in turns {
        let rest = ONES.wrapping_sub(turn.wrapping_mul(*turn)).wrapping_shr(12);
        own = rest.cast_unsigned().wrapping_mul(own).wrapping_shr(12);
        if own == 0 {
            return 0;
        }
        while own < 1 << 14 {
            moved = moved.wrapping_add(1);
            own = own.wrapping_shl(2);
        }
    }
    root(own).wrapping_shr(moved)
}

/// As the numbers of a filter are when it is used: of 16 bits. (Only of filters that no encoder tells do they lose something.)
fn cut(own: [i32; ORDER]) -> [i32; ORDER] {
    own.map(short)
}

fn short(own: i32) -> i32 {
    #[expect(clippy::as_conversions, clippy::cast_possible_truncation, reason = "its low half")]
    let own = own as i16;
    own.into()
}

/// A filter, and how loud the sound is to be before it.
#[derive(Clone, Copy, Debug, Default)]
struct Tone {
    filter: [i32; ORDER],
    loud: u32,
}

impl Tone {
    /// For so loud a frame.
    fn at(&self, energy: u32) -> (Self, u32) {
        (*self, self.loud.wrapping_mul(energy).wrapping_shr(10))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct First {
    /// How loud the last frame was.
    energy: u32,
    tone: Tone,
    /// What went into the filter, the newest last.
    held: [i32; HELD],
    /// What came out of it, the newest first.
    past: [i32; ORDER],
    own: [f32; LONG],
}

impl First {
    pub(crate) fn new() -> Self {
        Self {
            energy: 0,
            tone: Tone::default(),
            held: [0; HELD],
            past: [0; ORDER],
            own: [0.0; LONG],
        }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new();
    }

    /// The sound of a frame. False if some of it is not what it was.
    pub(crate) fn frame(&mut self, frame: &[u8]) -> (&[f32], bool) {
        self.own.fill(0.0);
        if frame.len() != SIZE {
            return (&self.own, false);
        }
        let mut bits = Bits { own: frame.iter(), held: 0, count: 0 };
        let mut told = [0i32; ORDER];
        let mut from = 0usize;
        for (to, count) in told.iter_mut().zip(BITS) {
            let at = from.wrapping_add(bits.take(count));
            *to = TURNS.get(at).copied().unwrap_or(0);
            from = from.wrapping_add(1usize.wrapping_shl(count));
        }
        let new = Tone { filter: filter(&told), loud: before(&told) };
        let energy = ENERGY.get(bits.take(5)).copied().unwrap_or(0);
        let old = replace(&mut self.tone, new);
        let old_energy = replace(&mut self.energy, energy);
        // (Three parts have something of both filters. If that is none, the one or the other is taken.)
        let mixed = |parts: i32, other: &Tone, energy: u32| {
            let mut filter = [0i32; ORDER];
            for (to, (new, old)) in filter.iter_mut().zip(new.filter.iter().zip(&old.filter)) {
                let all = parts.wrapping_mul(*new);
                let all = all.wrapping_add(4i32.wrapping_sub(parts).wrapping_mul(*old));
                *to = short(all.wrapping_shr(2));
            }
            let own = turns(&filter).map(|turns| Tone { filter, loud: before(&turns) });
            own.unwrap_or(*other).at(energy)
        };
        let louder = if energy <= old_energy { &old } else { &new };
        let middle = root(energy.wrapping_mul(old_energy)).wrapping_shr(12);
        let tones = [
            mixed(1, &old, old_energy),
            mixed(2, louder, middle),
            mixed(3, &new, energy),
            new.at(energy),
        ];
        let mut is_good = true;
        for (number, (tone, loud)) in (0..4usize).zip(tones) {
            let own = self.part(&mut bits, &cut(tone.filter), loud);
            is_good &= own.is_some();
            let to = self.own.iter_mut().skip(number.wrapping_mul(PART));
            for (to, own) in to.zip(own.unwrap_or([0; PART])) {
                let own = own.wrapping_mul(HEARD).clamp(i16::MIN.into(), i16::MAX.into());
                *to = f32::from(i16::try_from(own).unwrap_or(0)) / 32768.0;
            }
        }
        (&self.own, is_good)
    }

    /// The sound of a part. `None` if there was too much of it: then what comes after it begins anew.
    fn part(
        &mut self,
        bits: &mut Bits<'_>,
        filter: &[i32; ORDER],
        loud: u32,
    ) -> Option<[i32; PART]> {
        let lag = bits.take(7);
        let [echo_gain, first_gain, second_gain, moved] =
            GAINS.get(bits.take(8)).copied().unwrap_or_default();
        let (first, first_size) = shape(&FIRST_SHAPES, &FIRST_SIZES, bits.take(7));
        let (second, second_size) = shape(&SECOND_SHAPES, &SECOND_SIZES, bits.take(7));
        let mut echo = [0i32; PART];
        if lag > 0 {
            // (One that is shorter than a part is repeated.)
            let from = HELD.wrapping_sub(LEAST).wrapping_sub(lag);
            for (to, own) in echo.iter_mut().zip(self.held.iter().skip(from).cycle()) {
                *to = *own;
            }
        }
        let power = echo.iter().fold(0i32, |all, own| all.wrapping_add(own.wrapping_mul(*own)));
        let echo_size =
            (1u32 << 29).checked_div(root(power.cast_unsigned()).wrapping_shr(8)).unwrap_or(0);
        let gain = |own: u32, size: u32, down: u32| {
            let size = size.wrapping_mul(loud).wrapping_shr(down);
            own.wrapping_mul(size).wrapping_shr(moved).cast_signed()
        };
        let echo_gain = gain(echo_gain, echo_size, 12);
        let first_gain = gain(first_gain, first_size, 8);
        let second_gain = gain(second_gain, second_size, 8);
        let last = self.held;
        for (to, own) in self.held.iter_mut().zip(last.iter().skip(PART)) {
            *to = *own;
        }
        let mut own = [0i32; PART];
        let all = own.iter_mut().zip(self.held.iter_mut().skip(HELD - PART));
        let mut is_whole = true;
        for ((to, held), (echo, (first, second))) in all.zip(echo.iter().zip(first.zip(second))) {
            let new = echo.wrapping_mul(echo_gain);
            let new = new.wrapping_add(first.wrapping_mul(first_gain));
            let new = new.wrapping_add(second.wrapping_mul(second_gain));
            *held = short(new.wrapping_shr(12));
            if is_whole {
                let sum = self.past.iter().zip(filter);
                let sum = sum.fold(UP, |all, (own, by)| all.wrapping_sub(own.wrapping_mul(*by)));
                let mut new = sum.wrapping_shr(12).wrapping_add(*held);
                is_whole = short(new) == new;
                *to = new;
                for past in &mut self.past {
                    new = replace(past, new);
                }
            }
        }
        if !is_whole {
            self.past = [0; ORDER];
        }
        is_whole.then_some(own)
    }
}

/// A shape, and how loud it is to be made. The second half of the numbers has those of the first upside down.
fn shape<'a>(
    shapes: &'a [[i8; PART]; 64],
    sizes: &[u32; 64],
    number: usize,
) -> (impl Iterator<Item = i32> + 'a, u32) {
    let (number, way) = if number < 64 { (number, 1) } else { (127usize.wrapping_sub(number), -1) };
    let own = shapes.get(number).unwrap_or(&[0; PART]);
    let size = sizes.get(number).copied().unwrap_or(0);
    (own.iter().map(move |own| i32::from(*own).wrapping_mul(way)), size)
}
