//! `ATRAC3plus`, the sound of Sony's later players: 2048 samples of 16 bands of 128 lines, for one channel or two that are told together. Tones are apart, bands have
//! gains that change within a frame, and what the lines leave out is filled with noise.

mod gains;
#[cfg(test)]
mod made;
mod read;
mod tables;
mod tones;

use crate::OutOfMemory;
use crate::bits::Bits;
use crate::wave::{Waves, single};
use gains::Gains;
use read::Lines;
use std::f64::consts::PI;
use tones::{Tones, Turns};

/// Samples of a channel in a frame, and its lines.
pub(crate) const SAMPLES: usize = 2048;
/// Bands, and samples of each.
const BANDS: usize = 16;
const BAND: usize = 128;
/// The most units, each of which has lines with words of one length.
const UNITS: usize = 32;
/// How many steps of 16 samples the filter goes back, but for the newest.
const BACK: usize = 23;
/// Where noise begins is told by this much of a number: one of four.
const NOISE_BEGINS: usize = 0x3FC;
/// The last of its numbers.
const NOISE_LAST: usize = 0x3FF;

/// What a unit begins with: one channel, or two.
const ONE: u16 = 0;
const TWO: u16 = 1;
/// What comes after the last.
const END: u16 = 3;
/// Which kinds of units follow each other, by the number of channels.
const UNITS_OF: [&[usize]; 9] =
    [&[], &[1], &[2], &[2, 1], &[2, 1, 1], &[], &[2, 1, 2, 1], &[2, 1, 2, 1, 1], &[2, 1, 2, 2, 1]];
/// Where the channel for low sounds is, if there is one: it is told last.
const LOW: usize = 3;

/// What all channels need.
#[derive(Clone, Debug)]
pub(crate) struct Tables {
    waves: Waves<BAND>,
    /// How a band begins: it ends the same way, backwards. The first is slow, the second steep.
    slopes: [[f32; BAND]; 2],
    turns: Turns,
    /// What each band adds to the filter's 16 numbers of a step.
    bands: [[f32; BANDS]; BANDS],
    /// What each step back adds to 16 samples.
    taps: [[f32; BANDS]; BACK + 1],
}

impl Tables {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let (mut slow, mut steep) = ([0.0; BAND], [1.0; BAND]);
        for (to, at) in slow.iter_mut().zip(0u16..128) {
            *to = single(((f64::from(at) + 0.5) * PI / 256.0).sin());
        }
        // (Silent for a quarter, and over half of it to be whole.)
        let rising = (0u16..64).map(|at| single(((f64::from(at) + 0.5) * PI / 128.0).sin()));
        for (to, own) in steep.iter_mut().zip([0.0; 32].into_iter().chain(rising)) {
            *to = own;
        }
        let mut bands = [[0.0; BANDS]; BANDS];
        for (own, band) in bands.iter_mut().zip(0u16..16) {
            let sign = if band & 1 == 0 { 1.0 } else { -1.0 };
            for (to, at) in own.iter_mut().zip(0u16..16) {
                let turn = (f64::from(at) + 0.5) * (f64::from(band) + 0.5) * PI / 16.0;
                *to = single(turn.sin() * sign);
            }
        }
        // (The second half is the first backwards, but that every other half of 16 has the other sign.)
        let mut taps = [[0.0; BANDS]; BACK + 1];
        let (first, second) = taps.split_at_mut(12);
        for (to, own) in first.iter_mut().zip(&tables::TAPS) {
            *to = own.map(|own| own / 32768.0);
        }
        for ((to, own), back) in second.iter_mut().zip(first.iter().rev()).zip(0u8..16) {
            for ((to, own), at) in to.iter_mut().zip(own.iter().rev()).zip(0u8..16) {
                let is_same = (back & 1 != 0) == (at >= 8);
                *to = if is_same { *own } else { -own };
            }
        }
        Ok(Self { waves: Waves::new()?, slopes: [slow, steep], turns: Turns::new()?, bands, taps })
    }
}

/// What a frame has of one or two channels, but for its lines: the next frame needs it too.
#[derive(Clone, Copy, Debug)]
struct Frame {
    /// Whether bands end with the steep slope.
    is_steep: [[bool; BANDS]; 2],
    gains: [[Gains; BANDS]; 2],
    tones: Tones,
}

impl Frame {
    /// Nothing told.
    const NEW: Self =
        Self { is_steep: [[false; BANDS]; 2], gains: [[Gains::NEW; BANDS]; 2], tones: Tones::NEW };
}

/// What a channel keeps of its sound.
#[derive(Clone, Debug)]
struct Side {
    /// The second halves of the last frame's bands.
    last: [[f32; BAND]; BANDS],
    /// The filter's last steps, the oldest one first.
    past: [[f32; BANDS]; BACK],
}

impl Side {
    const NEW: Self = Self { last: [[0.0; BAND]; BANDS], past: [[0.0; BANDS]; BACK] };
}

/// One channel, or two that are told together.
#[derive(Clone, Debug)]
pub(crate) struct Unit {
    channels: usize,
    before: Frame,
    sides: Vec<Side>,
}

/// The units of so many channels.
pub(crate) fn units(channels: usize) -> Result<Option<Vec<Unit>>, OutOfMemory> {
    let kinds = UNITS_OF.get(channels).copied().unwrap_or_default();
    if kinds.is_empty() {
        return Ok(None);
    }
    let mut all = Vec::new();
    all.try_reserve_exact(kinds.len()).map_err(|_unavailable| OutOfMemory)?;
    for channels in kinds {
        let sides = crate::many(*channels, &Side::NEW)?;
        all.push(Unit { channels: *channels, before: Frame::NEW, sides });
    }
    Ok(Some(all))
}

/// Where a channel is among those of a file, by its number in a frame.
fn place(number: usize, channels: usize) -> usize {
    if channels < 6 || number < LOW {
        number
    } else if number.wrapping_add(1) == channels {
        LOW
    } else {
        number.wrapping_add(1)
    }
}

/// The sound of a frame of all channels, and whether all was well with it.
pub(crate) fn frame(
    tables: &Tables,
    units: &mut [Unit],
    data: &[u8],
    channels: usize,
    sound: &mut [f32],
) -> bool {
    let mut bits = Bits::new(data);
    let mut is_good = !data.is_empty() && !bits.flag();
    let mut number = 0usize;
    for unit in units {
        // (After one that makes no sense nobody knows where the next one is.)
        is_good = is_good && bits.read(2) == if unit.channels > 1 { TWO } else { ONE };
        let mut own = [[0f32; SAMPLES]; 2];
        is_good = unit.frame(tables, is_good.then_some(&mut bits), &mut own);
        for own in own.iter().take(unit.channels) {
            crate::put(sound, channels, place(number, channels), own);
            number = number.wrapping_add(1);
        }
    }
    is_good && bits.read(2) == END && !bits.is_over()
}

impl Unit {
    /// As if nothing had been heard.
    pub(crate) fn reset(&mut self) {
        self.before = Frame::NEW;
        self.sides.fill(Side::NEW);
    }

    /// The sound of a frame, and whether it makes sense: if not, or if there is none, it is silent, and what comes before ends in it.
    fn frame(
        &mut self,
        tables: &Tables,
        bits: Option<&mut Bits<'_>>,
        to: &mut [[f32; SAMPLES]; 2],
    ) -> bool {
        let read = bits.and_then(|bits| self.read(bits, to));
        let is_good = read.is_some();
        let (mut now, bands) = read.unwrap_or_else(|| {
            to.as_flattened_mut().fill(0.0);
            (Frame::NEW, BANDS)
        });
        for ((side, to), channel) in self.sides.iter_mut().zip(to).zip(0..2usize) {
            side.bands(tables, (&self.before, &mut now), (channel, bands), to);
            side.join(tables, to);
        }
        self.before = now;
        is_good
    }

    /// Reads a frame, its lines as loud as they are, and how many bands it has.
    fn read(&self, bits: &mut Bits<'_>, lines: &mut [[f32; SAMPLES]; 2]) -> Option<(Frame, usize)> {
        let told = Lines::read(bits, self.channels, lines)?;
        let (bands, used) = (read::bands(told.units), read::bands(told.used));
        let mut own = Frame::NEW;
        let mut is_swapped = [false; BANDS];
        let mut is_turned = [false; BANDS];
        let is_pair = self.channels > 1;
        if is_pair {
            is_swapped = read::flags(bits, used);
            is_turned = read::flags(bits, used);
        }
        for to in own.is_steep.iter_mut().take(self.channels) {
            *to = read::flags(bits, bands);
        }
        let [one, two] = &mut own.gains;
        *one = gains::read(bits, None)?;
        if is_pair {
            *two = gains::read(bits, Some(one))?;
        }
        own.tones = Tones::read(bits, self.channels)?;
        // (Noise for all of a frame, by its loudness and its kind. No file is known to have it.)
        if bits.flag() {
            bits.read(8);
        }
        if bits.is_over() {
            return None;
        }
        self.sound(&told, &own, &is_swapped, lines);
        let [one, two] = lines;
        let all = one.as_chunks_mut::<BAND>().0.iter_mut().zip(two.as_chunks_mut::<BAND>().0);
        for ((one, two), (is_swapped, is_turned)) in all.zip(is_swapped.iter().zip(&is_turned)) {
            if *is_swapped {
                one.swap_with_slice(two);
            }
            if *is_turned {
                for own in two {
                    *own = -*own;
                }
            }
        }
        Some((own, bands))
    }

    /// Makes lines as loud as they are, and adds noise.
    fn sound(
        &self,
        told: &Lines,
        now: &Frame,
        is_swapped: &[bool; BANDS],
        lines: &mut [[f32; SAMPLES]; 2],
    ) {
        // (Where noise begins is as good as by lot: the sum of all levels.)
        let sum = |own: &read::Told| {
            own.levels.iter().fold(0usize, |all, own| all.wrapping_add((*own).into()))
        };
        let [one, two] = &told.told;
        let begins = sum(one).wrapping_add(sum(two));
        for ((own, lines), channel) in told.told.iter().zip(lines).zip(0..2usize) {
            for ((word, level), unit) in own.words.iter().zip(&own.levels).zip(0..told.used) {
                let size = usize::from(*word);
                if size == 0 {
                    continue;
                }
                let (from, long) = read::place(unit);
                let band = from / BAND;
                let by = tables::STEPS.get(size).copied().unwrap_or(0.0)
                    * single(((f64::from(*level) - 15.0) / 3.0).exp2());
                // (What two sides have is told for where the lines go.)
                let is_other = is_swapped.get(band).copied().unwrap_or(false);
                let whose = if is_other { channel ^ 1 } else { channel };
                let noise = if unit < 2 { 0.0 } else { self.noise(told, now, (whose, band)) };
                let noise = noise * by / f32::from(1u8.wrapping_shl((*word).into()));
                let start = begins.wrapping_add(band.wrapping_mul(BAND)) & NOISE_BEGINS;
                let Some(to) = lines.get_mut(from..from.wrapping_add(long)) else { continue };
                if noise > 0.0 {
                    let all = (0..long).map(|at| {
                        let own = tables::NOISE.get(start.wrapping_add(at) & NOISE_LAST);
                        f32::from(own.copied().unwrap_or(0)) / 32768.0
                    });
                    for (to, own) in to.iter_mut().zip(all) {
                        *to = *to * by + own * noise;
                    }
                } else {
                    for own in to {
                        *own *= by;
                    }
                }
            }
        }
    }

    /// How loud the noise of a band is, next to its lines: less where gains make it louder.
    fn noise(&self, told: &Lines, now: &Frame, (side, band): (usize, usize)) -> f32 {
        let number = told.told.get(side).and_then(|own| own.noise.get(read::group(band)));
        let own = number.and_then(|own| tables::NOISE_LEVELS.get(usize::from(*own)));
        let of = |frame: &Frame| frame.gains.get(side).and_then(|own| own.get(band)).copied();
        let (now, before) = (of(now).unwrap_or(Gains::NEW), of(&self.before).unwrap_or(Gains::NEW));
        let up = |level: u8| i16::from(gains::EVEN).wrapping_sub(level.into());
        let first = now.all().next().map_or(0, |own| up(own.level));
        let olds = before.all().map(|own| first.wrapping_add(up(own.level)));
        let most = now.all().map(|own| up(own.level)).chain(olds).fold(0, i16::max);
        f32::from(own.copied().unwrap_or(0)) / 32.0 * (-f32::from(most)).exp2()
    }
}

impl Side {
    /// Makes the sound of bands from their lines, in place.
    fn bands(
        &mut self,
        tables: &Tables,
        (before, now): (&Frame, &mut Frame),
        (channel, bands): (usize, usize),
        to: &mut [f32; SAMPLES],
    ) {
        for ((to, last), band) in
            to.as_chunks_mut::<BAND>().0.iter_mut().zip(&mut self.last).zip(0..BANDS)
        {
            // (Bands that a frame does not have at all are cut off.)
            if band >= bands {
                to.fill(0.0);
                last.fill(0.0);
                now.tones.silence(channel, band);
                continue;
            }
            let middle = if band & 1 != 0 {
                tables.waves.middle(to.iter().rev())
            } else {
                tables.waves.middle(to.iter())
            };
            let slope = |frame: &Frame| {
                let own = frame.is_steep.get(channel).and_then(|own| own.get(band));
                let [slow, steep] = &tables.slopes;
                if own.copied().unwrap_or(false) { steep } else { slow }
            };
            let gains = |frame: &Frame| {
                frame
                    .gains
                    .get(channel)
                    .and_then(|own| own.get(band))
                    .copied()
                    .unwrap_or(Gains::NEW)
            };
            // (The first half is made as loud as the next frame begins, and all of the last frame then as it says.)
            let by = gains(now).all().next().map_or(1.0, |own| gains::loud(own.level));
            let (first, second) = middle.split_at(BAND / 2);
            let begins = first.iter().rev().map(|own| -own).chain(first.iter().copied());
            for (((to, own), last), slope) in
                to.iter_mut().zip(begins).zip(last.iter()).zip(slope(before))
            {
                *to = own * slope * by + last;
            }
            let ends = second.iter().chain(second.iter().rev());
            for ((to, own), slope) in last.iter_mut().zip(ends).zip(slope(now).iter().rev()) {
                *to = own * slope;
            }
            gains::follow(&gains(before), to);
            tables.turns.add(&before.tones, &mut now.tones, (channel, band), to);
        }
    }

    /// Joins the bands, in place.
    fn join(&mut self, tables: &Tables, to: &mut [f32; SAMPLES]) {
        let mut steps = [[0f32; BANDS]; BACK + BAND];
        let (past, news) = steps.split_at_mut(BACK);
        for (to, own) in past.iter_mut().zip(&self.past) {
            *to = *own;
        }
        for (own, turn) in to.as_chunks::<BAND>().0.iter().zip(&tables.bands) {
            if own.iter().any(|own| *own != 0.0) {
                for (to, own) in news.iter_mut().zip(own) {
                    for (to, turn) in to.iter_mut().zip(turn) {
                        *to += own * turn;
                    }
                }
            }
        }
        for (to, steps) in to.as_chunks_mut::<BANDS>().0.iter_mut().zip(steps.windows(BACK + 1)) {
            *to = [0.0; BANDS];
            // (Every other step gives its second half, there and back, and those between their first, back and there.)
            for ((own, taps), at) in steps.iter().rev().zip(&tables.taps).zip(0..=BACK) {
                let (low, high) = own.split_at(BANDS / 2);
                if at & 1 == 0 {
                    for ((to, own), tap) in
                        to.iter_mut().zip(high.iter().chain(high.iter().rev())).zip(taps)
                    {
                        *to += own * tap;
                    }
                } else {
                    for ((to, own), tap) in to.iter_mut().zip(low.iter().rev().chain(low)).zip(taps)
                    {
                        *to += own * tap;
                    }
                }
            }
        }
        for (to, own) in self.past.iter_mut().zip(steps.iter().skip(BAND)) {
            *to = *own;
        }
    }
}
