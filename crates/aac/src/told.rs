//! What a frame tells of high sounds (ISO/IEC 14496-3, 4.4.2.8 and 4.6.18.3): when levels change, and what they are.

use crate::bands::{HIGH_BANDS, Header, NOISE_BANDS, Tables};
use crate::bits::Bits;
use crate::books::Book;
use crate::codes;
use crate::foretold::{TIMES, Ways};
use crate::transform::single;

/// Spans of a frame, each of which has its levels.
pub(crate) const SPANS: usize = 5;
/// The latest time that a span can end at, after the frame's own end.
const LATE: usize = 3;
/// The time of a change that is not in the frame.
const NEVER: usize = usize::MAX;
/// The highest level, in steps of 3 dB; and that of noise.
const HIGHEST: i32 = 35;
/// A noise level of 0 is so many times 3 dB above the sound.
const NOISE_TOP: i32 = 6;
/// Two sides are alike at this balance, in steps of 3 dB.
const MIDDLE: i32 = 12;

/// All codes of levels.
#[derive(Clone, Debug)]
pub(crate) struct LevelBooks {
    pub(crate) fine: [Pairs; 2],
    pub(crate) coarse: [Pairs; 2],
    pub(crate) noise: [Pairs; 2],
}

/// Codes of steps in time and of those from band to band, and what is taken from both.
#[derive(Clone, Debug)]
pub(crate) struct Pairs {
    pub(crate) time: Book,
    pub(crate) band: Book,
    pub(crate) middle: i32,
}

impl Pairs {
    fn new(time: codes::Codes, band: codes::Codes, middle: i32) -> Self {
        Self { time: Book::new(time), band: Book::new(band), middle }
    }
}

impl LevelBooks {
    pub(crate) fn new() -> Self {
        Self {
            fine: [
                Pairs::new(codes::LEVEL_TIME, codes::LEVEL_BAND, 60),
                Pairs::new(codes::BALANCE_TIME, codes::BALANCE_BAND, 24),
            ],
            coarse: [
                Pairs::new(codes::COARSE_LEVEL_TIME, codes::COARSE_LEVEL_BAND, 31),
                Pairs::new(codes::COARSE_BALANCE_TIME, codes::COARSE_BALANCE_BAND, 12),
            ],
            noise: [
                Pairs::new(codes::NOISE_LEVEL_TIME, codes::COARSE_LEVEL_BAND, 31),
                Pairs::new(codes::NOISE_BALANCE_TIME, codes::COARSE_BALANCE_BAND, 12),
            ],
        }
    }
}

/// When levels change, in times of two values of a band each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Times {
    borders: [usize; SPANS + 1],
    pub(crate) count: usize,
    /// Whether the levels of a span are those of fine bands.
    is_fine: [bool; SPANS],
    /// Where the noise's second levels begin, if there are any.
    noise: usize,
    /// The span that begins with something sudden: [`NEVER`], or `count` if it is the next frame's first.
    pub(crate) change: usize,
    /// All spans are as long, and there is no other.
    pub(crate) is_one: bool,
}

/// How many bits a number up to `most` has.
fn bits_of(most: usize) -> u8 {
    u8::try_from(usize::BITS.saturating_sub(most.leading_zeros())).unwrap_or(0)
}

impl Times {
    /// Nothing changes in a frame of so many times.
    pub(crate) const NEW: Self = Self {
        borders: [0; SPANS + 1],
        count: 0,
        is_fine: [false; SPANS],
        noise: NEVER,
        change: NEVER,
        is_one: false,
    };

    pub(crate) fn read(bits: &mut Bits<'_>, all: usize) -> Option<Self> {
        let mut own = Self::NEW;
        let kind = bits.read(2);
        if kind == 0 {
            own.count = 1usize.wrapping_shl(bits.read(2));
            let is_fine = bits.flag();
            let half = own.count.wrapping_shr(1);
            let step = all.saturating_add(half).checked_div(own.count)?;
            for (at, to) in own.borders.iter_mut().enumerate() {
                *to = at.saturating_mul(step);
            }
            *own.borders.get_mut(own.count)? = all;
            own.is_fine = [is_fine; SPANS];
            own.is_one = own.count == 1;
            own.noise = if own.is_one { NEVER } else { *own.borders.get(half)? };
            return Some(own);
        }
        // (Whether the first border is told, and whether the last is.)
        let (is_first, is_last) = (kind & 2 != 0, kind & 1 != 0);
        let first = if is_first { bits.count(2) } else { 0 };
        let last = all.saturating_add(if is_last { bits.count(2) } else { 0 });
        let after = if is_first { bits.count(2) } else { 0 };
        let before = if is_last { bits.count(2) } else { 0 };
        own.count = after.saturating_add(before).saturating_add(1);
        if own.count > SPANS {
            return None;
        }
        let mut step = || bits.count(2).saturating_mul(2).saturating_add(2);
        own.borders[0] = first;
        let mut at = first;
        for to in own.borders.iter_mut().skip(1).take(after) {
            at = at.saturating_add(step());
            *to = at;
        }
        at = last;
        *own.borders.get_mut(own.count)? = last;
        for to in own.borders.iter_mut().take(own.count).rev().take(before) {
            at = at.checked_sub(step())?;
            *to = at;
        }
        let pointer = bits.count(bits_of(own.count));
        if pointer > own.count {
            return None;
        }
        let fine = own.is_fine.get_mut(..own.count)?;
        for own in fine.iter_mut() {
            *own = bits.flag();
        }
        if is_last && !is_first {
            fine.reverse();
        }
        let is_sorted = own.borders.iter().zip(own.borders.iter().skip(1)).take(own.count);
        if !is_sorted.into_iter().all(|(one, next)| one < next) {
            return None;
        }
        let end = own.count.saturating_sub(1);
        let middle = if is_last {
            own.change = match pointer {
                0 => NEVER,
                back => own.count.saturating_add(1).saturating_sub(back),
            };
            if pointer > 1 { own.change } else { end }
        } else {
            own.change = if pointer > 1 { pointer.saturating_sub(1) } else { NEVER };
            match pointer {
                0 => 1,
                1 => end,
                _ => own.change,
            }
        };
        if own.count > 1 {
            own.noise =
                own.borders.get(middle).copied().filter(|own| *own > first && *own < last)?;
        }
        Some(own)
    }

    /// Those of a frame that has no levels: when its noise changes, and how long after its end that goes on.
    fn foretold(bits: &mut Bits<'_>) -> Option<Self> {
        let noise = bits.count(4);
        let after = if bits.flag() { bits.count(2).saturating_add(1) } else { 0 };
        let mut own = Self { count: 1, ..Self::NEW };
        own.borders[1] = TIMES.saturating_add(after);
        own.noise = if noise > 0 { noise } else { NEVER };
        (after <= LATE).then_some(own)
    }

    /// Which of the noise's levels a time has.
    pub(crate) fn noise_at(&self, time: usize) -> usize {
        usize::from(time >= self.noise)
    }

    pub(crate) fn first(&self) -> usize {
        self.borders[0]
    }

    pub(crate) fn last(&self) -> usize {
        self.borders.get(self.count).copied().unwrap_or(0)
    }

    /// The spans: when each begins and ends, whether its bands are fine, and which of the noise's levels it has.
    pub(crate) fn spans(&self) -> impl Iterator<Item = (usize, usize, bool, usize)> + '_ {
        let ends = self.borders.iter().skip(1);
        let all = self.borders.iter().zip(ends).zip(&self.is_fine).take(self.count);
        all.map(|((from, to), is_fine)| (*from, *to, *is_fine, usize::from(*from >= self.noise)))
    }

    pub(crate) fn noises(&self) -> usize {
        if self.noise == NEVER { 1 } else { 2 }
    }
}

/// What a frame tells of one channel, and what is known of it from those before.
#[derive(Clone, Debug)]
pub(crate) struct Told {
    pub(crate) times: Times,
    /// How much of the low sounds' tones is taken from the high ones, by band of noise: a number.
    pub(crate) modes: [u8; NOISE_BANDS],
    /// How strong each band is to be, in each span.
    pub(crate) levels: [[f32; HIGH_BANDS]; SPANS],
    /// How strong its noise is to be next to the rest of it.
    pub(crate) noises: [[f32; NOISE_BANDS]; 2],
    /// How closely each span follows how loud the low sounds are from moment to moment: a number.
    pub(crate) shapes: [u8; SPANS],
    /// Fine bands with a tone, as bits, the last band's being the lowest.
    pub(crate) tones: Option<u64>,
    /// High sounds are low ones stretched, by a tone of this pitch if it is not 0; else they are copies of them.
    pub(crate) stretch: Option<u8>,
    /// In which way high sounds follow from low ones, if that is all that is told; and the time from which on tones are there then.
    pub(crate) ways: Option<Ways>,
    pub(crate) tones_from: usize,
    /// The way of the last time, if there was one in the frame before.
    last_way: u8,
    /// The levels as numbers, and those of the last span of the frame before: of all fine bands.
    numbers: [[i32; HIGH_BANDS]; SPANS],
    noise_numbers: [[i32; NOISE_BANDS]; 2],
    last: [i32; HIGH_BANDS],
    last_noise: [i32; NOISE_BANDS],
    /// Where the last span ended, after the end of its frame; and whether the last levels are what they were.
    end: usize,
    is_known: bool,
    is_noise_known: bool,
    /// Whether this frame's can be told: not if they are told by how they differ from what is not known.
    is_whole: bool,
}

impl Told {
    /// Before any frame: no levels, and nothing that later ones could be told by.
    pub(crate) const NEW: Self = Self {
        times: Times::NEW,
        modes: [0; NOISE_BANDS],
        levels: [[0.0; HIGH_BANDS]; SPANS],
        noises: [[0.0; NOISE_BANDS]; 2],
        shapes: [0; SPANS],
        tones: None,
        ways: None,
        stretch: None,
        tones_from: 0,
        last_way: 0,
        numbers: [[0; HIGH_BANDS]; SPANS],
        noise_numbers: [[0; NOISE_BANDS]; 2],
        last: [0; HIGH_BANDS],
        last_noise: [0; NOISE_BANDS],
        end: 0,
        is_known: false,
        is_noise_known: false,
        is_whole: false,
    };

    /// What follows is not what comes after this.
    pub(crate) fn forget(&mut self) {
        *self = Self::NEW;
    }

    /// A frame tells nothing.
    pub(crate) fn pass(&mut self) {
        self.end = 0;
    }

    fn read_modes(&mut self, bits: &mut Bits<'_>, tables: &Tables) {
        for own in self.modes.iter_mut().take(tables.noise.count) {
            *own = bits.small(2);
        }
    }

    /// Reads levels. If they are told by those before and these are not known, all that follows can still be read.
    fn read_levels(
        &mut self,
        bits: &mut Bits<'_>,
        pairs: &Pairs,
        tables: &Tables,
        start: u8,
        by: i32,
        (are_steps, form): (u32, Form),
    ) {
        self.shapes = [0; SPANS];
        for (at, own) in self.numbers.iter_mut().enumerate().take(self.times.count) {
            let is_fine = self.times.is_fine.get(at).copied().unwrap_or(false);
            let bands = tables.steps(is_fine);
            let in_time = bit(are_steps, at);
            // (Nothing is left of a header that had more bands.)
            own.fill(0);
            let mut before = 0i32;
            if at == 0 {
                self.is_whole = self.is_known || !in_time;
            }
            self.is_known |= !in_time;
            for ((band, range), to) in bands.bands().zip(own.iter_mut()) {
                // (The fine bands that this one is, or the one that it is.)
                let (from, count) = if is_fine {
                    (band, 1)
                } else {
                    let from = tables.fine.find(range.start);
                    (
                        from,
                        tables
                            .fine
                            .find(range.end.saturating_sub(1))
                            .saturating_sub(from)
                            .saturating_add(1),
                    )
                };
                let step = if in_time {
                    before = self.last.get(from).copied().unwrap_or(0);
                    pairs.time.step(bits, pairs.middle)
                } else if band == 0 {
                    bits.number(start)
                } else {
                    pairs.band.step(bits, pairs.middle)
                };
                before = before.saturating_add(step.saturating_mul(by));
                *to = before;
                self.last.iter_mut().skip(from).take(count).for_each(|own| *own = before);
            }
            if form.has_shapes
                && bits.flag()
                && let Some(to) = self.shapes.get_mut(at)
            {
                *to = bits.small(2);
            }
        }
    }

    fn read_noise(
        &mut self,
        bits: &mut Bits<'_>,
        pairs: &Pairs,
        tables: &Tables,
        by: i32,
        are_steps: u32,
    ) {
        for (at, own) in self.noise_numbers.iter_mut().enumerate().take(self.times.noises()) {
            let in_time = bit(are_steps, at);
            if at == 0 {
                self.is_whole &= self.is_noise_known || !in_time;
            }
            self.is_noise_known |= !in_time;
            let mut before = 0i32;
            for (band, (to, last)) in
                own.iter_mut().zip(&mut self.last_noise).enumerate().take(tables.noise.count)
            {
                let step = if in_time {
                    before = *last;
                    pairs.time.step(bits, pairs.middle)
                } else if band == 0 {
                    bits.number(5)
                } else {
                    pairs.band.step(bits, pairs.middle)
                };
                before = before.saturating_add(step.saturating_mul(by));
                *last = before.clamp(0, HIGHEST);
                *to = *last;
            }
        }
    }

    /// Sees to it that the levels are some that there can be, and returns whether they are known.
    fn check(&mut self, steps: i32) -> Option<bool> {
        let most = HIGHEST.saturating_mul(steps);
        for own in self.numbers.iter_mut().take(self.times.count) {
            if own.iter().any(|own| *own > most) {
                self.is_known = false;
                return None;
            }
            for own in own.iter_mut() {
                *own = (*own).max(0);
            }
        }
        self.last.iter_mut().for_each(|own| *own = (*own).max(0));
        Some(self.is_whole)
    }

    /// Makes the first span begin where the last one ended.
    fn close(&mut self, all: usize) {
        if self.times.borders.get(1).is_some_and(|own| *own > self.end) {
            self.times.borders[0] = self.end;
        }
        self.end = self.times.last().saturating_sub(all).min(LATE);
    }

    fn read_tones(&mut self, bits: &mut Bits<'_>, tables: &Tables) {
        self.tones = bits.flag().then(|| {
            (0..tables.fine.count)
                .fold(0, |all, _| u64::wrapping_shl(all, 1) | u64::from(bits.flag()))
        });
    }

    /// Reads a frame that has no levels.
    fn foretold(
        &mut self,
        bits: &mut Bits<'_>,
        books: &LevelBooks,
        (header, tables, form): (&Header, &Tables, Form),
    ) -> Option<bool> {
        self.times = Times::foretold(bits)?;
        let steps = form.steps(bits, self.times.noises());
        self.read_modes(bits, tables);
        let ways = Ways::read(bits, header.ways, self.last_way, form.is_alone)?;
        (self.ways, self.last_way) = (Some(ways), ways.last());
        self.is_whole = true;
        self.read_noise(bits, &books.noise[0], tables, 1, steps);
        self.read_tones(bits, tables);
        // (They begin at a time that is told, or in the next frame.)
        self.tones_from = NEVER;
        if self.tones.is_some() && bits.flag() {
            self.tones_from = Some(bits.count(5)).filter(|own| *own < 31).unwrap_or(NEVER);
        }
        self.set_levels(1);
        self.close(TIMES);
        Some(self.is_whole)
    }

    /// What one channel's numbers stand for.
    fn set_levels(&mut self, steps: i32) {
        for (to, own) in self.levels.iter_mut().zip(&self.numbers).take(self.times.count) {
            for (to, own) in to.iter_mut().zip(own) {
                *to = power(*own, steps);
            }
        }
        for (to, own) in self.noises.iter_mut().zip(&self.noise_numbers) {
            for (to, own) in to.iter_mut().zip(own) {
                *to = single(f64::from(NOISE_TOP.saturating_sub(*own)).exp2());
            }
        }
    }

    /// What the numbers of two channels stand for: how strong both are, and how much stronger the first is.
    fn set_both(&mut self, other: &mut Self, steps: i32) {
        let count = self.times.count;
        for ((one, two), (sum, side)) in self
            .levels
            .iter_mut()
            .zip(&mut other.levels)
            .zip(self.numbers.iter().zip(&other.numbers))
            .take(count)
        {
            for ((one, two), (sum, side)) in one.iter_mut().zip(two).zip(sum.iter().zip(side)) {
                let ratio = part(side.saturating_sub(MIDDLE.saturating_mul(steps)), steps);
                (*one, *two) = split(power(*sum, steps), ratio);
            }
        }
        for ((one, two), (sum, side)) in self
            .noises
            .iter_mut()
            .zip(&mut other.noises)
            .zip(self.noise_numbers.iter().zip(&other.noise_numbers))
        {
            for ((one, two), (sum, side)) in one.iter_mut().zip(two).zip(sum.iter().zip(side)) {
                let ratio = part(side.saturating_sub(MIDDLE), 1);
                (*one, *two) = split(part(NOISE_TOP.saturating_sub(*sum), 1), ratio);
            }
        }
    }
}

/// Two parts of twice a sum, the first being so many times the second.
fn split(sum: f32, ratio: f32) -> (f32, f32) {
    let second = 2.0 * sum / (1.0 + ratio);
    (ratio * second, second)
}

/// Two to the power of so many steps, of which there are one or two for each time that it is doubled.
fn part(own: i32, steps: i32) -> f32 {
    single((f64::from(own) / f64::from(steps)).exp2())
}

/// What a level stands for (4.6.18.3.5).
fn power(own: i32, steps: i32) -> f32 {
    64.0 * part(own, steps)
}

fn bit(all: u32, at: usize) -> bool {
    u32::try_from(at).is_ok_and(|at| all.checked_shr(at).unwrap_or(0) & 1 == 1)
}

/// The next bits as those of a number, the first the lowest.
fn flags(bits: &mut Bits<'_>, count: usize) -> u32 {
    (0..count).fold(0, |all, at| {
        let own = u32::from(bits.flag());
        all | own.wrapping_shl(u32::try_from(at).unwrap_or(0))
    })
}

/// What differs between AAC and USAC in how it is told.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Form {
    /// It is USAC, which has no room for more at the beginning.
    pub(crate) is_unified: bool,
    /// The frame stands alone: nothing says that its first levels are told by those before, as they are not.
    pub(crate) is_alone: bool,
    /// Each span has something to say of its [`Told::shapes`].
    pub(crate) has_shapes: bool,
    pub(crate) stretches: Stretches,
}

/// Whether it is told if high sounds are low ones stretched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Stretches {
    #[default]
    Never,
    Told,
}

impl Form {
    /// Whether high sounds are low ones stretched, and if so, the pitch of a tone whose multiples they are, or 0.
    fn stretch(self, bits: &mut Bits<'_>) -> Option<u8> {
        if self.stretches == Stretches::Never || bits.flag() {
            return None;
        }
        // (Whether to do it with a finer spectrum is for a decoder that has one.)
        bits.skip(1);
        Some(if bits.flag() { bits.small(7) } else { 0 })
    }

    /// Which spans' levels are told by those before, as the bits of a number.
    fn steps(self, bits: &mut Bits<'_>, count: usize) -> u32 {
        if self.is_alone {
            flags(bits, count.saturating_sub(1)).wrapping_shl(1)
        } else {
            flags(bits, count)
        }
    }

    /// The same of a channel's levels and of its noise.
    fn both(self, bits: &mut Bits<'_>, times: &Times) -> (u32, u32) {
        (self.steps(bits, times.count), self.steps(bits, times.noises()))
    }
}

/// Reads what a frame tells of one channel or two, whose sound has so many `times`; and returns whether it can be used, or nothing if
/// it is not what it was.
pub(crate) fn read(
    bits: &mut Bits<'_>,
    books: &LevelBooks,
    (header, tables, form): (&Header, &Tables, Form),
    times: usize,
    one: &mut Told,
    other: Option<&mut Told>,
) -> Option<bool> {
    if !form.is_unified && bits.flag() {
        bits.skip(if other.is_some() { 8 } else { 4 });
    }
    let steps = |times: &Times| if header.is_coarse && !times.is_one { 1 } else { 2 };
    let pairs = |steps: i32| if steps == 1 { &books.coarse } else { &books.fine };
    let start = |steps: i32, by: u8| if steps == 1 { 6 } else { 7u8 }.saturating_sub(by);
    let Some(two) = other else {
        one.stretch = form.stretch(bits);
        if form.is_unified && header.ways > 0 {
            return one.foretold(bits, books, (header, tables, form));
        }
        (one.ways, one.last_way) = (None, 0);
        one.times = Times::read(bits, times)?;
        let (levels, noise) = form.both(bits, &one.times);
        one.read_modes(bits, tables);
        let steps = steps(&one.times);
        one.read_levels(bits, &pairs(steps)[0], tables, start(steps, 0), 1, (levels, form));
        one.read_noise(bits, &books.noise[0], tables, 1, noise);
        one.read_tones(bits, tables);
        let is_known = one.check(steps)?;
        one.set_levels(steps);
        one.close(times);
        return Some(is_known);
    };
    let is_both = bits.flag();
    one.stretch = form.stretch(bits);
    two.stretch = if is_both { one.stretch } else { form.stretch(bits) };
    one.times = Times::read(bits, times)?;
    two.times = if is_both { one.times } else { Times::read(bits, times)? };
    let first = form.both(bits, &one.times);
    let second = form.both(bits, &two.times);
    let (one_steps, two_steps) = (steps(&one.times), steps(&two.times));
    one.read_modes(bits, tables);
    if is_both {
        two.modes = one.modes;
    } else {
        two.read_modes(bits, tables);
    }
    let kind = usize::from(is_both);
    let by = if is_both { 2 } else { 1 };
    let less = u8::from(is_both);
    let two_books = (&pairs(two_steps).get(kind)?, &books.noise.get(kind)?);
    one.read_levels(bits, &pairs(one_steps)[0], tables, start(one_steps, 0), 1, (first.0, form));
    if is_both {
        one.read_noise(bits, &books.noise[0], tables, 1, first.1);
    }
    two.read_levels(bits, two_books.0, tables, start(two_steps, less), by, (second.0, form));
    if !is_both {
        one.read_noise(bits, &books.noise[0], tables, 1, first.1);
    }
    two.read_noise(bits, two_books.1, tables, by, second.1);
    one.read_tones(bits, tables);
    two.read_tones(bits, tables);
    let is_known = one.check(one_steps)? & two.check(two_steps)?;
    if is_both {
        one.set_both(two, one_steps);
    } else {
        one.set_levels(one_steps);
        two.set_levels(two_steps);
    }
    one.close(times);
    two.close(times);
    Some(is_known)
}
