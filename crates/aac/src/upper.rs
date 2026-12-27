//! High sound made of low (ISO/IEC 14496-3, 4.6.18.6 and 4.6.18.7): copies of low bands with their tones made weaker, each made as strong
//! as it is to be, and noise and tones added.

use crate::OutOfMemory;
use crate::bands::{HIGH_BANDS, Header, NOISE_BANDS, Tables};
use crate::banks::{BANDS, Banks, Ear, LOW_BANDS, Mouth, Slot};
use crate::lots::LOTS;
use crate::told::Told;
use crate::transform::{Pair, times};

/// Values of a band of a frame.
const SLOTS: usize = 32;
/// Those of the last frame that are still to be heard: high sound can begin and end so much later than the frame.
const LATE: usize = 6;
/// Those before them that a prediction is made from.
const BEFORE: usize = 2;
/// All that are kept.
const ALL: usize = BEFORE + LATE + SLOTS;
/// Values of a time that levels are told by.
const STEP: usize = 2;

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

/// One channel's sound, all bands of it.
#[derive(Clone, Debug)]
pub(crate) struct Upper {
    ear: Ear,
    mouth: Mouth,
    slots: Vec<Slot>,
    /// Those of the last times, from the newest on.
    gains: [Gains; BEFORES],
    is_new: bool,
    /// How much is left of tones, by band of noise, and the numbers that it was told by.
    left: [f32; NOISE_BANDS],
    modes: [u8; NOISE_BANDS],
    tones: u64,
    /// Whether the frame before ended with something sudden to come.
    is_sudden: bool,
    /// The next numbers by lot, and how far tones have turned, in quarters.
    lot: usize,
    turned: usize,
    first: usize,
}

impl Upper {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        let mut slots = Vec::new();
        crate::grow(&mut slots, ALL, [(0.0, 0.0); BANDS])?;
        Ok(Self {
            ear: Ear::NEW,
            mouth: Mouth::NEW,
            slots,
            gains: [Gains::NEW; BEFORES],
            is_new: true,
            left: [0.0; NOISE_BANDS],
            modes: [0; NOISE_BANDS],
            tones: 0,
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
        self.left = [0.0; NOISE_BANDS];
        self.modes = [0; NOISE_BANDS];
        (self.tones, self.is_sudden, self.turned) = (0, false, 0);
        self.start();
    }

    /// Other bands follow.
    pub(crate) fn start(&mut self) {
        (self.is_new, self.lot) = (true, 0);
    }

    /// Hears a frame's sound, and makes its high part if that is told.
    pub(crate) fn hear(
        &mut self,
        banks: &Banks,
        sound: &[f32],
        told: Option<(&Header, &Tables, &Told)>,
    ) {
        let slots = sound.len() / LOW_BANDS;
        self.slots.copy_within(slots.min(SLOTS).., 0);
        let rows = self.slots.iter_mut().skip(ALL.saturating_sub(SLOTS));
        for (row, samples) in rows.zip(sound.as_chunks().0) {
            let (low, high) = row.split_at_mut(LOW_BANDS);
            low.copy_from_slice(&self.ear.hear(banks, samples));
            high.fill((0.0, 0.0));
        }
        if let Some((header, tables, told)) = told {
            self.copy(tables, told, slots);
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

/// How values follow from the two before them: what is added of each makes them weaker the more they are tones (4.6.18.6.1).
fn foretell(slots: &[Slot], band: usize) -> [Pair; 2] {
    let (mut next, mut far) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
    let (mut own, mut last) = (0.0f32, 0.0f32);
    let mut before = (0.0f32, 0.0f32);
    let mut two = [(0.0f32, 0.0f32); 2];
    for (at, slot) in slots.iter().enumerate() {
        let now = slot.get(band).copied().unwrap_or_default();
        if at >= BEFORE {
            let [one, other] = two;
            next = add(next, now, one);
            far = add(far, now, other);
            before = add(before, one, other);
            own += one.0 * one.0 + one.1 * one.1;
            last += other.0 * other.0 + other.1 * other.1;
        }
        two = [now, two[0]];
    }
    let all = own * last - (before.0 * before.0 + before.1 * before.1) / (1.0 + 1e-6);
    let mut second = (0.0, 0.0);
    if all != 0.0 {
        let up = times(next, before);
        second = ((up.0 - far.0 * own) / all, (up.1 - far.1 * own) / all);
    }
    let mut first = (0.0, 0.0);
    if own != 0.0 {
        let up = times(second, (before.0, -before.1));
        first = (-(next.0 + up.0) / own, -(next.1 + up.1) / own);
    }
    // (Whatever is as strong as this, or not a number, is of no use.)
    let is_good = |own: Pair| own.0 * own.0 + own.1 * own.1 < 16.0;
    if is_good(first) && is_good(second) { [first, second] } else { [(0.0, 0.0); 2] }
}

/// Adds one value times the other's mirror image.
fn add(to: Pair, one: Pair, other: Pair) -> Pair {
    let more = times(one, (other.0, -other.1));
    (to.0 + more.0, to.1 + more.1)
}

impl Upper {
    /// Copies low bands to where high ones are.
    fn copy(&mut self, tables: &Tables, told: &Told, slots: usize) {
        let start = tables.fine.first();
        let from = told.times.first().saturating_mul(STEP);
        let mut heard = [[(0.0, 0.0); BANDS]; LATE];
        let was = self.first..start;
        if !was.is_empty() {
            // (What was high sound is not what low bands had. But what is still to be heard of it is kept.)
            let rows = self.slots.iter_mut().take(BEFORE.saturating_add(LATE));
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
        let all = BEFORE.saturating_add(LATE).saturating_add(slots);
        let Some(rows) = self.slots.get_mut(..all) else { return };
        let to = told.times.last().saturating_mul(STEP).saturating_add(BEFORE);
        let mut known = [None; LOW_BANDS];
        let mut end = start;
        for patch in tables.patches.iter().filter(|own| own.count > 0) {
            for band in 0..patch.count {
                let (low, high) = (patch.from.saturating_add(band), patch.to.saturating_add(band));
                let Some(known) = known.get_mut(low) else { continue };
                let [one, two] = *known.get_or_insert_with(|| foretell(rows, low));
                let left = self.left.get(tables.noise.find(high)).copied().unwrap_or(0.0);
                let one = (one.0 * left, one.1 * left);
                let two = (two.0 * left * left, two.1 * left * left);
                let mut before = [(0.0, 0.0); BEFORE];
                for (at, row) in rows.iter_mut().enumerate().take(to).skip(from) {
                    let now = row.get(low).copied().unwrap_or_default();
                    if at >= from.saturating_add(BEFORE) {
                        let (first, second) = (times(one, before[0]), times(two, before[1]));
                        if let Some(own) = row.get_mut(high) {
                            *own = (now.0 + first.0 + second.0, now.1 + first.1 + second.1);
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
        if !was.is_empty() {
            for (row, kept) in rows.iter_mut().skip(BEFORE).zip(&heard).take(from) {
                *row = *kept;
            }
        }
    }

    /// Makes each band as strong as it is to be.
    fn adjust(&mut self, header: &Header, tables: &Tables, told: &Told) {
        let count = tables.fine.last().saturating_sub(tables.fine.first());
        let times = &told.times;
        // (For each band with a tone in it when that begins; those that were there before go on.)
        let mut tones = [usize::MAX; HIGH_BANDS];
        for (band, range) in tables.fine.bands() {
            let bit = tables.fine.count.saturating_sub(band).saturating_sub(1);
            let is_in = |all: u64| {
                u32::try_from(bit).is_ok_and(|bit| all.checked_shr(bit).unwrap_or(0) & 1 == 1)
            };
            if is_in(told.tones) {
                let middle = range.start.saturating_add(range.end).wrapping_shr(1);
                let from =
                    if is_in(self.tones) || times.change == usize::MAX { 0 } else { times.change };
                if let Some(own) = tones.get_mut(middle.saturating_sub(self.first)) {
                    *own = from;
                }
            }
        }
        self.tones = told.tones;
        for (span, (from, to, is_fine, noise)) in times.spans().enumerate() {
            let rows = from.saturating_mul(STEP).saturating_add(BEFORE)
                ..to.saturating_mul(STEP).saturating_add(BEFORE);
            let is_sudden = span == times.change || (span == 0 && self.is_sudden);
            let bands = tables.steps(is_fine);
            let mut there = [0.0; HIGH_BANDS];
            self.measure(rows.clone(), &mut there, count);
            let mut own = Span {
                wanted: [0.0; HIGH_BANDS],
                there,
                gains: Gains::NEW,
                tones: [0.0; HIGH_BANDS],
                count,
                is_sudden,
            };
            let levels = told.levels.get(span).unwrap_or(&[0.0; HIGH_BANDS]);
            let noises = told.noises.get(noise).unwrap_or(&[0.0; NOISE_BANDS]);
            for ((_, range), level) in bands.bands().zip(levels) {
                let start = range.start.saturating_sub(self.first);
                let end = range.end.saturating_sub(self.first);
                if !header.is_single {
                    own.even(start..end);
                }
                let mut all = tones.iter().take(end).skip(start);
                let has_tone = all.any(|own| *own <= span);
                for at in start..end {
                    let noise = tables.noise.find(at.saturating_add(self.first));
                    let noise = noises.get(noise).copied().unwrap_or(0.0);
                    let is_tone = tones.get(at).is_some_and(|own| *own <= span);
                    own.set(at, *level, noise, has_tone, is_tone);
                }
            }
            own.limit(tables, LOUDER.get(header.limiter_gains).copied().unwrap_or(LOUDEST));
            self.apply(rows, &own, is_sudden || header.is_sudden);
        }
        self.is_sudden = times.change == times.count;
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
        for row in self.slots.get_mut(rows).unwrap_or_default() {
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
            let is_back = self.turned & 2 != 0;
            let is_side = self.turned & 1 != 0;
            self.turned = self.turned.wrapping_add(1);
            let values = row.iter_mut().skip(self.first).take(own.count);
            let gains = now.sound.iter().zip(&now.noise).zip(&own.tones);
            for (at, (value, ((gain, noise), tone))) in values.zip(gains).enumerate() {
                self.lot = self.lot.wrapping_add(1) & 511;
                let mut more = (0.0, 0.0);
                if *tone > 0.0 {
                    let is_odd = self.first.wrapping_add(at) & 1 == 1;
                    if is_side {
                        more.1 = if is_back == is_odd { *tone } else { -*tone };
                    } else {
                        more.0 = if is_back { -*tone } else { *tone };
                    }
                } else if !own.is_sudden {
                    let lot = LOTS.get(self.lot).copied().unwrap_or_default();
                    more = (lot.0 * noise, lot.1 * noise);
                }
                *value = (value.0 * gain + more.0, value.1 * gain + more.1);
            }
        }
    }
}

/// How strong bands are to be in a span, and what makes them so: all in power, until it is applied.
struct Span {
    wanted: [f32; HIGH_BANDS],
    there: [f32; HIGH_BANDS],
    gains: Gains,
    tones: [f32; HIGH_BANDS],
    count: usize,
    is_sudden: bool,
}

impl Span {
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
    fn limit(&mut self, tables: &Tables, louder: f32) {
        for (_, range) in tables.limits.bands() {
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
            own.iter_mut().skip(tables.limits.last()).for_each(|own| *own = 0.0);
        }
    }
}
