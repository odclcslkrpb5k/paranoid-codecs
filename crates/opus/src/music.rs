//! Music: one or two channels, told as the lines of their spectrum (RFC 6716, 4.3: "CELT").

use crate::OutOfMemory;
use crate::bands::{self, FULL, Lines, Plan, Spread, even_out, lot};
use crate::levels::{self, Levels, NOTHING};
use crate::numbers::{MEANS, SPREAD, TRIM, TURNS};
use crate::packet::SHORT;
use crate::pulses::Ways;
use crate::range::Range;
use crate::shares::{BANDS, BIT, Each, Form, Shares, edge, width};
use crate::waves::{Cosines, KEPT, Pitch, Sound, single};
use crate::whole::either;

/// Lengths of a block: 2.5, 5, 10 and 20 ms.
const LENGTHS: usize = 4;

/// What all streams use.
#[derive(Clone, Debug)]
pub(crate) struct Tools {
    transforms: [Cosines; LENGTHS],
    ways: Ways,
}

impl Tools {
    pub(crate) fn new() -> Result<Self, OutOfMemory> {
        Ok(Self {
            transforms: [
                Cosines::new(SHORT)?,
                Cosines::new(2 * SHORT)?,
                Cosines::new(4 * SHORT)?,
                Cosines::new(8 * SHORT)?,
            ],
            ways: Ways::new()?,
        })
    }
}

/// Music of one stream.
#[derive(Clone, Debug)]
pub(crate) struct Music {
    pub(crate) sounds: [Sound; 2],
    levels: Levels,
    /// Those of the last frame of one long block, and of the one before it: where the last was of short ones, the lower.
    before: Levels,
    earlier: Levels,
    /// How loud what is always there is.
    quiet: Levels,
    seed: u32,
    /// The pitch that is brought out, and the one before.
    pub(crate) pitch: Pitch,
    old_pitch: Pitch,
    /// How long sound is missing, in 2.5 ms.
    pub(crate) missing: u32,
    /// The sound is too short to go on with.
    pub(crate) is_young: bool,
    /// What waits is made for a missing frame.
    pub(crate) is_made: bool,
    pub(crate) lag: usize,
    pub(crate) filters: [[f32; crate::lost::ORDER]; 2],
}

impl Music {
    pub(crate) fn new() -> Self {
        Self {
            sounds: std::array::from_fn(|_| Sound::new()),
            levels: [[0.0; BANDS]; 2],
            before: [[NOTHING; BANDS]; 2],
            earlier: [[NOTHING; BANDS]; 2],
            quiet: [[0.0; BANDS]; 2],
            seed: 0,
            pitch: Pitch::default(),
            old_pitch: Pitch::default(),
            missing: 0,
            is_young: true,
            is_made: false,
            lag: 0,
            filters: [[0.0; crate::lost::ORDER]; 2],
        }
    }

    /// Makes the sound of a frame, for as many channels as there are in `to`.
    pub(crate) fn frame(
        &mut self,
        tools: &Tools,
        range: &mut Range<'_>,
        form: &Form,
        to: &mut [&mut [f32]],
    ) {
        /// Odds of what happens once in so many bits' worth.
        const SILENT: u32 = 15;
        if self.missing == 0 {
            self.is_young = false;
        }
        if !form.is_pair {
            let [one, two] = &mut self.levels;
            for (one, two) in one.iter_mut().zip(two) {
                *one = one.max(*two);
            }
        }
        let bits = range.bits_of_all();
        let told = range.told();
        let is_silent = told >= bits || (told == 1 && range.chance(SILENT));
        if is_silent {
            range.finish();
        }
        let mut pitch = Pitch::default();
        if form.from == 0 && range.told().saturating_add(16) <= bits && range.chance(1) {
            pitch = read_pitch(range, bits);
        }
        let has = |range: &Range<'_>, count: u32| range.told().saturating_add(count) <= bits;
        let is_short = form.length > 0 && has(range, 3) && range.chance(3);
        let is_alone = has(range, 3) && range.chance(3);
        if !is_alone && self.missing > 0 {
            self.lower(form);
        }
        levels::read(range, form, is_alone, &mut self.levels);
        let turns = read_turns(range, form, is_short);
        let spread = if has(range, 4) {
            match range.pick(&SPREAD, 5) {
                0 => Spread::Not,
                1 => Spread::Little,
                2 => Spread::Some,
                _ => Spread::Much,
            }
        } else {
            Spread::Some
        };
        let all = bits.cast_signed().wrapping_mul(BIT);
        let most = form.most();
        let (raised, rest) = read_raised(range, form, &most, all);
        let trim = if range.told_finely().saturating_add(6 * BIT) <= rest {
            i32::try_from(range.pick(&TRIM, 7)).unwrap_or(5)
        } else {
            5
        };
        let mut left = all.wrapping_sub(range.told_finely()).wrapping_sub(1);
        let mut for_filling = 0;
        if is_short
            && form.length >= 2
            && left >= form.length.cast_signed().wrapping_add(2).wrapping_mul(BIT)
        {
            for_filling = BIT;
        }
        left = left.wrapping_sub(for_filling);
        let shares = Shares::read(range, form, &raised, &most, trim, left);
        levels::read_fine(range, form, &shares, &mut self.levels);
        let plan = Plan {
            ways: &tools.ways,
            form: *form,
            shares: &shares,
            spread,
            turns: &turns,
            is_short,
            is_upright: to.len() == 1,
        };
        let mut lines = Lines { own: [[0.0; FULL]; 2], blocks: [[0; BANDS]; 2] };
        self.seed = bands::read(range, &plan, all.wrapping_sub(for_filling), self.seed, &mut lines);
        let is_filled = for_filling > 0 && range.bits(1) == 1;
        levels::read_last(range, form, &shares, &mut self.levels);
        if is_filled {
            self.fill(form, &shares, &mut lines);
        }
        if is_silent {
            self.levels = [[NOTHING; BANDS]; 2];
        }
        self.sound(tools, form, is_short, is_silent, &mut lines, to.len());
        self.bring_out(form, pitch, to.len());
        self.keep(form, is_short);
        self.seed = range.span;
        self.give(form, to);
        self.missing = 0;
        self.is_made = false;
    }

    /// Where the range decoder ended with the last frame, if that was not missing.
    pub(crate) fn seed(&self) -> u32 {
        self.seed
    }

    /// Gives the samples of a block that are ready.
    pub(crate) fn give(&mut self, form: &Form, to: &mut [&mut [f32]]) {
        let samples = SHORT.wrapping_shl(form.length);
        for (own, to) in self.sounds.iter_mut().zip(to) {
            own.give(KEPT.saturating_sub(samples), to.get_mut(..samples).unwrap_or_default());
        }
    }

    /// After missing frames bands are foretold as no louder than they were becoming.
    fn lower(&mut self, form: &Form) {
        let missing = self.missing.wrapping_shr(form.length).min(10);
        let missing = f32::from(u16::try_from(missing).unwrap_or(0));
        let safe = match form.length {
            0 => 1.5,
            1 => 0.5,
            _ => 0.0,
        };
        let past = self.before.iter().zip(&self.earlier);
        for (own, (before, earlier)) in self.levels.iter_mut().zip(past) {
            let past = before.iter().zip(earlier);
            let own = own.iter_mut().zip(past).take(form.to).skip(form.from);
            for (own, (before, earlier)) in own {
                if *own < before.max(*earlier) {
                    let fall = (before - *own).max(0.5 * (earlier - *own));
                    *own = (*own - ((1.0 + missing) * fall).max(0.0)).max(-20.0);
                } else {
                    *own = own.min(*before).min(*earlier);
                }
                *own -= safe;
            }
        }
    }

    /// Puts noise where a short block has nothing, so that it is no hole.
    fn fill(&mut self, form: &Form, shares: &Shares, lines: &mut Lines) {
        let blocks = 1usize.wrapping_shl(form.length);
        for band in form.from..form.to {
            let get = |own: &[f32; BANDS]| own.get(band).copied().unwrap_or(0.0);
            let width = width(band);
            let bits = shares.pulses.get(band).copied().unwrap_or(0).wrapping_add(1);
            let depth = bits.checked_div(crate::shares::whole(width)).unwrap_or(0);
            let depth = single(f64::from(depth.wrapping_shr(form.length)));
            let most = 0.5 * (-0.125 * depth).exp2();
            let count = form.lines(band);
            let each = 1.0 / single(f64::from(crate::shares::whole(count))).sqrt();
            let from = edge(band).wrapping_shl(form.length);
            for slot in 0..if form.is_pair { 2usize } else { 1 } {
                let both = |own: &Levels| {
                    let [one, two] = own;
                    match (form.is_pair, slot) {
                        (false, _) => get(one).max(get(two)),
                        (true, 0) => get(one),
                        _ => get(two),
                    }
                };
                let now = self.levels.get(slot).map_or(0.0, get);
                let above = (now - both(&self.before).min(both(&self.earlier))).max(0.0);
                let mut loud = 2.0 * (-above).exp2();
                if form.length == 3 {
                    loud *= std::f32::consts::SQRT_2;
                }
                let loud = loud.min(most) * each;
                let has =
                    lines.blocks.get(slot).and_then(|own| own.get(band)).copied().unwrap_or(0);
                let own = lines
                    .own
                    .get_mut(slot)
                    .and_then(|own| own.get_mut(from..from.saturating_add(count)));
                let own = own.unwrap_or_default();
                let mut is_changed = false;
                for (block, bit) in (0..blocks).zip(0..32u32) {
                    if has.wrapping_shr(bit) & 1 == 1 {
                        continue;
                    }
                    is_changed = true;
                    for to in own.iter_mut().skip(block).step_by(blocks.max(1)) {
                        self.seed = lot(self.seed);
                        *to = if self.seed & 0x8000 != 0 { loud } else { -loud };
                    }
                }
                if is_changed {
                    even_out(own, 1.0);
                }
            }
        }
    }

    /// Makes sound of lines.
    fn sound(
        &mut self,
        tools: &Tools,
        form: &Form,
        is_short: bool,
        is_silent: bool,
        lines: &mut Lines,
        count: usize,
    ) {
        let samples = SHORT.wrapping_shl(form.length);
        for own in self.sounds.iter_mut().take(count) {
            own.pass(samples);
            if self.is_made {
                own.fold(KEPT.saturating_sub(samples), &self.pitch);
            }
        }
        let channels = if form.is_pair { 2 } else { 1 };
        for (own, levels) in lines.own.iter_mut().zip(&self.levels).take(channels) {
            if is_silent {
                own.fill(0.0);
            }
            for (band, (level, mean)) in (0..form.to).zip(levels.iter().zip(&MEANS)).skip(form.from)
            {
                let loud = (level + mean).min(32.0).exp2();
                let from = edge(band).wrapping_shl(form.length);
                for own in own.iter_mut().skip(from).take(form.lines(band)) {
                    *own *= loud;
                }
            }
        }
        let [one, two] = &mut lines.own;
        if channels == 2 && count == 1 {
            for (one, two) in one.iter_mut().zip(&*two) {
                *one = 0.5 * *one + 0.5 * two;
            }
        }
        let is_same = channels == 1;
        let (blocks, length) =
            if is_short { (1usize.wrapping_shl(form.length), 0) } else { (1, form.length) };
        let transform = usize::try_from(length).ok().and_then(|at| tools.transforms.get(at));
        let Some(transform) = transform else { return };
        let each = SHORT.wrapping_shl(length);
        let start = KEPT.saturating_sub(samples);
        let mut made = [0.0f32; FULL];
        let made = made.get_mut(..each).unwrap_or_default();
        for block in 0..blocks {
            let at = start.saturating_add(block.wrapping_mul(each));
            let [first, second] = &mut self.sounds;
            for (to, own) in made.iter_mut().zip(one.iter().skip(block).step_by(blocks)) {
                *to = *own;
            }
            transform.turn(made);
            first.add(at, made);
            if count < 2 {
                continue;
            }
            if !is_same {
                for (to, own) in made.iter_mut().zip(two.iter().skip(block).step_by(blocks)) {
                    *to = *own;
                }
                transform.turn(made);
            }
            second.add(at, made);
        }
    }

    fn bring_out(&mut self, form: &Form, pitch: Pitch, count: usize) {
        let samples = SHORT.wrapping_shl(form.length);
        let start = KEPT.saturating_sub(samples);
        for own in self.sounds.iter_mut().take(count) {
            own.bring_out(start, SHORT, &self.old_pitch, &self.pitch);
            if form.length > 0 {
                let rest = samples.saturating_sub(SHORT);
                own.bring_out(start.saturating_add(SHORT), rest, &self.pitch, &pitch);
            }
        }
        self.old_pitch = if form.length > 0 { pitch } else { self.pitch };
        self.pitch = pitch;
    }

    /// Keeps how loud the bands were.
    fn keep(&mut self, form: &Form, is_short: bool) {
        if !form.is_pair {
            self.levels[1] = self.levels[0];
        }
        if is_short {
            for (to, own) in
                self.before.as_flattened_mut().iter_mut().zip(self.levels.as_flattened())
            {
                *to = to.min(*own);
            }
        } else {
            self.earlier = self.before;
            self.before = self.levels;
        }
        let time = self.missing.saturating_add(1u32.wrapping_shl(form.length)).min(160);
        let more = f32::from(u16::try_from(time).unwrap_or(0)) * 0.001;
        for (to, own) in self.quiet.as_flattened_mut().iter_mut().zip(self.levels.as_flattened()) {
            *to = (*to + more).min(*own);
        }
        let is_out = |band: usize| band < form.from || band >= form.to;
        let own = self.levels.iter_mut().zip(self.before.iter_mut().zip(&mut self.earlier));
        for (own, (before, earlier)) in own {
            let own = own.iter_mut().zip(before.iter_mut().zip(earlier));
            for (_, (own, (before, earlier))) in (0..BANDS).zip(own).filter(|own| is_out(own.0)) {
                (*own, *before, *earlier) = (0.0, NOTHING, NOTHING);
            }
        }
    }

    /// Makes noise as loud as the bands were becoming, of a frame that is missing.
    pub(crate) fn hiss(&mut self, tools: &Tools, form: &Form, count: usize) {
        let fall = if self.missing == 0 { 1.5 } else { 0.5 };
        for (own, quiet) in self.levels.iter_mut().zip(&self.quiet).take(count) {
            for (own, quiet) in own.iter_mut().zip(quiet).take(form.to).skip(form.from) {
                *own = quiet.max(*own - fall);
            }
        }
        let mut lines = Lines { own: [[0.0; FULL]; 2], blocks: [[0; BANDS]; 2] };
        for own in lines.own.iter_mut().take(count) {
            for band in form.from..form.to {
                let from = edge(band).wrapping_shl(form.length);
                let own = own.get_mut(from..from.saturating_add(form.lines(band)));
                let own = own.unwrap_or_default();
                for to in &mut *own {
                    self.seed = lot(self.seed);
                    let level = self.seed.cast_signed() >> 20;
                    *to = f32::from(i16::try_from(level).unwrap_or(0));
                }
                even_out(own, 1.0);
            }
        }
        self.sound(tools, form, false, false, &mut lines, count);
        self.is_made = false;
        self.is_young = true;
    }
}

/// Reads the pitch that is brought out.
fn read_pitch(range: &mut Range<'_>, bits: u32) -> Pitch {
    let octave = range.even(6);
    let part = range.bits(octave.saturating_add(4));
    let lag = 16u32.wrapping_shl(octave).saturating_add(part).saturating_sub(1);
    let loud = f32::from(u16::try_from(range.bits(3)).unwrap_or(0));
    let is_told = range.told().saturating_add(2) <= bits;
    let width = if is_told { range.pick(&[2, 1, 0], 2) } else { 0 };
    Pitch { lag: usize::try_from(lag).unwrap_or(0), loud: 0.09375 * (loud + 1.0), width }
}

/// Reads by how much each band's blocks are shorter or longer.
fn read_turns(range: &mut Range<'_>, form: &Form, is_short: bool) -> Each {
    let mut all = range.bits_of_all();
    let mut odds = if is_short { 2 } else { 4 };
    let has_choice = form.length > 0 && range.told().saturating_add(odds).saturating_add(1) <= all;
    all = all.saturating_sub(u32::from(has_choice));
    let mut own = [0i32; BANDS];
    let (mut now, mut any) = (false, false);
    for to in own.iter_mut().take(form.to).skip(form.from) {
        if range.told().saturating_add(odds) <= all {
            now ^= range.chance(odds);
            any |= now;
        }
        *to = i32::from(now);
        odds = if is_short { 4 } else { 5 };
    }
    let turns = usize::try_from(form.length).ok().and_then(|at| TURNS.get(at));
    let [one, two] = turns.map_or([[0; 2]; 2], |own| *either(is_short, own));
    let is_other = has_choice && either(any, &one) != either(any, &two) && range.chance(1);
    let turns = if is_other { two } else { one };
    for to in own.iter_mut().take(form.to).skip(form.from) {
        *to = i32::from(*either(*to != 0, &turns));
    }
    own
}

/// Reads which bands get more than their share, and gives the bits that all have then.
fn read_raised(range: &mut Range<'_>, form: &Form, most: &Each, bits: i32) -> (Each, i32) {
    let mut own = [0i32; BANDS];
    let mut all = bits;
    let mut first = 6u32;
    let places = own.iter_mut().zip(most).zip(0..form.to).skip(form.from);
    for ((to, most), band) in places {
        let lines = crate::shares::whole(form.lines(band)).wrapping_mul(form.channels());
        let step = lines.wrapping_mul(BIT).min(lines.max(6 * BIT));
        let mut odds = first;
        while range.told_finely().saturating_add(odds.cast_signed().wrapping_mul(BIT)) < all
            && *to < *most
        {
            if !range.chance(odds) {
                break;
            }
            *to = to.wrapping_add(step);
            all = all.wrapping_sub(step);
            odds = 1;
        }
        if *to > 0 {
            first = first.saturating_sub(1).max(2);
        }
    }
    (own, all)
}
