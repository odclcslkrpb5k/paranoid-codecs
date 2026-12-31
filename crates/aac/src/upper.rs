//! High sound made of low (ISO/IEC 14496-3, 4.6.18.6 and 4.6.18.7): copies of low bands with their tones made weaker, each made as strong
//! as it is to be, and noise and tones added.

use crate::OutOfMemory;
use crate::bands::{Borders, Copies, Crosses, HIGH_BANDS, Header, LIMITS, NOISE_BANDS, Tables};
use crate::banks::{BANDS, Banks, Ear, LOW_BANDS, Mouth, Slot};
use crate::foretold::{Past, TIMES};
use crate::lots::LOTS;
use crate::stretch::{self, Stretch};
use crate::told::Told;
use crate::transform::{Pair, real, single, times};

/// Values of a time that levels are told by, at the most: they are two, and four where there is four times as much sound in the end.
const STEP: usize = 4;
/// Values of a band of a frame, at the most.
const SLOTS: usize = TIMES * STEP;
/// Times of the last frame that are still to be heard: high sound can begin and end so much later than the frame.
const LATE: usize = 3;
/// Those before them that a prediction is made from.
const BEFORE: usize = 2;
/// All that are kept, at the most.
const ALL: usize = BEFORE + LATE * STEP + SLOTS;

/// By how much more a part of the bands may be made stronger than all of it on average, in power (4.6.18.7.5): -3 dB, 0, 3 dB, and any.
const LOUDER: [f32; 4] = [0.501_187_2, 1.0, 1.995_262_3, 1e10];
/// None is made stronger by more than this.
const LOUDEST: f32 = 1e10;
/// What limits have taken is given back up to this: 4 dB, in power.
const BACK: f32 = 2.511_886_4;
/// So little that it counts only where there would be nothing.
const LITTLE: f32 = 1e-12;
/// By how much the levels of the last times count, the current first (4.6.18.7.6).
const SMOOTH: [f32; BEFORES + 1] =
    [0.333_333_33, 0.301_502_84, 0.218_169_5, 0.115_163_83, 0.031_830_5];
/// How many before the current one do.
const BEFORES: usize = 4;

/// How much is left of a band's tones: by the number told now, and by whether that before was 0 or 1 (4.6.18.6.2).
fn wanted(mode: u8, before: u8) -> f32 {
    match (mode, before) {
        (0, 1) | (1, 0) => 0.6,
        (0, _) => 0.0,
        (1, _) => 0.75,
        (2, _) => 0.9,
        _ => 0.98,
    }
}

/// By how much bands and noise are taken.
#[derive(Clone, Copy, Debug)]
struct Gains {
    sound: [f32; HIGH_BANDS],
    noise: [f32; HIGH_BANDS],
}

impl Gains {
    const NEW: Self = Self { sound: [0.0; HIGH_BANDS], noise: [0.0; HIGH_BANDS] };
}

/// What the end of a frame leaves for the first times of the next one, where levels follow from low bands.
#[derive(Clone, Copy, Debug)]
struct Ahead {
    noises: [f32; NOISE_BANDS],
    /// The tones of the frame before that one; whether it told any, and the time from which on they are there.
    older: u64,
    has_tones: bool,
    from: usize,
}

impl Ahead {
    const NEW: Self = Self { noises: [0.0; NOISE_BANDS], older: 0, has_tones: false, from: 0 };
}

/// What makes high sounds that are low ones stretched.
#[derive(Clone, Debug)]
struct Far {
    stretch: Stretch,
    /// The frame that was heard last: it is made sound with the next one, as only then all that it stretches to is known.
    held: Vec<Slot>,
    /// The one before it.
    older: Vec<Slot>,
    /// How high the tone is whose multiples all others are, or 0.
    pitch: u8,
    /// The stretched bands, with as many before the frame as [`Upper::slots`] have.
    rows: Vec<Slot>,
}

impl Far {
    /// Other bands follow: what was heard last is stretched again, for them.
    fn start(&mut self, banks: &Banks, tables: &Tables) {
        self.stretch.start(banks, tables.fine.first());
        if self.held.len() < SLOTS {
            self.older.iter().for_each(|row| self.stretch.hear(row));
            self.make(&tables.crosses);
        }
        self.hear();
        self.make(&tables.crosses);
    }

    /// Hears a frame of low bands. (Of one twice as long the second half is only heard with the next one.)
    fn hear(&mut self) {
        let half = SLOTS / 2;
        let all = self.older.iter().skip(half).chain(self.held.iter().take(half));
        all.for_each(|row| self.stretch.hear(row));
    }

    /// Makes a frame of high bands, after those there are.
    fn make(&mut self, crosses: &Crosses) {
        let (frame, is_deep) = (self.held.len(), self.held.len() == SLOTS);
        let all = self.rows.len();
        self.rows.copy_within(frame.min(all).., 0);
        let before = all.saturating_sub(frame);
        let rows = self.rows.get_mut(before..).unwrap_or_default();
        let parts = if is_deep { 24 } else { 12 };
        let pitch = Some((self.pitch, parts)).filter(|own| own.0 >= parts);
        self.stretch.make(crosses, pitch, rows);
        if is_deep {
            stretch::repeat(crosses, rows);
        }
    }
}

/// What a frame is heard of.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Source<'a> {
    Sound(&'a [f32]),
    /// Its bands.
    Rows(&'a [Slot]),
}

impl Source<'_> {
    /// Values of a band.
    fn slots(self, banks: &Banks) -> usize {
        match self {
            Self::Sound(own) => own.len().checked_div(banks.low).unwrap_or(0),
            Self::Rows(own) => own.len(),
        }
    }

    /// Hears all of it.
    fn hear<'b>(self, ear: &mut Ear, banks: &Banks, to: impl Iterator<Item = &'b mut Slot>) {
        match self {
            Self::Sound(own) => {
                for (row, samples) in to.zip(own.chunks_exact(banks.low.max(1))) {
                    row.fill((0.0, 0.0));
                    ear.hear(banks, samples, row);
                }
            }
            Self::Rows(own) => to.zip(own).for_each(|(row, own)| *row = *own),
        }
    }
}

/// One channel's sound, all bands of it.
#[derive(Clone, Debug)]
pub(crate) struct Upper {
    ear: Ear,
    mouth: Mouth,
    slots: Vec<Slot>,
    /// One, if a frame may ever ask for it.
    far: Vec<Far>,
    /// Values of a time.
    step: usize,
    /// Those of the last times, from the newest on.
    gains: [Gains; BEFORES],
    is_new: bool,
    /// How much is left of tones, by band of noise, and the numbers that it was told by.
    left: [f32; NOISE_BANDS],
    modes: [u8; NOISE_BANDS],
    /// The bands that had a tone, as bits: other bands may be told next.
    tones: u64,
    /// How loud low bands were, for levels that follow from that; and the last frame's end.
    past: Past,
    ahead: Ahead,
    /// Whether the frame before ended with something sudden to come.
    is_sudden: bool,
    /// The next numbers by lot, and how far tones have turned, in quarters.
    lot: usize,
    turned: usize,
    first: usize,
}

impl Upper {
    /// That of a sound that has so many bands before.
    pub(crate) fn new(low: usize, can_stretch: bool) -> Result<Self, OutOfMemory> {
        let step = if low < LOW_BANDS / 2 + 1 { STEP } else { STEP / 2 };
        let mut slots = Vec::new();
        let all = TIMES.saturating_add(LATE).saturating_mul(step).saturating_add(BEFORE);
        crate::grow(&mut slots, all, [(0.0, 0.0); BANDS])?;
        let mut far = Vec::new();
        if can_stretch {
            let frame = TIMES.saturating_mul(step);
            let (mut held, mut older, mut rows) = (Vec::new(), Vec::new(), Vec::new());
            crate::grow(&mut held, frame, [(0.0, 0.0); BANDS])?;
            crate::grow(&mut older, frame, [(0.0, 0.0); BANDS])?;
            crate::grow(&mut rows, all, [(0.0, 0.0); BANDS])?;
            far.try_reserve_exact(1).map_err(|_unavailable| OutOfMemory)?;
            far.push(Far { stretch: Stretch::new(frame)?, held, older, pitch: 0, rows });
        }
        Ok(Self {
            ear: Ear::NEW,
            mouth: Mouth::NEW,
            slots,
            far,
            step,
            gains: [Gains::NEW; BEFORES],
            is_new: true,
            left: [0.0; NOISE_BANDS],
            modes: [0; NOISE_BANDS],
            tones: 0,
            past: Past::NEW,
            ahead: Ahead::NEW,
            is_sudden: false,
            lot: 0,
            turned: 0,
            first: LOW_BANDS,
        })
    }

    pub(crate) fn reset(&mut self) {
        self.ear = Ear::NEW;
        self.mouth = Mouth::NEW;
        self.slots.fill([(0.0, 0.0); BANDS]);
        for own in &mut self.far {
            own.stretch.reset();
            own.held.fill([(0.0, 0.0); BANDS]);
            own.older.fill([(0.0, 0.0); BANDS]);
            own.pitch = 0;
            own.rows.fill([(0.0, 0.0); BANDS]);
        }
        self.left = [0.0; NOISE_BANDS];
        self.modes = [0; NOISE_BANDS];
        (self.tones, self.is_sudden, self.turned) = (0, false, 0);
        self.past = Past::NEW;
        self.ahead = Ahead::NEW;
        self.start();
    }

    /// Values of the last frame that are still to be heard.
    fn late(&self) -> usize {
        self.step.saturating_mul(LATE)
    }

    /// Other bands follow.
    pub(crate) fn start(&mut self) {
        (self.is_new, self.lot) = (true, 0);
    }

    /// Hears a frame's sound for others, whose rows follow those that they have.
    pub(crate) fn listen(&mut self, banks: &Banks, sound: &[f32], rows: &mut [Slot]) {
        let sound = Source::Sound(sound);
        let slots = sound.slots(banks).min(rows.len());
        rows.copy_within(slots.., 0);
        let before = rows.len().saturating_sub(slots);
        sound.hear(&mut self.ear, banks, rows.iter_mut().skip(before));
    }

    /// Hears a frame's sound, and makes its high part if that is told.
    pub(crate) fn hear(
        &mut self,
        banks: &Banks,
        sound: Source<'_>,
        told: Option<(&Header, &Tables, &Told)>,
    ) {
        let slots = sound.slots(banks);
        self.slots.copy_within(slots.min(SLOTS).., 0);
        let late = self.late();
        let rows = self.slots.iter_mut().skip(BEFORE.saturating_add(late));
        if let Some(far) = self.far.first_mut() {
            if let Some((_, tables, _)) = told
                && (self.is_new || tables.fine.first() != self.first)
            {
                far.start(banks, tables);
            }
            std::mem::swap(&mut far.older, &mut far.held);
            for (row, own) in rows.zip(&far.older) {
                *row = *own;
            }
            sound.hear(&mut self.ear, banks, far.held.iter_mut());
            far.hear();
            if let Some((_, tables, told)) = told {
                far.pitch = told.stretch.unwrap_or(0);
                far.make(&tables.crosses);
            } else {
                far.stretch.next();
            }
        } else {
            sound.hear(&mut self.ear, banks, rows);
        }
        if let Some((header, tables, told)) = told {
            self.copy(header, tables, told, slots);
            self.adjust(header, tables, told);
        }
    }

    /// The frame's values, some times late: those that are heard now, and those after them.
    pub(crate) fn heard(&self) -> &[Slot] {
        self.slots.get(BEFORE..).unwrap_or_default()
    }

    /// The samples of other values.
    pub(crate) fn speak_of(&mut self, banks: &Banks, rows: &[Slot], to: &mut [f32], each: usize) {
        for (to, row) in to.chunks_exact_mut(each.max(1)).zip(rows) {
            self.mouth.speak(banks, row, to);
        }
    }

    /// The frame's samples: 64 for each slot, or 32 where the sound has no more.
    pub(crate) fn speak(&mut self, banks: &Banks, to: &mut [f32], each: usize) {
        let rows = self.slots.iter().skip(BEFORE);
        for (to, row) in to.chunks_exact_mut(each.max(1)).zip(rows) {
            self.mouth.speak(banks, row, to);
        }
    }
}

/// How values follow from the two before them: what is added of each makes them weaker the more they are tones (4.6.18.6.1). In 64 bits,
/// as it is made of what is left of sums that are nearly the same.
fn foretell(slots: &[Slot], band: usize) -> [Pair; 2] {
    type Wide = (f64, f64);
    // (One value times the other's mirror image.)
    let of = |one: Wide, other: Wide| {
        (one.0 * other.0 + one.1 * other.1, one.1 * other.0 - one.0 * other.1)
    };
    let add = |to: &mut Wide, own: Wide| *to = (to.0 + own.0, to.1 + own.1);
    let (mut next, mut far, mut before) = ((0.0, 0.0), (0.0, 0.0), (0.0, 0.0));
    let (mut own, mut last) = (0.0f64, 0.0f64);
    let mut two: [Wide; 2] = [(0.0, 0.0); 2];
    for (at, slot) in slots.iter().enumerate() {
        let now = slot.get(band).copied().unwrap_or_default();
        let now = (f64::from(now.0), f64::from(now.1));
        if at >= BEFORE {
            let [one, other] = two;
            add(&mut next, of(now, one));
            add(&mut far, of(now, other));
            add(&mut before, of(one, other));
            own += of(one, one).0;
            last += of(other, other).0;
        }
        two = [now, two[0]];
    }
    let all = own * last - of(before, before).0 / (1.0 + 1e-6);
    let mut second = (0.0, 0.0);
    if all != 0.0 {
        let up = (next.0 * before.0 - next.1 * before.1, next.0 * before.1 + next.1 * before.0);
        second = ((up.0 - far.0 * own) / all, (up.1 - far.1 * own) / all);
    }
    let mut first = (0.0, 0.0);
    if own != 0.0 {
        let up = of(second, before);
        first = (-(next.0 + up.0) / own, -(next.1 + up.1) / own);
    }
    // (Whatever is as strong as this, or not a number, is of no use.)
    let is_good = |own: Wide| of(own, own).0 < 16.0;
    if is_good(first) && is_good(second) {
        [first, second].map(|own| (single(own.0), single(own.1)))
    } else {
        [(0.0, 0.0); 2]
    }
}

/// The parts in which bands are seen to it that they are not too loud: by whether they are copies.
fn limits<'a>(tables: &'a Tables, told: &Told) -> &'a Borders<{ LIMITS + 1 }> {
    if told.stretch.is_some() { &tables.other_limits } else { &tables.limits }
}

/// Puts stretched bands where they are to be, with their tones made weaker.
fn stretched(
    far: &[Slot],
    to: &mut [Slot],
    (first, last): (usize, usize),
    left: impl Fn(usize) -> f32,
    range: std::ops::Range<usize>,
) {
    for band in first..last {
        let own = left(band);
        let [one, two] = foretell(far, band).map(|by| (by.0 * own, by.1 * own));
        let two = (two.0 * own, two.1 * own);
        let mut before = [(0.0, 0.0); BEFORE];
        for ((at, to), row) in (0..range.end).zip(to.iter_mut()).zip(far) {
            let now = row.get(band).copied().unwrap_or_default();
            if at >= range.start
                && let Some(to) = to.get_mut(band)
            {
                let (first, second) = (times(one, before[0]), times(two, before[1]));
                *to = (now.0 + first.0 + second.0, now.1 + first.1 + second.1);
            }
            before = [now, before[0]];
        }
    }
}

impl Upper {
    /// Copies low bands to where high ones are.
    fn copy(&mut self, header: &Header, tables: &Tables, told: &Told, slots: usize) {
        let start = tables.fine.first();
        let from = told.times.first().saturating_mul(self.step);
        let mut heard = [[(0.0, 0.0); BANDS]; STEP * LATE];
        let was = self.first..start;
        if !was.is_empty() {
            // (What was high sound is not what low bands had. But what is still to be heard of it is kept.)
            let late = self.late();
            let rows = self.slots.iter_mut().take(BEFORE.saturating_add(late));
            for (at, row) in rows.enumerate() {
                if let Some(kept) = at.checked_sub(BEFORE).and_then(|at| heard.get_mut(at)) {
                    *kept = *row;
                }
                row.get_mut(was.clone()).unwrap_or_default().fill((0.0, 0.0));
            }
        }
        self.first = start;
        for ((left, before), mode) in self.left.iter_mut().zip(&mut self.modes).zip(told.modes) {
            let own = wanted(mode, *before);
            let (new, old) = if own < *left { (0.75, 0.25) } else { (0.906_25, 0.093_75) };
            let own = new * own + old * *left;
            *left = if own < 0.015_625 { 0.0 } else { own.min(0.996_093_75) };
            *before = mode;
        }
        let all = BEFORE.saturating_add(self.late()).saturating_add(slots);
        let Some(rows) = self.slots.get_mut(..all) else { return };
        let to = told.times.last().saturating_mul(self.step).saturating_add(BEFORE);
        if told.stretch.is_some()
            && let Some(far) = self.far.first()
        {
            let from = from.saturating_add(BEFORE);
            let left = |band: usize| self.left.get(tables.noise.find(band)).copied().unwrap_or(0.0);
            stretched(&far.rows, rows, (start, tables.fine.last()), left, from..to);
            for row in rows.iter_mut().take(to).skip(from) {
                row.iter_mut().skip(tables.fine.last()).for_each(|own| *own = (0.0, 0.0));
            }
            Self::keep(rows, &heard, was.is_empty(), from.saturating_sub(BEFORE));
            return;
        }
        let by = match header.copies {
            Copies::AsTheyAre => [1.0; LOW_BANDS],
            Copies::Even => {
                even(rows.get(from.saturating_add(BEFORE)..to).unwrap_or_default(), tables.low)
            }
        };
        let mut known = [None; LOW_BANDS];
        let mut end = start;
        for patch in tables.patches.iter().filter(|own| own.count > 0) {
            for band in 0..patch.count {
                let (low, high) = (patch.from.saturating_add(band), patch.to.saturating_add(band));
                let Some(known) = known.get_mut(low) else { continue };
                let [one, two] = *known.get_or_insert_with(|| foretell(rows, low));
                let left = self.left.get(tables.noise.find(high)).copied().unwrap_or(0.0);
                let by = by.get(low).copied().unwrap_or(1.0);
                let one = (one.0 * left, one.1 * left);
                let two = (two.0 * left * left, two.1 * left * left);
                let mut before = [(0.0, 0.0); BEFORE];
                for (at, row) in (from..to).zip(rows.iter_mut().skip(from)) {
                    let now = row.get(low).copied().unwrap_or_default();
                    if at >= from.saturating_add(BEFORE) {
                        let (first, second) = (times(one, before[0]), times(two, before[1]));
                        if let Some(own) = row.get_mut(high) {
                            *own = (
                                (now.0 + first.0 + second.0) * by,
                                (now.1 + first.1 + second.1) * by,
                            );
                        }
                    }
                    before = [now, before[0]];
                }
            }
            end = patch.to.saturating_add(patch.count);
        }
        for row in rows.iter_mut().take(to).skip(from.saturating_add(BEFORE)) {
            row.iter_mut().skip(end).for_each(|own| *own = (0.0, 0.0));
        }
        Self::keep(rows, &heard, was.is_empty(), from);
    }

    /// Puts back what is still to be heard of a frame that had other bands.
    fn keep(rows: &mut [Slot], heard: &[Slot], is_same: bool, count: usize) {
        if !is_same {
            for (row, kept) in rows.iter_mut().skip(BEFORE).zip(heard).take(count) {
                *row = *kept;
            }
        }
    }

    /// Makes each band as strong as it is to be.
    fn adjust(&mut self, header: &Header, tables: &Tables, told: &Told) {
        let count = tables.fine.last().saturating_sub(tables.fine.first());
        let times = &told.times;
        let limits = limits(tables, told);
        // (For each band with a tone in it when that begins; those that were there before go on.)
        let mut tones = [usize::MAX; HIGH_BANDS];
        let one = |at: usize| u32::try_from(at).map_or(0, |at| 1u64.checked_shl(at).unwrap_or(0));
        let mut now = 0u64;
        for (band, range) in tables.fine.bands() {
            if told.tones.unwrap_or(0)
                & one(tables.fine.count.saturating_sub(band).saturating_sub(1))
                != 0
            {
                let middle = range.start.saturating_add(range.end).wrapping_shr(1);
                let is_on = self.tones & one(middle) != 0;
                now |= one(middle);
                let from = if is_on || times.change == usize::MAX { 0 } else { times.change };
                if let Some(own) = tones.get_mut(middle.saturating_sub(self.first)) {
                    *own = from;
                }
            }
        }
        self.follow_ways(header, tables, told, now);
        let last = told.noises.get(times.noises().saturating_sub(1)).copied().unwrap_or_default();
        self.ahead = Ahead {
            older: self.tones,
            has_tones: told.tones.is_some(),
            from: told
                .tones_from
                .checked_sub(TIMES)
                .filter(|own| *own < TIMES && told.tones_from != times.last())
                .unwrap_or(0),
            noises: last,
        };
        self.tones = now;
        if told.ways.is_some() {
            self.is_sudden = false;
            return;
        }
        self.past.end();
        for (span, (from, to, is_fine, noise)) in times.spans().enumerate() {
            let rows = from.saturating_mul(self.step).saturating_add(BEFORE)
                ..to.saturating_mul(self.step).saturating_add(BEFORE);
            let is_sudden = span == times.change || (span == 0 && self.is_sudden);
            let bands = tables.steps(is_fine);
            let shape = told.shapes.get(span).copied().unwrap_or(0);
            let mut own = Span { is_sudden, shape, ..self.span(rows.clone(), count) };
            let levels = told.levels.get(span).unwrap_or(&[0.0; HIGH_BANDS]);
            let noises = told.noises.get(noise).unwrap_or(&[0.0; NOISE_BANDS]);
            let is_on = |at: usize| tones.get(at).is_some_and(|own| *own <= span);
            let level = |(band, _): (usize, usize)| levels.get(band).copied().unwrap_or(0.0);
            own.fill(header, tables, (bands, limits), (noises, level, is_on));
            self.apply(rows, &own, is_sudden || header.is_sudden);
        }
        self.is_sudden = times.change == times.count;
    }

    /// Makes each band as strong as follows from low ones, time by time: of a frame that tells only how, and of what the last one of that
    /// sort has left at the beginning of another.
    fn follow_ways(&mut self, header: &Header, tables: &Tables, told: &Told, now: u64) {
        let count = tables.fine.last().saturating_sub(tables.fine.first());
        let limits = limits(tables, told);
        let is_after = self.past.is_on();
        let lead = if is_after { told.times.first() } else { 0 };
        let from = if is_after { 0 } else { told.times.first() };
        let mut all = [self.past.last; TIMES];
        let mut to = lead;
        if let Some(ways) = &told.ways {
            let rows = self.slots.get(BEFORE..).unwrap_or_default();
            all = self.past.levels(ways, rows, self.step, (tables.fine.first(), from));
            to = TIMES;
        }
        let ahead = self.ahead;
        let has = |all: u64, band: usize| {
            u32::try_from(band).is_ok_and(|band| all.checked_shr(band).unwrap_or(0) & 1 == 1)
        };
        for ((time, levels), first) in
            (0..to).zip(&all).skip(from).zip(std::iter::repeat(self.first))
        {
            // (The first ones can still have the tones and the noise of the frame before.)
            let is_early = time < lead;
            let is_old = is_early && (ahead.has_tones || told.ways.is_none());
            let (tones, before, start) = if is_old {
                (self.tones, ahead.older, ahead.from)
            } else {
                (now, self.tones, told.tones_from)
            };
            // (Noise can change even before those are over.)
            let noises = if is_early && told.times.noise_at(time) == 0 {
                Some(&ahead.noises)
            } else {
                told.noises.get(told.times.noise_at(time))
            };
            let rows = time.saturating_mul(self.step).saturating_add(BEFORE);
            let rows = rows..rows.saturating_add(self.step);
            let mut own = self.span(rows.clone(), count);
            let is_on = |at: usize| {
                let band = at.saturating_add(first);
                has(tones, band) && (time >= start || has(before, band))
            };
            let level = |(_, at): (usize, usize)| levels.of(at);
            own.fill(
                header,
                tables,
                (&tables.coarse, limits),
                (noises.unwrap_or(&[0.0; NOISE_BANDS]), level, is_on),
            );
            self.apply(rows, &own, header.is_sudden);
        }
    }

    /// Some values' strength, before it is said what it is to be.
    fn span(&self, rows: std::ops::Range<usize>, count: usize) -> Span {
        let mut there = [0.0; HIGH_BANDS];
        self.measure(rows, &mut there, count);
        Span {
            wanted: [0.0; HIGH_BANDS],
            there,
            gains: Gains::NEW,
            tones: [0.0; HIGH_BANDS],
            count,
            is_sudden: false,
            shape: 0,
        }
    }

    /// How strong bands are.
    fn measure(&self, rows: std::ops::Range<usize>, to: &mut [f32; HIGH_BANDS], count: usize) {
        let rows = self.slots.get(rows).unwrap_or_default();
        for row in rows {
            for (to, own) in to.iter_mut().zip(row.iter().skip(self.first)).take(count) {
                *to += own.0 * own.0 + own.1 * own.1;
            }
        }
        let by = 1.0 / f32::from(u16::try_from(rows.len()).unwrap_or(1).max(1));
        for own in to.iter_mut() {
            *own *= by;
        }
    }

    /// Makes bands as strong as they are to be, and adds noise and tones to them.
    fn apply(&mut self, rows: std::ops::Range<usize>, own: &Span, is_at_once: bool) {
        if self.is_new {
            self.gains = [own.gains; BEFORES];
            self.is_new = false;
        }
        let turned = self.turned;
        for row in self.slots.get_mut(rows.clone()).unwrap_or_default() {
            let mut now = own.gains;
            if !is_at_once {
                let own = now.sound.iter_mut().chain(&mut now.noise);
                own.for_each(|own| *own *= SMOOTH[0]);
                for (before, by) in self.gains.iter().zip(SMOOTH.iter().skip(1)) {
                    let before = before.sound.iter().chain(&before.noise);
                    for (to, own) in now.sound.iter_mut().chain(&mut now.noise).zip(before) {
                        *to += own * by;
                    }
                }
            }
            self.gains.rotate_right(1);
            self.gains[0] = own.gains;
            let turned = self.turned;
            self.turned = self.turned.wrapping_add(1);
            let values = row.iter_mut().skip(self.first).take(own.count);
            let gains = now.sound.iter().zip(&now.noise).zip(&own.tones);
            for (at, (value, ((gain, noise), tone))) in values.zip(gains).enumerate() {
                self.lot = self.lot.wrapping_add(1) & 511;
                let mut more = (0.0, 0.0);
                if *tone > 0.0 {
                    if own.shape == 0 {
                        more = tone_of(*tone, turned, self.first.wrapping_add(at));
                    }
                } else if !own.is_sudden {
                    let lot = LOTS.get(self.lot).copied().unwrap_or_default();
                    more = (lot.0 * noise, lot.1 * noise);
                }
                *value = (value.0 * gain + more.0, value.1 * gain + more.1);
            }
        }
        if own.shape > 0 {
            let rows = self.slots.get_mut(rows).unwrap_or_default();
            follow(rows, self.first, own);
            for (row, turned) in rows.iter_mut().zip(turned..turned.saturating_add(ALL)) {
                let values = row.iter_mut().zip(0..BANDS).skip(self.first).zip(&own.tones);
                for ((value, band), tone) in values.filter(|own| *own.1 > 0.0) {
                    let more = tone_of(*tone, turned, band);
                    *value = (value.0 + more.0, value.1 + more.1);
                }
            }
        }
    }
}

/// A tone's value in a band at a time: it turns by a quarter each time.
fn tone_of(tone: f32, turned: usize, band: usize) -> Pair {
    let is_back = turned & 2 != 0;
    if turned & 1 == 0 {
        (if is_back { -tone } else { tone }, 0.0)
    } else {
        (0.0, if is_back == (band & 1 == 1) { tone } else { -tone })
    }
}

/// How closely high sound follows low sound, by the number told (ISO/IEC 23003-3, 7.5.5.2): as much, twice, four times.
const CLOSE: [f32; 4] = [0.0, 1.0, 2.0, 4.0];
/// It is made no weaker than this by it.
const WEAKEST: f32 = 0.2;
/// So little that it counts only where there would be nothing, here.
const NOTHING: f32 = 1e-6;

/// Makes high sound louder and less loud with the low sound, all of it together staying as loud as it is.
fn follow(rows: &mut [Slot], first: usize, own: &Span) {
    let close = CLOSE.get(usize::from(own.shape)).copied().unwrap_or(0.0);
    let power =
        |own: &[Pair]| own.iter().fold(0.0f32, |all, own| all + (own.0 * own.0 + own.1 * own.1));
    let mut low = [0.0f32; ALL];
    let mut all = 0.0f32;
    for (to, row) in low.iter_mut().zip(rows.iter()) {
        *to = power(row.get(..first).unwrap_or_default());
        all += *to;
    }
    let count = f32::from(u16::try_from(rows.len()).unwrap_or(0));
    let (mut before, mut after) = (0.0f32, NOTHING);
    for (own_low, row) in low.iter_mut().zip(rows.iter()) {
        let by = (*own_low * count / (all + NOTHING)).sqrt();
        *own_low = (1.0 + close * (by - 1.0)).max(WEAKEST);
        let high = power(row.get(first..first.saturating_add(own.count)).unwrap_or_default());
        before += high;
        after += high * *own_low * *own_low;
    }
    let back = (before / after).sqrt();
    for (by, row) in low.iter().zip(rows) {
        for own in row.iter_mut().skip(first).take(own.count) {
            *own = (own.0 * by * back, own.1 * by * back);
        }
    }
}

/// Numbers of a curve of the third degree.
const DEGREES: usize = 4;

/// By how much each low band is taken so that none stands out from the others (ISO/IEC 23003-3, 7.5.5.1, `preFlattening`): a curve of the
/// third degree is laid through how loud they are.
fn even(rows: &[Slot], count: usize) -> [f32; LOW_BANDS] {
    let mut by = [1.0; LOW_BANDS];
    if rows.is_empty() || count == 0 {
        return by;
    }
    let mut loud = [0.0f64; LOW_BANDS];
    for row in rows {
        for (to, own) in loud.iter_mut().zip(row) {
            *to += f64::from(own.0 * own.0 + own.1 * own.1);
        }
    }
    let mut middle = 0.0;
    for own in loud.iter_mut().take(count) {
        *own = 10.0 * (*own / real(rows.len()) + 1.0).log10();
        middle += *own / real(count);
    }
    // (The sums that the best curve follows from, each line with what it is to be at its end.)
    let mut lines = [[0.0f64; DEGREES + 1]; DEGREES];
    for (at, own) in (0..count).zip(&loud) {
        let mut one = 1.0;
        for line in &mut lines {
            let mut other = one;
            for to in line.iter_mut().take(DEGREES) {
                *to += other;
                other *= real(at);
            }
            line[DEGREES] += one * own;
            one *= real(at);
        }
    }
    let curve = solve(lines);
    for (at, to) in (0..count).zip(&mut by) {
        let own = curve.iter().rev().fold(0.0, |all, own| all * real(at) + own);
        *to = single(((middle - own) / 20.0 * std::f64::consts::LOG2_10).exp2());
    }
    by
}

/// What numbers fulfil all lines.
fn solve(mut lines: [[f64; DEGREES + 1]; DEGREES]) -> [f64; DEGREES] {
    for at in 0..DEGREES {
        let Some((line, below)) = lines.get_mut(at..).and_then(<[_]>::split_first_mut) else {
            break;
        };
        let first = line.get(at).copied().unwrap_or(0.0);
        if first.abs() < f64::from(NOTHING) {
            // (There are fewer bands than numbers: those beyond are 0.)
            *line = [0.0; DEGREES + 1];
            continue;
        }
        for own in line.iter_mut() {
            *own /= first;
        }
        for other in below {
            let by = other.get(at).copied().unwrap_or(0.0);
            for (to, own) in other.iter_mut().zip(line.iter()) {
                *to -= by * own;
            }
        }
    }
    let mut own = [0.0; DEGREES];
    for at in (0..DEGREES).rev() {
        let Some(line) = lines.get(at) else { continue };
        let rest = line.iter().zip(&own).skip(at).skip(1);
        let rest = rest.fold(0.0, |all, (by, own)| all + by * own);
        if let Some(to) = own.get_mut(at) {
            *to = line[DEGREES] - rest;
        }
    }
    own
}

/// How strong bands are to be in a span, and what makes them so: all in power, until it is applied.
struct Span {
    wanted: [f32; HIGH_BANDS],
    there: [f32; HIGH_BANDS],
    gains: Gains,
    tones: [f32; HIGH_BANDS],
    count: usize,
    is_sudden: bool,
    shape: u8,
}

impl Span {
    /// Says how strong each band is to be, from the levels of some bands (by their number, and by the place of each of the bank from the first
    /// high one on), from how much noise there is, and from which have a tone.
    fn fill(
        &mut self,
        header: &Header,
        tables: &Tables,
        (bands, limits): (&Borders<{ HIGH_BANDS + 1 }>, &Borders<{ LIMITS + 1 }>),
        (noises, level, is_on): (
            &[f32; NOISE_BANDS],
            impl Fn((usize, usize)) -> f32,
            impl Fn(usize) -> bool,
        ),
    ) {
        let first = tables.fine.first();
        for (band, range) in bands.bands() {
            let (start, end) = (range.start.saturating_sub(first), range.end.saturating_sub(first));
            if !header.is_single {
                self.even(start..end);
            }
            let has_tone = (start..end).any(&is_on);
            for at in start..end {
                let noise = tables.noise.find(at.saturating_add(first));
                let noise = noises.get(noise).copied().unwrap_or(0.0);
                self.set(at, level((band, at)), noise, has_tone, is_on(at));
            }
        }
        self.limit(limits, LOUDER.get(header.limiter_gains).copied().unwrap_or(LOUDEST));
    }

    /// Takes some bands as one.
    fn even(&mut self, range: std::ops::Range<usize>) {
        let own = self.there.get_mut(range).unwrap_or_default();
        let count = f32::from(u8::try_from(own.len()).unwrap_or(1).max(1));
        let all = own.iter().sum::<f32>() / count;
        own.fill(all);
    }

    /// What a band takes (4.6.18.7.4).
    fn set(&mut self, at: usize, level: f32, noise: f32, has_tone: bool, is_tone: bool) {
        let there = self.there.get(at).copied().unwrap_or(0.0) + 1.0;
        let of_all = noise / (1.0 + noise);
        let gain = if has_tone {
            level * of_all / there
        } else if self.is_sudden {
            level / there
        } else {
            level / (there * (1.0 + noise))
        };
        let slots =
            (self.wanted.get_mut(at), self.gains.sound.get_mut(at), self.gains.noise.get_mut(at));
        if let (Some(wanted), Some(sound), Some(more)) = slots {
            (*wanted, *sound, *more) = (level, gain, level * of_all);
        }
        if let Some(tone) = self.tones.get_mut(at).filter(|_| is_tone) {
            *tone = level / (1.0 + noise);
        }
    }

    /// Sees to it that no band is much louder than those next to it, and that all together are as loud as they are to be; and takes the
    /// root of all.
    fn limit(&mut self, limits: &Borders<{ LIMITS + 1 }>, louder: f32) {
        for (_, range) in limits.bands() {
            let sum = |own: &[f32; HIGH_BANDS]| {
                own.get(range.clone()).unwrap_or_default().iter().sum::<f32>() + LITTLE
            };
            let wanted = sum(&self.wanted);
            let most = (wanted / sum(&self.there) * louder).min(LOUDEST);
            let mut all = LITTLE;
            for at in range.clone() {
                let slots = (
                    self.gains.sound.get_mut(at),
                    self.gains.noise.get_mut(at),
                    self.tones.get(at),
                    self.there.get(at),
                );
                let (Some(sound), Some(noise), Some(tone), Some(there)) = slots else { continue };
                if *sound > most {
                    *noise *= most / *sound;
                    *sound = most;
                }
                all += *sound * there;
                if *tone > 0.0 {
                    all += tone;
                } else if !self.is_sudden {
                    all += *noise;
                }
            }
            let back = (wanted / all).min(BACK);
            for own in [&mut self.gains.sound, &mut self.gains.noise, &mut self.tones] {
                let own = own.get_mut(range.clone()).unwrap_or_default();
                for own in own.iter_mut() {
                    *own = (*own * back).sqrt();
                }
            }
        }
        // (Those that no part has: there is no sound in them.)
        for own in [&mut self.gains.sound, &mut self.gains.noise, &mut self.tones] {
            own.iter_mut().skip(limits.last()).for_each(|own| *own = 0.0);
        }
    }
}
