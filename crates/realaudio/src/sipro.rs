//! Sipro's sound of speech: pulses, an echo of the sound before, and a filter that is told as lines. Three kinds have 8,000 samples a second and are here;
//! that with 16,000 is in `sipro_wide.rs`, and what both need is here as well.

use crate::sipro_numbers::{GAINS, LINES_1, LINES_2, LINES_3, LINES_4, LINES_5, MEAN};
use crate::{LOUDEST, narrow};
use std::f64::consts::PI;
use std::mem::{replace, swap};

/// Coefficients of a filter.
const ORDER: usize = 10;
/// Those of them that are lines.
const LINES: usize = ORDER - 1;
/// Samples of a part of a frame.
const PART: usize = 48;
/// Samples of the longest packet: two frames of five parts.
const LONG: usize = 2 * 5 * PART;
/// Samples before a part that an echo can reach: 144, and ten for what lies between two samples.
const PAST: usize = 154;
/// Those with the part.
const HELD: usize = PAST + PART;
/// Samples to each side of a place between two.
const AROUND: usize = 10;
/// How much of what the frame before had is added to its lines.
const KEEP: f64 = 0.33;
/// The least from one line to the next.
pub(crate) const GAP: f64 = 0.0125 * PI;
/// The last coefficient is told in a measure of its own: this is what it would have for 1.
const LAST: f64 = PI / 6.153_848;
/// The most that it has in that measure.
const LAST_MOST: f64 = 1.3 * PI;
/// How loud the last four parts were, the oldest first: what each counts for the next.
const EXPECT: [f64; 4] = [0.2, 0.334, 0.504, 0.691];
/// That of parts before the first, in decibels.
pub(crate) const BEFORE: f64 = -14.0;
/// How loud pulses are if nothing is expected, in decibels.
const LOUD: f64 = 34.0;
/// The unit of sound, a part of 2 to the 15th, in decibels: 300 times the logarithm of 2.
pub(crate) const UNIT: f64 = 90.308_998_699_194_35;
/// Of a shape without any loudness, so that nothing is divided by 0.
pub(crate) const FAINT: f64 = 0.01;
/// From here on an echo is loud: the slowest kind has other pulses after one.
const ECHO: f64 = 0.8;
/// Each pulse becomes a shape, of the filter with coefficients that are smaller by this, once more than the one before: above the line, and below it.
const SHAPE: [f64; 2] = [0.55, 0.7];
/// The slowest kind's filters after the sound, in the same way.
const AFTER: [f64; 2] = [0.5, 0.75];
/// And what it takes away of the sample before.
const TILT: f64 = 0.4;
/// How much of its loudness stays from one sample to the next.
const STEADY: f64 = 0.9;
/// What takes away the lowest tones: of the last two samples that came out of it, of what goes in, and of the last two of those.
const HIGH: [f64; 5] = [1.933_073_52, -0.935_891_986, 0.939_805_806, -1.999_97, 1.0];
/// Between samples: what those around count for a third of a sample further each, from the middle on, in parts of 2 to the 15th. They are ITU-T G.729's.
#[rustfmt::skip]
const THIRDS: [f64; 31] = [
    29443.0, 25207.0, 14701.0, 3143.0, -4402.0, -5850.0, -2783.0, 1211.0, 3130.0, 2259.0, 0.0, -1652.0, -1666.0, -464.0, 756.0, 1099.0, 550.0, -245.0,
    -634.0, -451.0, 0.0, 308.0, 296.0, 78.0, -120.0, -165.0, -79.0, 34.0, 91.0, 70.0, 0.0,
];
/// The unit of those.
const THIRDS_UNIT: f64 = 1.0 / 32768.0;

/// Reads numbers; the first bit of a byte is its lowest.
pub(crate) struct Bits<'a> {
    own: std::slice::Iter<'a, u8>,
    held: u32,
    count: u32,
}

impl<'a> Bits<'a> {
    pub(crate) fn new(own: &'a [u8]) -> Self {
        Self { own: own.iter(), held: 0, count: 0 }
    }

    /// The next so many, 16 at the most. After the end there are zeros.
    pub(crate) fn take(&mut self, count: u32) -> usize {
        while self.count < count {
            let next = u32::from(self.own.next().copied().unwrap_or(0));
            self.held |= next.wrapping_shl(self.count);
            self.count = self.count.wrapping_add(8);
        }
        let own = self.held & 1u32.wrapping_shl(count).wrapping_sub(1);
        self.held = self.held.wrapping_shr(count);
        self.count = self.count.wrapping_sub(count);
        usize::try_from(own).unwrap_or(0)
    }
}

/// The first half, and the middle, of the product of 1 - 2 cos(w) z + z² for each second line.
pub(crate) fn half<'a>(lines: impl Iterator<Item = &'a f64>) -> [f64; 9] {
    let mut own = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    for line in lines.step_by(2) {
        let (mut last, mut older) = (0.0, 0.0);
        for to in &mut own {
            let now = *to;
            *to = now - 2.0 * line * last + older;
            (older, last) = (last, now);
        }
    }
    own
}

/// The coefficients of the lines' cosines, of which the last is the last coefficient.
fn filter(lines: &[f64; ORDER]) -> [f64; ORDER] {
    let [first @ .., last] = lines;
    let (even, odd) = (half(first.iter()), half(first.iter().skip(1)));
    let mut own = [*last; ORDER];
    let [front @ .., _] = &mut own;
    let mut to = front.iter_mut();
    let before = [0.0].iter().chain(&odd);
    // (From both ends; the one in the middle has no other.)
    for (even, (odd, older)) in even.iter().skip(1).zip(odd.iter().skip(1).zip(before)) {
        let (even, odd) = (even * (1.0 + last), (odd - older) * (1.0 - last));
        let Some(low) = to.next() else { break };
        if let Some(high) = to.next_back() {
            *high = 0.5 * (even - odd);
            *low = f64::midpoint(even, odd);
        } else {
            *low = 0.5 * even;
        }
    }
    own
}

/// Puts the newest first; the oldest goes.
fn push(past: &mut [f64], mut new: f64) {
    for own in past {
        swap(own, &mut new);
    }
}

/// Sends sound through a filter; what came out of it last is `past`, the newest first.
pub(crate) fn sound<const O: usize>(filter: &[f64; O], past: &mut [f64; O], own: &mut [f64]) {
    for own in own {
        *own = filter.iter().zip(&*past).fold(*own, |all, (own, past)| all - own * past);
        push(past, *own);
    }
}

/// The same with each coefficient smaller by so much, once more than the one before.
pub(crate) fn faded<const O: usize>(filter: &[f64; O], by: f64) -> [f64; O] {
    let mut all = 1.0;
    filter.map(|own| {
        all *= by;
        own * all
    })
}

/// Makes a part, which is the end of `held`, of the sound so many thirds of a sample before it.
pub(crate) fn echo<const P: usize>(held: &mut [f64], thirds: usize, taps: &[f64; 31], unit: f64) {
    let whole = thirds.wrapping_add(2) / 3;
    let place = thirds.wrapping_add(2) % 3;
    // (What each sample around counts: those after the place, and those before it.)
    let after = taps.iter().skip(place.wrapping_add(1)).step_by(3);
    let before = taps.iter().skip(2usize.wrapping_sub(place)).step_by(3);
    let mut all = [0.0; 2 * AROUND];
    let (low, high) = all.split_at_mut(AROUND);
    for (to, own) in low.iter_mut().rev().zip(before).chain(high.iter_mut().zip(after)) {
        *to = *own;
    }
    let start = held.len().wrapping_sub(P);
    let from = start.wrapping_sub(whole).wrapping_sub(AROUND - 1);
    for number in 0..P {
        let around = held.get(from.wrapping_add(number)..).unwrap_or(&[]);
        let own = around.iter().zip(&all).fold(0.0, |sum, (own, by)| sum + own * by);
        if let Some(to) = held.get_mut(start.wrapping_add(number)) {
            *to = own * unit;
        }
    }
}

/// Lets the oldest part go: the next is made in the place of the last.
pub(crate) fn move_on<const H: usize>(held: &mut [f64; H], part: usize) {
    let last = *held;
    for (to, own) in held.iter_mut().zip(last.iter().skip(part)) {
        *to = *own;
    }
}

/// Decibels as a factor.
pub(crate) fn factor(loud: f64) -> f64 {
    10f64.powf(loud / 20.0)
}

pub(crate) fn power(own: &[f64]) -> f64 {
    own.iter().fold(0.0, |all, own| all + own * own)
}

/// The three kinds, by how many bytes a packet has.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Speed {
    /// Two frames of five parts in 37 bytes: 5,000 bits a second.
    Slow,
    /// Two of three in 29: 6,500.
    Middle,
    /// One of three in 19: 8,500.
    Fast,
}

/// What a filter after the sound remembers.
#[derive(Clone, Debug)]
struct After {
    first: [f64; ORDER],
    /// The last sample before what was taken away.
    tilt: f64,
    second: [f64; ORDER],
    /// That of the sound without all this, which says how loud it is to be.
    clean: [f64; ORDER],
    loud: f64,
}

#[derive(Clone, Debug)]
pub(crate) struct Narrow {
    speed: Speed,
    /// What the last frame's lines had without what was before it.
    near: [f64; ORDER],
    /// The cosines of its lines.
    lines: [f64; ORDER],
    /// Pulses and echoes, the newest last.
    held: [f64; HELD],
    /// How much of the echo the last part had.
    echo: f64,
    expect: [f64; 4],
    /// How much the pulses are made fainter.
    calm: f64,
    past: [f64; ORDER],
    after: After,
    high: [f64; 2],
    own: [f32; LONG],
}

impl Narrow {
    /// `None` if there is no kind that has packets of so many bytes.
    pub(crate) fn new(size: usize) -> Option<Self> {
        let speed = match size {
            37 => Speed::Slow,
            29 => Speed::Middle,
            19 => Speed::Fast,
            _ => return None,
        };
        let mut angle = 0.0;
        Some(Self {
            speed,
            near: [0.0; ORDER],
            // (All as far from each other: no filter at all.)
            lines: [(); ORDER].map(|()| {
                angle += PI / 11.0;
                f64::cos(angle)
            }),
            held: [0.0; HELD],
            echo: 0.0,
            expect: [BEFORE; 4],
            calm: 0.0,
            past: [0.0; ORDER],
            after: After {
                first: [0.0; ORDER],
                tilt: 0.0,
                second: [0.0; ORDER],
                clean: [0.0; ORDER],
                loud: 0.0,
            },
            high: [0.0; 2],
            own: [0.0; LONG],
        })
    }

    fn size(&self) -> usize {
        match self.speed {
            Speed::Slow => 37,
            Speed::Middle => 29,
            Speed::Fast => 19,
        }
    }

    pub(crate) fn reset(&mut self) {
        if let Some(new) = Self::new(self.size()) {
            *self = new;
        }
    }

    /// The sound of a packet. False if some of it is not what it was.
    pub(crate) fn frame(&mut self, packet: &[u8]) -> (&[f32], bool) {
        let (frames, parts) = match self.speed {
            Speed::Slow => (2usize, 5usize),
            Speed::Middle => (2, 3),
            Speed::Fast => (1, 3),
        };
        let long = frames.wrapping_mul(parts).wrapping_mul(PART);
        let mut own = [0.0; LONG];
        let is_whole = packet.len() == self.size();
        if is_whole {
            let mut bits = Bits::new(packet);
            for own in own.chunks_mut(parts.wrapping_mul(PART).max(1)).take(frames) {
                self.one(&mut bits, own);
            }
        }
        for (to, own) in self.own.iter_mut().zip(&own) {
            *to = narrow(*own);
        }
        // (No encoder makes sound that grows beyond all measure. What comes after it is not to suffer.)
        let is_good = self.own.iter().all(|own| own.abs() < LOUDEST);
        if !is_good {
            self.reset();
        }
        (self.own.get(..long).unwrap_or(&[]), is_whole && is_good)
    }

    /// A frame's lines, as cosines.
    fn told(&mut self, bits: &mut Bits<'_>) -> [f64; ORDER] {
        let pairs = [
            LINES_1.get(bits.take(6)),
            LINES_2.get(bits.take(7)),
            LINES_3.get(bits.take(7)),
            LINES_4.get(bits.take(7)),
            LINES_5.get(bits.take(5)),
        ];
        let mut own = [0.0; ORDER];
        for (to, pair) in own.as_chunks_mut::<2>().0.iter_mut().zip(pairs) {
            *to = pair.copied().unwrap_or_default();
        }
        let before = replace(&mut self.near, own);
        for ((to, before), mean) in own.iter_mut().zip(&before).zip(&MEAN) {
            *to += before * KEEP + mean;
        }
        let [lines @ .., last] = &mut own;
        let mut sorted = [f64::INFINITY; LINES];
        for line in &*lines {
            let mut line = *line;
            for own in &mut sorted {
                if line < *own {
                    swap(own, &mut line);
                }
            }
        }
        let mut before = 0.0f64;
        for (to, line) in lines.iter_mut().zip(sorted) {
            before = line.max(before + GAP);
            *to = before.cos();
        }
        *last = last.min(LAST_MOST) / LAST;
        own
    }

    /// Where a part has its pulses, and which way they go.
    fn pulses(&self, bits: &mut Bits<'_>) -> [(usize, f64); 6] {
        let mut own = [(PART, 0.0); 6];
        let way = |is_down: bool| if is_down { -1.0 } else { 1.0 };
        match self.speed {
            Speed::Middle => {
                for (to, track) in own.iter_mut().zip(0..3usize) {
                    let told = bits.take(5);
                    *to = ((told & 15).wrapping_mul(3).wrapping_add(track), way(told > 15));
                }
            }
            Speed::Fast => {
                for ([first, second], track) in own.as_chunks_mut::<2>().0.iter_mut().zip(0..3usize)
                {
                    let told = bits.take(9);
                    let place = |own: usize| (own & 15).wrapping_mul(3).wrapping_add(track);
                    let (one, two, is_down) =
                        (place(told.wrapping_shr(4)), place(told), told > 255);
                    // (Their order says whether they go the same way.)
                    *first = (one, way(is_down));
                    *second = (two, way(is_down != (two < one)));
                }
            }
            Speed::Slow if self.echo < ECHO => {
                let told = bits.take(10);
                let off = if told > 511 { 2 } else { 0usize };
                let places = [told, told.wrapping_shr(3), told.wrapping_shr(6)];
                for ((to, own), least) in own.iter_mut().zip(places).zip([4usize, 2, 0]) {
                    let place = (own & 7).wrapping_mul(6).wrapping_add(least);
                    *to = (place, way(place.wrapping_add(off) & 3 > 0));
                }
            }
            Speed::Slow => {
                let told = bits.take(10);
                let (track, is_down) = (told.wrapping_shr(8) & 1, told > 511);
                let place = |own: usize| (own & 15).wrapping_mul(3).wrapping_add(track);
                let [first, second, ..] = &mut own;
                *first = (place(told.wrapping_shr(4)), way(is_down));
                *second = (place(told).wrapping_add(1), way(!is_down));
            }
        }
        own
    }

    /// One frame.
    fn one(&mut self, bits: &mut Bits<'_>, own: &mut [f64]) {
        let lines = self.told(bits);
        let before = replace(&mut self.lines, lines);
        let is_slow = self.speed == Speed::Slow;
        let parts = if is_slow { 5.0 } else { 3.0 };
        let (mut at, mut lag) = (0.5 / parts, 0usize);
        let mut wanted = [0.0; 5];
        for ((part, number), wanted) in
            own.as_chunks_mut::<PART>().0.iter_mut().zip(0..5usize).zip(&mut wanted)
        {
            let mut mixed = before;
            for (to, new) in mixed.iter_mut().zip(&lines) {
                *to += (new - *to) * at;
            }
            at += 1.0 / parts;
            let filter = filter(&mixed);
            // (Every second echo at the most is told whole: in the others, how far it is from the last such one.)
            let thirds = if number == 0 || is_slow && number == 2 {
                let told = bits.take(8);
                let own = if told < 197 {
                    told.wrapping_add(58)
                } else {
                    told.wrapping_mul(3).wrapping_sub(336)
                };
                lag = own.wrapping_add(1) / 3;
                own
            } else {
                let least = lag.saturating_sub(5).clamp(20, 134);
                least.wrapping_mul(3).wrapping_add(bits.take(5)).wrapping_sub(2)
            };
            self.part(bits, &filter, thirds, part);
            if is_slow {
                *wanted = self.after(&filter, part);
            }
            sound(&filter, &mut self.past, part);
        }
        if is_slow {
            for (part, wanted) in own.as_chunks_mut::<PART>().0.iter_mut().zip(wanted) {
                let is = power(part);
                let by = if is > 0.0 { (wanted / is).sqrt() } else { 1.0 };
                for own in part {
                    self.after.loud = STEADY * self.after.loud + (1.0 - STEADY) * by;
                    *own *= self.after.loud;
                }
            }
        }
        let [one, two, new, old, older] = HIGH;
        for own in own {
            let [last, before] = self.high;
            let now = new * *own + one * last + two * before;
            *own = now + old * last + older * before;
            self.high = [now, last];
        }
    }

    /// The pulses and the echo of a part, with fainter pulses as it is to be heard, and as it is in what is held.
    fn part(
        &mut self,
        bits: &mut Bits<'_>,
        filter: &[f64; ORDER],
        thirds: usize,
        own: &mut [f64; PART],
    ) {
        move_on(&mut self.held, PART);
        echo::<PART>(&mut self.held, thirds, &THIRDS, THIRDS_UNIT);
        let mut shape = [0.0; PART];
        let [above, below] = SHAPE;
        for (to, own) in shape.iter_mut().zip([1.0].into_iter().chain(faded(filter, above))) {
            *to = own;
        }
        sound(&faded(filter, below), &mut [0.0; ORDER], &mut shape);
        // (Each comes again after the echo's time.)
        let sharp = if self.speed == Speed::Slow { 0.85 } else { 0.8 };
        let lag = thirds.wrapping_add(1) / 3;
        for number in lag..PART {
            let own = shape.get(number.wrapping_sub(lag)).copied().unwrap_or(0.0);
            if let Some(to) = shape.get_mut(number) {
                *to += sharp * own;
            }
        }
        let mut pulses = [0.0; PART];
        for (place, way) in self.pulses(bits) {
            for (to, own) in pulses.iter_mut().skip(place).zip(&shape) {
                *to += way * own;
            }
        }
        let [echo, gain] = GAINS.get(bits.take(7)).copied().unwrap_or_default();
        self.echo = echo;
        let expect = self.expect.iter().zip(&EXPECT).fold(LOUD, |all, (own, by)| all + own * by);
        let mean = (FAINT + power(&pulses)) / 48.0;
        let gain_now = gain * factor(expect - UNIT) / mean.sqrt();
        let [_, second, third, last] = self.expect;
        self.expect = [second, third, last, 20.0 * gain.log10()];
        // (Where there is much echo the pulses are made fainter, and that not at once.)
        let calm = (0.5 * echo * echo).min(0.4);
        self.calm = (0.7 * self.calm + 0.3 * calm).min(calm);
        for ((held, pulse), to) in self.held.iter_mut().skip(PAST).zip(&pulses).zip(own) {
            *held = echo * *held + gain_now * pulse;
            *to = *held - self.calm * gain_now * pulse;
        }
    }

    /// What the slowest kind does before its filter; and how loud the part is without.
    fn after(&mut self, filter: &[f64; ORDER], own: &mut [f64; PART]) -> f64 {
        let own_after = &mut self.after;
        let [second, first] = AFTER;
        sound(&faded(filter, first), &mut own_after.first, own);
        let second = faded(filter, second);
        for own in own {
            let now = *own - TILT * replace(&mut own_after.tilt, *own);
            let past = second.iter().zip(&own_after.second);
            *own = past.fold(now, |all, (own, past)| all + own * past);
            push(&mut own_after.second, now);
        }
        let mut clean = [0.0; PART];
        for (to, own) in clean.iter_mut().zip(self.held.iter().skip(PAST)) {
            *to = *own;
        }
        sound(filter, &mut own_after.clean, &mut clean);
        power(&clean)
    }
}
