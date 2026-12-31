//! Speech of USAC: the parts of a frame are sound as a voice makes it, or waves that a filter shapes (ISO/IEC 23003-3, 7.14 to 7.17).

use crate::OutOfMemory;
use crate::bits::Bits;
use crate::coder::{Coder, Two};
use crate::lattice::{ones, point};
use crate::lines::{self, Echo, Filter, Lines, ORDER};
use crate::numbers::SHORTS;
use crate::pulses::{self, PART, Pulses};
use crate::speech_numbers::{BETWEEN, GAINS, LOW};
use crate::transform::{Cosines, LONG, real, single};
use crate::unified::Lot;
use crate::window::slope;
use std::f64::consts::PI;

/// Quarters of a frame, of which each is a block, or some together are one.
const QUARTERS: usize = 4;
/// Parts of a quarter at the most.
const PARTS: usize = 4;
/// Samples of a frame that the sound of speech is late by at the most: half a frame but one part.
const LATE: usize = LONG / 2 - PART;
/// Samples of the longest time after which a voice repeats: that of 24,000 samples a second.
const LONGEST: usize = 411;
/// Samples that are needed around one to find what is between two of them.
const AROUND: usize = 17;
/// Samples of half a seam between two blocks at the most.
const SEAM: usize = LONG / SHORTS;
/// Samples a second of the sound that speech is stored of, at the least and at the most.
const RATES: std::ops::RangeInclusive<u32> = 6_000..=24_000;
/// How much of the sample before each is taken away before speech is stored.
const TILT: f32 = 0.68;
/// The loudest sample here, which is 1 outside.
const LOUDEST: f32 = 32_768.0;
/// Samples before and after one that what is low of a sound is made of.
const LOWS: usize = LOW.len() - 1;
/// What is added to a sum of squares, so that it isn't 0.
const LITTLE: f32 = 0.01;

/// Copies as many samples as both have.
fn copy(to: &mut [f32], from: &[f32]) {
    for (to, own) in to.iter_mut().zip(from) {
        *to = *own;
    }
}

/// Waves of a seam.
pub(crate) type Seam = [f32; SEAM];

/// Transforms and slopes of the blocks of speech.
#[derive(Clone, Debug)]
pub(crate) struct Tables {
    pub(crate) samples: usize,
    /// Samples a second.
    rate: u32,
    /// Of blocks of four quarters, two and one, and of the seams, the longer first.
    long: [Cosines; 3],
    seams: [Cosines; 2],
    /// The slopes of both seams.
    slopes: [Vec<f32>; 2],
    /// The cosines of a whole turn, in so many parts.
    around: Vec<f32>,
}

impl Tables {
    pub(crate) fn new(samples: usize, rate: u32) -> Result<Self, OutOfMemory> {
        let part = |own: u32| samples.wrapping_shr(own);
        let mut around = Vec::new();
        crate::grow(&mut around, part(2), 0.0)?;
        for (at, to) in (0..part(2)).zip(&mut around) {
            *to = single((2.0 * PI * real(at) / real(part(2))).cos());
        }
        Ok(Self {
            samples,
            rate,
            long: [Cosines::new(samples)?, Cosines::new(part(1))?, Cosines::new(part(2))?],
            seams: [Cosines::new(part(3))?, Cosines::new(part(4))?],
            slopes: [slope(part(2), None)?, slope(part(3), None)?],
            around,
        })
    }

    /// Samples of half a seam: beside short blocks there are half as many.
    pub(crate) fn half(&self, is_short: bool) -> usize {
        self.samples.wrapping_shr(if is_short { 4 } else { 3 })
    }

    /// The slope of a seam, of which a half has so many samples.
    fn slope(&self, half: usize) -> &[f32] {
        let [long, short] = &self.slopes;
        if short.len() == half.wrapping_mul(2) { short } else { long }
    }

    /// How loud what a filter lets through is, in the middle of each of as many parts of the spectrum as there should be.
    fn loud(&self, filter: &Filter, to: &mut [f32]) {
        let count = self.around.len();
        let quarter = count.wrapping_shr(2);
        let cosine =
            |at: usize| self.around.get(at.checked_rem(count).unwrap_or(0)).copied().unwrap_or(0.0);
        for (at, to) in (0..to.len()).zip(to) {
            let step = at.wrapping_mul(2).wrapping_add(1);
            let (mut one, mut two) = (1.0, 0.0);
            for (own, by) in (1usize..).zip(filter) {
                let turn = own.wrapping_mul(step);
                one += by * cosine(turn);
                two += by * cosine(turn.wrapping_add(quarter));
            }
            *to = 1.0 / ((one * one + two * two).sqrt() + f32::EPSILON);
        }
    }

    /// The sound of a seam's waves, `half` samples of it, and what the filter still makes of it: twice as many.
    fn seam(&self, waves: &Seam, half: usize, filter: &Filter) -> [f32; 2 * SEAM] {
        let mut own = [0.0; 2 * SEAM];
        let [long, short] = &self.seams;
        let turn = if half < self.samples.wrapping_shr(3) { short } else { long };
        for (to, own) in own.iter_mut().zip(waves).take(half) {
            *to = *own;
        }
        turn.turn(&mut own);
        own.iter_mut().skip(half).for_each(|own| *own = 0.0);
        let mut echo = Echo::NONE;
        echo.put(&lines::softened(filter), &mut own);
        own
    }
}

/// A part of a block of a voice.
#[derive(Clone, Copy, Debug)]
struct Part {
    /// The number of the time after which it repeats.
    lag: usize,
    /// What repeats is taken as it is.
    is_plain: bool,
    pulses: Pulses,
    gain: usize,
}

/// What a frame has stored.
#[derive(Debug)]
pub(crate) struct Told {
    /// How long the block is that begins with each quarter, or 0 if it is a voice's: one quarter, two or four, as 1, 2 and 3.
    modes: [u8; QUARTERS],
    /// What is between the harmonics of low sounds is to be taken away.
    is_deep: bool,
    lines: [Lines; QUARTERS + 1],
    /// How loud a voice is, of each quarter.
    means: [f32; QUARTERS],
    parts: [[Part; PARTS]; QUARTERS],
    waves: [f32; LONG],
    louds: [f32; QUARTERS],
    seams: [Option<Seam>; QUARTERS],
    /// How loud the first seam is, and how many samples half of it has: of a frame after one that is not speech.
    first: (f32, usize),
}

/// Reads the waves of a seam.
pub(crate) fn seam(bits: &mut Bits<'_>, half: usize) -> Option<Seam> {
    let mut own = [0.0; SEAM];
    for to in own.get_mut(..half)?.as_chunks_mut::<8>().0 {
        let book = ones(bits)?;
        let book = if book > 0 { book.saturating_add(1) } else { 0 };
        for (to, own) in to.iter_mut().zip(point(bits, book)?) {
            *to = f32::from(i16::try_from(own).ok()?);
        }
    }
    Some(own)
}

/// Reads how loud a seam is, and its waves.
pub(crate) fn loud_seam(bits: &mut Bits<'_>, half: usize) -> Option<(f32, Seam)> {
    let loud = bits.small(7);
    Some((10f32.powf(f32::from(loud) / 28.0), seam(bits, half)?))
}

impl Told {
    /// Reads a frame of so many samples, `last` being the lines at the end of the one before.
    pub(crate) fn read(
        bits: &mut Bits<'_>,
        tables: &Tables,
        (coder, lot): (&mut Coder, &mut Lot),
        last: &Lines,
        is_alone: bool,
    ) -> Option<Self> {
        let samples = tables.samples;
        let sort = bits.count(3);
        let mode = bits.small(5);
        let bit = |at: u32| mode.wrapping_shr(at) & 1;
        let modes = match mode {
            0..16 => [bit(0), bit(1), bit(2), bit(3)],
            16..20 => [2, 2, bit(0), bit(1)],
            20..24 => [bit(0), bit(1), 2, 2],
            24 => [2; 4],
            25 => [3; 4],
            _ => return None,
        };
        let is_deep = bits.flag();
        let is_first = !bits.flag();
        let has_seam = bits.flag();
        let half = samples.wrapping_shr(3);
        let part = Part { lag: 0, is_plain: true, pulses: [0; PART], gain: 0 };
        let mut own = Self {
            modes,
            is_deep,
            lines: [lines::EVEN; QUARTERS + 1],
            means: [0.0; QUARTERS],
            parts: [[part; PARTS]; QUARTERS],
            waves: [0.0; LONG],
            louds: [0.0; QUARTERS],
            seams: [None; QUARTERS],
            first: (0.0, half),
        };
        let mut was_voice = None;
        let mut is_new = is_alone;
        let mut has_waves = false;
        let mut next = 0;
        let quarter = samples.wrapping_shr(2);
        for (at, mode) in (0..QUARTERS).zip(modes) {
            if at < next {
                continue;
            }
            let is_voice = mode == 0;
            if was_voice.map_or(!is_first && has_seam, |own| own != is_voice) {
                *own.seams.get_mut(at)? = Some(seam(bits, half)?);
            }
            was_voice = Some(is_voice);
            if is_voice {
                next = at.saturating_add(1);
                let (mean, parts) = (own.means.get_mut(at)?, own.parts.get_mut(at)?);
                *mean = f32::from(bits.small(2)) * 12.0 + 18.0;
                let count = quarter.checked_div(PART)?;
                for (number, part) in (0..count).zip(parts) {
                    let is_whole = number == 0 || number == 2 && count == PARTS;
                    *part = Part {
                        lag: bits.count(if is_whole { 9 } else { 6 }),
                        is_plain: bits.flag(),
                        pulses: pulses::read(bits, sort),
                        gain: bits.count(7),
                    };
                }
                continue;
            }
            let count = 1usize.wrapping_shl(u32::from(mode).saturating_sub(1));
            next = at.saturating_add(count);
            let noise = 0.0625 * (8.0 - f32::from(bits.small(3)));
            *own.louds.get_mut(at)? = 10f32.powf(f32::from(bits.small(7)) / 28.0);
            is_new = !has_waves && (is_new || bits.flag());
            has_waves = true;
            let from = at.saturating_mul(quarter);
            let size = count.saturating_mul(quarter);
            let to = own.waves.get_mut(from..from.saturating_add(size))?;
            coder.begin(is_new, size.wrapping_shr(1));
            let mut all: [Two; LONG / 2] = [[0; 2]; LONG / 2];
            let all = all.get_mut(..size.wrapping_shr(1))?;
            coder.read(bits, all)?;
            for (to, own) in to.iter_mut().zip(all.as_flattened()).filter(|own| *own.1 > 0) {
                *to = if bits.flag() { f32::from(*own) } else { -f32::from(*own) };
            }
            // (Noise where eight are 0, but not in the lowest sixth.)
            for own in to.get_mut(size / 6..)?.chunks_mut(8) {
                if own.iter().all(|own| own.to_bits() == 0) {
                    for one in own.iter_mut() {
                        *one = lot.sign() * noise;
                    }
                }
            }
        }
        own.lines = lines::read(bits, last, is_first, modes)?;
        if is_first && has_seam {
            let half = if bits.flag() { half.wrapping_shr(1) } else { half };
            let (loud, waves) = loud_seam(bits, half)?;
            own.first = (loud, half);
            own.seams[0] = Some(waves);
        }
        Some(own)
    }
}

/// How the sound before a block ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// It is not speech, and its last window has so many samples in half its slope.
    Other(usize),
    Voice,
    Waves,
}

/// After how many samples a voice repeats, and how much of it.
type Lag = (usize, f32);
/// The parts of a frame, and those before them that are not heard before it.
const LAGS: usize = LATE / PART + QUARTERS * PARTS + 1;
/// All samples that a frame of sound is made of: those before it, which it repeats, those that are late, and its own.
const ALL: usize = LONGEST + LATE + LONG;
/// The same of the sound without its filter, and the sample after it.
const BARE: usize = LONGEST + AROUND + LONG + 1;

/// What is kept of a channel of speech from one frame to the next.
#[derive(Clone, Debug)]
pub(crate) struct Speech {
    /// The last frame was speech.
    pub(crate) is_on: bool,
    end: End,
    pub(crate) lines: Lines,
    /// The filter at the end of the last block.
    filter: Filter,
    /// The seam after the last block, and the sample before it: of waves those that overlap, and of a voice what is there and then what its filter
    /// still makes of it.
    seam: [f32; 2 * SEAM + 1],
    /// The last samples, and the last without their filter.
    sound: [f32; LONGEST + LATE],
    bare: [f32; LONGEST + AROUND],
    lags: [Lag; LATE / PART],
    was_deep: bool,
    /// What was between the harmonics.
    between: [f32; LOWS + PART],
    /// How loud the pulses are, more evenly.
    even: f32,
    /// How loud the waves of a seam are, and those of its lowest quarter besides.
    loud: f32,
    lows: [f32; SEAM / 4],
}

/// The frame that is being made.
struct Frame<'a> {
    tables: &'a Tables,
    told: &'a Told,
    /// Samples a second.
    rate: usize,
    /// Samples of a quarter, and of half a seam.
    quarter: usize,
    half: usize,
    /// Where the first sample is, and the first without its filter.
    start: usize,
    sound: [f32; ALL],
    bare: [f32; BARE],
    /// Where the first part's is.
    first: usize,
    lags: [Lag; LAGS],
}

impl Speech {
    /// Where there was no speech before: silence, and lines as far apart as they can be.
    pub(crate) const NEW: Self = Self {
        is_on: false,
        end: End::Other(SEAM),
        lines: lines::EVEN,
        filter: [0.0; ORDER],
        seam: [0.0; 2 * SEAM + 1],
        sound: [0.0; LONGEST + LATE],
        bare: [0.0; LONGEST + AROUND],
        lags: [(PART, 0.0); LATE / PART],
        was_deep: false,
        between: [0.0; LOWS + PART],
        even: 0.0,
        loud: 0.0,
        lows: [0.0; SEAM / 4],
    };

    /// Begins after a frame that is not speech, `over` being what it has of this one, and its slope having so many samples in a half.
    fn begin(&mut self, tables: &Tables, over: &mut [f32], half: usize) -> Option<()> {
        *self = Self::NEW;
        self.end = End::Other(half);
        let middle = over.len().wrapping_shr(1);
        let start = middle.checked_sub(half)?;
        for own in over.iter_mut() {
            *own *= LOUDEST;
        }
        let down = tables.slope(half).iter().rev();
        for (own, by) in over.iter_mut().skip(start).zip(down) {
            *own *= by;
        }
        over.iter_mut().skip(middle.saturating_add(half)).for_each(|own| *own = 0.0);
        let to = self.seam.iter_mut().skip(tables.samples.wrapping_shr(3).checked_sub(half)?);
        let count = half.saturating_mul(2).saturating_add(1);
        for (to, own) in to.zip(over.iter().skip(start.checked_sub(1)?)).take(count) {
            *to = *own;
        }
        Some(())
    }

    /// Makes the sound of a frame. After one that is not speech, `over` is what that has of this one, and how many samples half its slope has.
    pub(crate) fn sound(
        &mut self,
        tables: &Tables,
        told: &Told,
        over: Option<(&mut [f32; LONG], usize)>,
        to: &mut [f32; LONG],
    ) -> Option<()> {
        if !RATES.contains(&tables.rate) {
            return None;
        }
        let to = to.get_mut(..tables.samples)?;
        let quarter = tables.samples.wrapping_shr(2);
        let half = quarter.wrapping_shr(1);
        let late = quarter.saturating_mul(2).checked_sub(PART)?;
        let mut cut = 0;
        let mut over = match over {
            Some((over, half)) => Some((over.get_mut(..tables.samples)?, half)),
            None => None,
        };
        if let Some((over, half)) = &mut over {
            self.begin(tables, over, *half)?;
        }
        let mut frame = Frame {
            tables,
            told,
            rate: usize::try_from(tables.rate).ok()?,
            quarter,
            half,
            start: LONGEST.saturating_add(late),
            sound: [0.0; ALL],
            bare: [0.0; BARE],
            first: late.checked_div(PART)?,
            lags: [(PART, 0.0); LAGS],
        };
        copy(&mut frame.sound, &self.sound);
        copy(&mut frame.bare, &self.bare);
        for (to, own) in frame.lags.iter_mut().zip(&self.lags).take(frame.first) {
            *to = *own;
        }
        if let Some((over, seam)) = &mut over {
            self.lines = told.lines[0];
            let is_voice = told.modes[0] == 0;
            if is_voice || told.modes[1] == 0 || told.modes[2] == 0 && quarter < 4 * PART {
                self.join(&mut frame, over)?;
            }
            cut = over.len().wrapping_shr(1).checked_sub(*seam)?;
            if is_voice {
                cut = cut.checked_sub(PART)?;
            }
            over.iter_mut().skip(cut).for_each(|own| *own = 0.0);
        }
        let mut next = 0;
        for (at, mode) in (0..QUARTERS).zip(told.modes) {
            if at < next {
                continue;
            }
            let lag = at.saturating_mul(quarter.checked_div(PART)?).saturating_add(frame.first);
            if self.end == End::Voice && mode > 0 && (at != 0 || self.was_deep) {
                let last = *frame.lags.get(lag.checked_sub(1)?)?;
                frame.lags.get_mut(lag..)?.iter_mut().take(2).for_each(|own| *own = last);
            }
            if mode == 0 {
                next = at.saturating_add(1);
                let lines = *told.lines.get(next)?;
                self.voice(&mut frame, at, &lines)?;
                if self.end != End::Voice && told.is_deep {
                    let own = *frame.lags.get(lag)?;
                    let is_near = matches!(self.end, End::Other(own) if own < half);
                    let count = if is_near { 1 } else { 2 };
                    let before = frame.lags.get_mut(..lag)?.iter_mut().rev();
                    before.take(count).for_each(|to| *to = own);
                }
                self.end = End::Voice;
                self.lines = lines;
            } else {
                let count = 1usize.wrapping_shl(u32::from(mode).saturating_sub(1));
                next = at.saturating_add(count);
                let lines = *told.lines.get(next)?;
                self.waves(&mut frame, at, count, &lines)?;
                self.end = End::Waves;
                self.lines = lines;
            }
        }
        self.finish(&mut frame, to)?;
        if let Some((over, _)) = over {
            to.iter_mut().take(cut).for_each(|own| *own = 0.0);
            for (to, own) in to.iter_mut().zip(over) {
                *to += *own;
            }
        }
        for own in to.iter_mut() {
            *own /= LOUDEST;
        }
        self.is_on = true;
        Some(())
    }

    /// Makes of the sound before a frame what a voice repeats, and takes the first seam from it.
    fn join(&mut self, frame: &mut Frame<'_>, over: &mut [f32]) -> Option<()> {
        let places = lines::places(&self.lines);
        self.filter = lines::filter(&places, &places, 0.0);
        let middle = over.len().wrapping_shr(1);
        let (loud, half) = frame.told.first;
        if let Some(waves) = frame.told.seams[0].filter(|_| frame.told.modes[0] == 0) {
            let own = frame.tables.seam(&waves, half, &self.filter);
            let to = over.get_mut(middle.checked_sub(half)?..middle)?;
            for (to, own) in to.iter_mut().zip(own) {
                *to += loud * own;
            }
        }
        let over = over.get(..middle)?;
        let before = frame.sound.get_mut(..frame.start)?.iter_mut().rev();
        before.zip(over.iter().rev()).for_each(|(to, own)| *to = *own);
        let mut echo = Echo::NONE;
        let mut last = 0.0;
        let far = frame.bare.get_mut(..LONGEST + AROUND)?;
        for (at, own) in (0..over.len()).zip(over) {
            let bare = echo.without(&self.filter, own - TILT * last);
            last = *own;
            // (Of the shorter frames there are fewer than could be repeated.)
            let to = at.saturating_add(LONGEST + AROUND).checked_sub(middle);
            if let Some(to) = to.and_then(|to| far.get_mut(to)) {
                *to = bare;
            }
        }
        if frame.told.modes[0] != 0 && (frame.quarter >= PART * 4 || frame.told.modes[1] != 0) {
            let count = far.len().checked_sub(frame.quarter)?;
            far.iter_mut().take(count).for_each(|own| *own = 0.0);
        }
        Some(())
    }

    /// Makes the sound of a voice, of one quarter.
    fn voice(&mut self, frame: &mut Frame<'_>, at: usize, lines: &Lines) -> Option<()> {
        let from = at.saturating_mul(frame.quarter);
        let start = frame.start.saturating_add(from);
        let bare = from.saturating_add(LONGEST + AROUND);
        let half = frame.half;
        if self.end == End::Waves {
            let waves = frame.told.seams.get(at)?.unwrap_or([0.0; SEAM]);
            let own = frame.tables.seam(&self.shaped(&waves, half), half, &self.filter);
            let to = frame.sound.get_mut(start.checked_sub(half)?..start)?;
            for (to, own) in to.iter_mut().zip(own) {
                *to += own;
            }
            frame.strip(&self.filter, start.checked_sub(half)?, bare.checked_sub(half)?, half)?;
        }
        let steady = self.steady(lines);
        let (last, next) = (lines::places(&self.lines), lines::places(lines));
        let count = frame.quarter.checked_div(PART)?;
        let mean = 10f32.powf(*frame.told.means.get(at)? / 20.0);
        let first = at.saturating_mul(count).saturating_add(frame.first);
        let mut lags = Lags::new(frame.rate);
        // (Without what was taken away of the low sounds, until all of it is there.)
        let mut before = [0.0; ORDER];
        let old = frame.sound.get(start.checked_sub(ORDER + 1)?..start)?;
        for (to, own) in before.iter_mut().zip(old.array_windows::<2>()) {
            *to = own[1] - TILT * own[0];
        }
        let own = frame.told.parts.get(at)?;
        for (number, part) in (0..count).zip(own) {
            let along = (single(real(number)) + 0.5) / single(real(count));
            self.filter = lines::filter(&last, &next, along);
            let skip = number.saturating_mul(PART);
            let (lag, quarters) =
                lags.next(part.lag, number == 0 || number == 2 && count == PARTS)?;
            let bare =
                frame.bare.get_mut(bare.saturating_add(skip).checked_sub(LONGEST + AROUND)?..)?;
            let mut own = [0.0; PART];
            let gain = self.excite(bare, part, (lag, quarters), (mean, steady), &mut own)?;
            let mut echo = Echo::after(&self.filter, before.iter().copied());
            echo.put(&self.filter, &mut own);
            copy(&mut before, own.get(PART - ORDER..)?);
            let start = start.saturating_add(skip);
            copy(frame.sound.get_mut(start..)?, &own);
            let lag = lag.saturating_add(usize::from(quarters > 2)).min(lags.most);
            *frame.lags.get_mut(first.saturating_add(number))? = (lag, gain);
        }
        let end = frame.quarter;
        let mut last = *frame.sound.get(start.checked_sub(1)?)?;
        for own in frame.sound.get_mut(start..start.saturating_add(end))? {
            last = *own + TILT * last;
            *own = last;
        }
        // What comes after it, if the voice falls silent.
        let after = lines::filter(&next, &next, 0.0);
        let mut rest = [0.0; SEAM];
        Echo::after(&after, before.iter().copied()).put(&after, &mut rest);
        let sound =
            frame.sound.get(start.saturating_add(end).checked_sub(half.saturating_add(1))?..)?;
        let sound = sound.iter().take(half.saturating_add(1)).copied();
        let rest = rest.iter().take(half).map(|own| {
            last = own + TILT * last;
            last
        });
        for (to, own) in self.seam.iter_mut().zip(sound.chain(rest)) {
            *to = own;
        }
        Some(())
    }

    /// The waves of a seam as loud as those of the block beside it.
    fn shaped(&self, waves: &Seam, half: usize) -> Seam {
        let loud = self.loud * 2.0 / single(real(half));
        let mut own = waves.map(|own| own * loud);
        for (own, by) in own.iter_mut().zip(&self.lows) {
            *own *= by;
        }
        own
    }

    /// How little the lines have moved, from 0 to 1.
    fn steady(&self, lines: &Lines) -> f32 {
        /// How far they have to move, as a sum of squares, for as much less.
        const FAR: f32 = 400_000.0;
        let mut sum = 0.0;
        for (one, two) in lines.iter().zip(&self.lines) {
            sum += (one - two) * (one - two);
        }
        (1.25 - sum / FAR).clamp(0.0, 1.0)
    }

    /// Makes what a voice's filter is put into: `bare` begins [`LONGEST`] and [`AROUND`] samples before it, and gets it as it is repeated later; `to` gets
    /// it as it is heard. It gives how much is repeated.
    fn excite(
        &mut self,
        bare: &mut [f32],
        part: &Part,
        (lag, quarters): (usize, usize),
        (mean, steady): (f32, f32),
        to: &mut [f32; PART],
    ) -> Option<f32> {
        /// How much of the pulses is repeated within a part, and how much of each is taken from the one after it.
        const AGAIN: f32 = 0.85;
        const LESS: f32 = 0.3;
        /// By how much the loudness of pulses may change from one part to the next where it is made even.
        const STEP: f32 = 1.19;
        /// Samples between two that one is made of.
        const TAPS: usize = 32;
        let start = LONGEST + AROUND;
        // Between which samples it begins, and how far.
        let behind = quarters.wrapping_neg() & 3;
        let from = start.checked_sub(lag)?.checked_sub(usize::from(behind > 0))?;
        let from = from.checked_sub(TAPS / 2 - 1)?;
        let mut taps = [0.0; TAPS];
        let (one, two) = taps.split_at_mut(TAPS / 2);
        let by = |own: usize| BETWEEN.iter().skip(own).step_by(4);
        for (to, own) in one.iter_mut().rev().zip(by(behind)) {
            *to = *own;
        }
        for (to, own) in two.iter_mut().zip(by(4usize.wrapping_sub(behind))) {
            *to = *own;
        }
        for at in 0..=PART {
            let from = from.saturating_add(at);
            let mut sum = 0.0;
            for (own, by) in bare.get(from..from.saturating_add(TAPS))?.iter().zip(&taps) {
                sum += own * by;
            }
            *bare.get_mut(start.saturating_add(at))? = sum;
        }
        let mut old = [0.0; PART + 2];
        copy(&mut old, bare.get(start.checked_sub(1)?..)?);
        let mut again = [0.0; PART];
        for (to, own) in again.iter_mut().zip(old.array_windows::<3>()) {
            *to =
                if part.is_plain { own[1] } else { 0.18 * own[0] + 0.64 * own[1] + 0.18 * own[2] };
        }
        let mut pulses = part.pulses.map(f32::from);
        let mut last = 0.0;
        for own in &mut pulses {
            (*own, last) = (*own - LESS * last, *own);
        }
        let lag = lag.saturating_add(usize::from(quarters > 2));
        for at in lag..PART {
            let own = *pulses.get(at.checked_sub(lag)?)?;
            *pulses.get_mut(at)? += AGAIN * own;
        }
        let [gain, loud] = *GAINS.get(part.gain)?;
        let power = |own: &[f32; PART]| own.iter().fold(0.0, |all, own| all + own * own);
        let strong = LITTLE + power(&pulses);
        let loud = loud * mean / (strong / single(real(PART))).sqrt();
        let (one, two) = (power(&again) * gain * gain, strong * loud * loud);
        let voiced = (one - two) / (one + two);
        let all = bare.get_mut(start..start.saturating_add(PART))?;
        for ((to, again), own) in all.iter_mut().zip(&again).zip(&pulses) {
            *to = gain * again + loud * own;
        }
        self.even = if loud < self.even {
            (loud * STEP).min(self.even)
        } else {
            (loud / STEP).max(self.even)
        };
        let part = steady * 0.5 * (1.0 - voiced);
        let loud = part * self.even + (1.0 - part) * loud;
        // The pulses with less of what is low, the more the voice repeats.
        let less = 0.125 * (1.0 + voiced);
        let mut wide = [0.0; PART + 2];
        for (to, own) in wide.iter_mut().skip(1).zip(pulses) {
            *to = own * loud;
        }
        for ((to, again), own) in to.iter_mut().zip(&again).zip(wide.array_windows::<3>()) {
            *to = gain * again + (own[1] - less * (own[0] + own[2]));
        }
        Some(gain)
    }

    /// Makes the sound of a block of waves, of so many quarters.
    fn waves(
        &mut self,
        frame: &mut Frame<'_>,
        at: usize,
        count: usize,
        lines: &Lines,
    ) -> Option<()> {
        let tables = frame.tables;
        let half = frame.half;
        let from = at.saturating_mul(frame.quarter);
        let size = count.saturating_mul(frame.quarter);
        let start = frame.start.saturating_add(from);
        let bare = from.saturating_add(LONGEST + AROUND);
        // (The slope of the sound before: that of half a seam after short blocks.)
        let short = if let End::Other(own) = self.end { own } else { half };
        let flat = half.checked_sub(short)?;
        if self.end == End::Waves {
            for (own, by) in self.seam.iter_mut().skip(1).zip(tables.slope(half).iter().rev()) {
                *own *= by;
            }
        }
        let mut own = [0.0; LONG];
        let waves = own.get_mut(..size)?;
        copy(waves, frame.told.waves.get(from..)?);
        let lows = softened(waves)?;
        self.lows.fill(1.0);
        for (at, to) in (0..half.wrapping_shr(2)).zip(&mut self.lows) {
            let at = at.saturating_mul(size).checked_div(half.saturating_mul(8))?;
            *to = lows.get(at).copied().unwrap_or(0.0);
        }
        let mut sum = LITTLE;
        for own in &*waves {
            sum += own * own;
        }
        let long = single(real(size));
        let loud = *frame.told.louds.get(at)? * long / (2.0 * sum.sqrt());
        let (last, next) = (lines::places(&self.lines), lines::places(lines));
        let filters = [lines::filter(&last, &last, 0.0), lines::filter(&next, &next, 0.0)];
        shape(tables, waves, &filters, frame.quarter.wrapping_shr(2));
        let turn = match count {
            1 => &tables.long[2],
            2 => &tables.long[1],
            _ => &tables.long[0],
        };
        turn.turn(waves);
        self.loud = loud * 0.5 * (single(real(half)) / long).sqrt();
        let by = loud * 2.0 / long;
        // The block's sound and what overlaps before and after it.
        let mut all = [0.0; LONG + 2 * SEAM];
        let all = all.get_mut(..size.saturating_add(half.saturating_mul(2)))?;
        let (up, down) = waves.split_at_checked(size.checked_sub(half)?)?;
        let turned = down.iter().map(|own| own * by).chain(waves.iter().rev().map(|own| -own * by));
        let turned = turned.chain(up.iter().map(|own| -own * by));
        for (to, own) in all.iter_mut().zip(turned) {
            *to = own;
        }
        let slope = tables.slope(short);
        all.iter_mut().take(flat).for_each(|own| *own = 0.0);
        for (own, by) in all.iter_mut().skip(flat).zip(slope) {
            *own *= by;
        }
        if self.end == End::Voice {
            let seam = frame.told.seams.get(at)?.unwrap_or([0.0; SEAM]);
            let mut own = tables.seam(&self.shaped(&seam, half), half, &filters[0]);
            self.quiet(slope, half, &mut own);
            for (to, own) in all.iter_mut().skip(half).zip(own) {
                *to += own;
            }
        } else {
            for (to, own) in
                all.iter_mut().zip(self.seam.iter().skip(1)).take(half.saturating_mul(2))
            {
                *to += own;
            }
        }
        let after = all.get(size.checked_sub(1)?..)?;
        for (to, own) in self.seam.iter_mut().zip(after) {
            *to = *own;
        }
        for (own, by) in all.iter_mut().skip(size).zip(tables.slope(half).iter().rev()) {
            *own *= by;
        }
        if self.end != End::Voice {
            let to = frame.sound.get_mut(start.checked_sub(short)?..start)?;
            for (to, own) in to.iter_mut().zip(all.iter().skip(flat)) {
                *to = *own;
            }
            frame.strip(&self.filter, start.checked_sub(half)?, bare.checked_sub(half)?, half)?;
        }
        let to = frame.sound.get_mut(start..start.saturating_add(size))?;
        for (to, own) in to.iter_mut().zip(all.iter().skip(half)) {
            *to = *own;
        }
        self.filter = filters[1];
        frame.strip(&self.filter, start, bare, size)
    }

    /// Adds to a seam after a voice what is known of the sound there: what the voice's filter still makes, and what it was before, turned round.
    fn quiet(&self, slope: &[f32], full: usize, to: &mut [f32]) {
        let (before, after) =
            self.seam.split_at_checked(full.saturating_add(1)).unwrap_or_default();
        let half = slope.len().wrapping_shr(1);
        let (up, high) = slope.split_at_checked(half).unwrap_or_default();
        let around = before.iter().rev().zip(up.iter().rev().zip(high));
        for ((to, after), (before, (low, high))) in to.iter_mut().zip(after).zip(around) {
            *to += after * (1.0 - high * high) + before * low * high;
        }
    }

    /// Takes from the low sounds what is between their harmonics, and keeps what the next frame needs.
    fn finish(&mut self, frame: &mut Frame<'_>, to: &mut [f32]) -> Option<()> {
        let samples = frame.tables.samples;
        let count = samples.checked_div(PART)?;
        for (to, own) in
            self.sound.iter_mut().take(frame.start).zip(frame.sound.iter().skip(samples))
        {
            *to = *own;
        }
        copy(&mut self.bare, frame.bare.get(samples..)?);
        if !frame.told.is_deep {
            let skip = if frame.told.modes[0] != 0 && self.was_deep { 2 } else { 0 };
            let own = frame.lags.iter_mut().skip(frame.first.saturating_add(skip));
            own.take(count.saturating_sub(skip)).for_each(|own| own.1 = 0.0);
        }
        self.was_deep = frame.told.is_deep;
        for (to, own) in self.lags.iter_mut().zip(frame.lags.iter().skip(count)).take(frame.first) {
            *to = *own;
        }
        let late = frame.first.saturating_mul(PART);
        let less = if frame.told.modes[3] == 0 { 0 } else { frame.half };
        let known = samples.saturating_add(late).checked_sub(less)?;
        let lags = frame.lags.get_mut(..count)?;
        again(&frame.sound, lags)?;
        self.deepen(&frame.sound, lags, known, to)
    }

    /// Makes the sound of parts, late by one: `known` samples are known from its first on.
    fn deepen(&mut self, sound: &[f32], lags: &[Lag], known: usize, to: &mut [f32]) -> Option<()> {
        /// Samples before a part by which it is known whether it repeats twice as often.
        const LONGER: usize = 96;
        for (number, (lag, gain)) in (0..lags.len()).zip(lags) {
            let from = number.saturating_mul(PART);
            let start = from.saturating_add(LONGEST);
            let part = |at: usize, count: usize| sound.get(at..at.saturating_add(count));
            let (mut lag, mut gain) = (*lag, gain.clamp(0.0, 1.0));
            let mut between = [0.0; PART];
            if gain > 0.0 {
                let near = start.checked_sub(LONGER)?;
                let one = part(near, PART + LONGER)?;
                let two = part(near.checked_sub(lag.wrapping_shr(1))?, PART + LONGER)?;
                let [mut own, mut both, mut other] = [LITTLE; 3];
                for (one, two) in one.iter().zip(two) {
                    own += one * one;
                    both += one * two;
                    other += two * two;
                }
                if both / (own * other).sqrt() > 0.95 {
                    lag = lag.wrapping_shr(1);
                }
                let count = known.saturating_sub(lag.saturating_add(from)).min(PART);
                let own = part(start, PART)?;
                let before = part(start.checked_sub(lag)?, PART)?;
                let after = part(start.saturating_add(lag), count)?;
                if count > 0 {
                    let power = |all: &[f32]| all.iter().fold(LITTLE, |sum, own| sum + own * own);
                    gain = gain.min((power(own.get(..count)?) / power(after)).sqrt());
                }
                for ((to, own), before) in between.iter_mut().zip(own).zip(before) {
                    *to = 0.5 * gain * (own - before);
                }
                for ((to, own), (before, after)) in
                    between.iter_mut().zip(own).zip(before.iter().zip(after))
                {
                    *to = 0.5 * gain * (own - 0.5 * before - 0.5 * after);
                }
            }
            let mut all = [0.0; 2 * LOWS + PART + (PART - LOWS)];
            let (old, new) = all.split_at_mut_checked(LOWS + PART)?;
            copy(old, &self.between);
            copy(new, &between);
            copy(&mut self.between, all.get(PART..)?);
            let own = part(start.checked_sub(PART)?, PART)?;
            let around = all.array_windows::<{ 2 * LOWS + 1 }>();
            for ((to, own), around) in to.iter_mut().skip(from).zip(own).zip(around) {
                let mut sum = 0.0;
                let (_, after) = around.split_at_checked(LOWS)?;
                for ((one, two), by) in
                    after.iter().zip(around.iter().rev().skip(LOWS)).zip(LOW).skip(1)
                {
                    sum += by * (one + two);
                }
                *to = own - (sum + LOW[0] * around[LOWS]);
            }
        }
        Some(())
    }

    /// Ends speech before a frame that is something else, whose first slope has so many samples in a half: `rest` gets what speech has of it.
    /// `seam` is how loud the seam is and its waves, if they are stored. True if so, as then nothing is heard of the other frame before its middle.
    pub(crate) fn leave(
        &mut self,
        tables: &Tables,
        half: usize,
        seam: Option<&(f32, Seam)>,
        rest: &mut [f32],
    ) -> Option<bool> {
        let full = tables.samples.wrapping_shr(3);
        let middle = tables.samples.wrapping_shr(1);
        for own in rest.iter_mut() {
            *own = 0.0;
        }
        let sound = self.sound.iter().skip(LONGEST - PART);
        for (to, own) in rest.iter_mut().zip(sound).take(middle) {
            *to = own / LOUDEST;
        }
        let is_joined = self.end == End::Voice && seam.is_some();
        let from = middle.checked_sub(full)?;
        for (to, own) in
            rest.iter_mut().skip(from).zip(self.seam.iter().skip(1)).take(full.saturating_mul(2))
        {
            *to = own / LOUDEST;
        }
        if let Some((loud, waves)) = seam.filter(|_| is_joined) {
            let mut own = tables.seam(waves, half, &self.filter);
            for one in &mut own {
                *one *= loud;
            }
            self.quiet(tables.slope(half), full, &mut own);
            let own =
                own.iter().take(half.saturating_mul(2)).copied().chain(std::iter::repeat(0.0));
            for (to, own) in rest.iter_mut().skip(middle).zip(own) {
                *to = own / LOUDEST;
            }
        } else {
            let down = tables.slope(half).iter().rev();
            for (own, by) in rest.iter_mut().skip(middle.checked_sub(half)?).zip(down) {
                *own *= by;
            }
            rest.iter_mut().skip(middle.saturating_add(half)).for_each(|own| *own = 0.0);
        }
        Some(is_joined)
    }

    /// Takes from the first sound after speech what is between its harmonics.
    pub(crate) fn after(
        &mut self,
        tables: &Tables,
        is_short: bool,
        sound: &mut [f32],
    ) -> Option<()> {
        self.is_on = false;
        let samples = tables.samples;
        let late = samples.wrapping_shr(1).checked_sub(PART)?;
        let first = late.checked_div(PART)?;
        let mut all = [0.0; ALL];
        copy(&mut all, self.sound.get(..LONGEST)?);
        for (to, own) in all.iter_mut().skip(LONGEST - PART).zip(&*sound).take(samples) {
            *to = own * LOUDEST;
        }
        let mut lags = [(PART, 0.0); LATE / PART + 4];
        for (to, own) in lags.iter_mut().zip(self.lags).take(first) {
            *to = own;
        }
        if self.end == End::Voice {
            let last = *lags.get(first.checked_sub(1)?)?;
            let count = if is_short { 1 } else { 2 };
            lags.get_mut(first..)?.iter_mut().take(count).for_each(|own| *own = last);
        }
        let lags = lags.get_mut(..first.saturating_add(4))?;
        again(&all, lags)?;
        let mut own = [0.0; LONG];
        self.deepen(&all, lags, samples.checked_sub(PART)?, &mut own)?;
        let count = lags.len().saturating_mul(PART);
        for (to, own) in sound.iter_mut().zip(own).take(count) {
            *to = own / LOUDEST;
        }
        Some(())
    }
}

/// Finds how much of the sound before is in each part, where a voice has said that there is some.
fn again(sound: &[f32], lags: &mut [Lag]) -> Option<()> {
    for (number, (lag, gain)) in (0..lags.len()).zip(lags) {
        if *gain > 0.0 {
            let start = number.saturating_mul(PART).saturating_add(LONGEST);
            let own = sound.get(start..start.saturating_add(PART))?;
            let from = start.checked_sub(*lag)?;
            let before = sound.get(from..from.saturating_add(PART))?;
            let (mut both, mut all) = (0.0, 1e-6);
            for (own, before) in own.iter().zip(before) {
                both += own * before;
                all += before * before;
            }
            *gain = both / all;
        }
    }
    Some(())
}

/// Makes the lowest quarter of some waves quieter where they are much quieter than the loudest of it: it gives by how much, of each eight.
fn softened(waves: &mut [f32]) -> Option<[f32; LONG / 32]> {
    let mut all = [0.0; LONG / 32];
    let count = waves.len().wrapping_shr(2);
    let lowest = waves.get_mut(..count)?.as_chunks_mut::<8>().0;
    let power = |own: &[f32; 8]| own.iter().fold(LITTLE, |all, own| all + own * own);
    let most = lowest.iter().map(power).fold(LITTLE, f32::max);
    let mut by = 0.1f32;
    for (own, to) in lowest.iter_mut().zip(&mut all) {
        by = by.max((power(own) / most).sqrt());
        for own in own {
            *own *= by;
        }
        *to = by;
    }
    Some(all)
}

/// Shapes the waves of a block by the filters at both its ends, in so many parts of the spectrum.
fn shape(tables: &Tables, waves: &mut [f32], filters: &[Filter; 2], parts: usize) {
    let mut louds = [[0.0; LONG / 16]; 2];
    for (to, filter) in louds.iter_mut().zip(filters) {
        tables.loud(&lines::softened(filter), to.get_mut(..parts).unwrap_or_default());
    }
    let [first, second] = &louds;
    let size = waves.len().checked_div(parts).unwrap_or(0).max(1);
    let mut last = 0.0;
    for (waves, (one, two)) in waves.chunks_mut(size).zip(first.iter().zip(second)) {
        let sum = one + two;
        let (now, old) = (2.0 * one * two / sum, (two - one) / sum);
        for own in waves {
            *own = now * *own + old * last;
            last = *own;
        }
    }
}

impl Frame<'_> {
    /// Takes the filter from so many samples.
    fn strip(&mut self, filter: &Filter, start: usize, bare: usize, count: usize) -> Option<()> {
        let from = self.sound.get(start.checked_sub(ORDER + 1)?..start.saturating_add(count))?;
        let mut own = from.array_windows::<2>().map(|own| own[1] - TILT * own[0]);
        let mut echo = Echo::after(filter, own.by_ref().take(ORDER));
        for (to, own) in self.bare.get_mut(bare..bare.saturating_add(count))?.iter_mut().zip(own) {
            *to = echo.without(filter, own);
        }
        Some(())
    }
}

/// How the times are stored after which a voice repeats: those that are short in quarters of a sample, and those that follow one near it.
struct Lags {
    least: usize,
    /// From where on they are stored in halves of a sample.
    halves: usize,
    most: usize,
    /// The least of those near the last one.
    near: usize,
}

impl Lags {
    /// For so many samples a second.
    fn new(rate: usize) -> Self {
        /// The shortest time of 12,800 samples a second.
        const LEAST: usize = 34;
        /// Samples a second for which the times are what they are elsewhere.
        const USUAL: usize = 12_800;
        let least =
            rate.saturating_mul(LEAST).saturating_add(USUAL / 2).checked_div(USUAL).unwrap_or(0);
        Self {
            least,
            halves: 162usize.saturating_sub(least),
            most: least.saturating_mul(6).saturating_add(27),
            near: 0,
        }
    }

    /// The time of a number, and how many quarters of a sample more.
    fn next(&mut self, number: usize, is_whole: bool) -> Option<(usize, usize)> {
        /// From where on they are stored in whole samples.
        const WHOLES: usize = 160;
        if !is_whole {
            return Some((self.near.saturating_add(number.wrapping_shr(2)), number & 3));
        }
        let quarters = self.halves.checked_sub(self.least)?.saturating_mul(4);
        let halves = WHOLES.checked_sub(self.halves)?.saturating_mul(2);
        let own = if number < quarters {
            (self.least.saturating_add(number.wrapping_shr(2)), number & 3)
        } else {
            let number = number.saturating_sub(quarters);
            if number < halves {
                (self.halves.saturating_add(number.wrapping_shr(1)), (number & 1).wrapping_mul(2))
            } else {
                (WHOLES.saturating_add(number.saturating_sub(halves)), 0)
            }
        };
        self.near = own.0.saturating_sub(8).max(self.least).min(self.most.saturating_sub(15));
        Some(own)
    }
}
