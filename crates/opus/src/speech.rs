//! Speech: one or two channels of 8, 12 or 16 kHz, told as filters and pulses (RFC 6716, 4.2: "SILK").

use crate::lots::{AGAIN_THREE, AGAIN_TWO, EVEN_3, EVEN_5, ONLY_MIDDLE, SIDE_STEPS, SIDES};
use crate::packet::{Kind, SHORT};
use crate::range::Range;
use crate::voice::{After, CopyFrom, FULL, PARTS, Plan, Voice, read_pulses};
use crate::whole::{clip, either, round, times_half};

/// Parts of 20 ms that a frame has at the most.
const THIRDS: usize = 3;
/// Samples of 20 ms at 48 kHz.
pub(crate) const MADE: usize = 8 * SHORT;
/// Samples that both channels are kept of, from one part to the next.
const KEPT: usize = 2;

/// How the sides are made of the middle.
#[derive(Clone, Debug, Default)]
struct Sides {
    /// How far the side is foretold by the middle, in 1/8192: by its low sounds, and by all.
    by: [i32; 2],
    middle: [i32; KEPT],
    side: [i32; KEPT],
}

/// What a frame says of a channel before any sound.
#[derive(Clone, Copy, Debug, Default)]
struct Head {
    has_voice: [bool; THIRDS],
    /// Which parts of the frame before are told again.
    is_again: [bool; THIRDS],
}

/// Speech of one stream.
#[derive(Clone, Debug)]
pub(crate) struct Speech {
    voices: [Voice; 2],
    sides: Sides,
    /// Whether the last frame had two channels.
    was_pair: bool,
    /// Whether there was no side in the last part.
    had_only_middle: bool,
    /// Thousands of samples a second, and parts of 5 ms at once, of the frames that come.
    rate: usize,
    parts: usize,
    is_pair: bool,
    heads: [Head; 2],
}

impl Speech {
    pub(crate) fn new() -> Self {
        Self {
            voices: [Voice::new(), Voice::new()],
            sides: Sides::default(),
            was_pair: false,
            had_only_middle: false,
            rate: 16,
            parts: PARTS,
            is_pair: false,
            heads: [Head::default(); 2],
        }
    }

    /// Forgets all sound.
    pub(crate) fn reset(&mut self) {
        self.voices = [Voice::new(), Voice::new()];
        self.sides = Sides::default();
        self.had_only_middle = false;
    }

    /// The frames that come are of this kind.
    pub(crate) fn set(&mut self, kind: &Kind) {
        self.rate = kind.speech;
        self.is_pair = kind.is_pair;
    }

    /// Makes the sound of a frame of so many samples for one or two channels, or of one that is missing.
    pub(crate) fn frame(
        &mut self,
        mut range: Option<&mut Range<'_>>,
        to: &mut [&mut [i32]],
        samples: usize,
    ) {
        self.parts = if samples <= MADE / 2 { PARTS / 2 } else { PARTS };
        let each = self.parts.saturating_mul(2 * SHORT);
        let channels = to.len();
        let mut start = 0usize;
        for at in 0..samples.div_ceil(each.max(1)) {
            let mut own: [&mut [i32]; 2] = [&mut [], &mut []];
            for (own, to) in own.iter_mut().zip(to.iter_mut()) {
                *own = to.get_mut(start..start.saturating_add(each)).unwrap_or_default();
            }
            let own = own.get_mut(..channels).unwrap_or_default();
            let count = samples.div_ceil(each.max(1));
            self.part(range.as_deref_mut(), at, count, own);
            start = start.saturating_add(each);
        }
    }

    fn part(
        &mut self,
        mut range: Option<&mut Range<'_>>,
        at: usize,
        count: usize,
        to: &mut [&mut [i32]],
    ) {
        let is_pair = self.is_pair;
        if is_pair && !self.was_pair {
            self.voices[1] = Voice::new();
        }
        // (Of two channels one is left: for this frame both go on, so that nothing jumps.)
        let ends = !is_pair && self.was_pair && self.voices[0].rate == self.rate;
        if at == 0 {
            for own in self.voices.iter_mut().take(if is_pair { 2 } else { 1 }) {
                own.set(self.rate, self.parts);
            }
        }
        if is_pair && !self.was_pair && to.len() == 2 {
            (self.sides.by, self.sides.side) = ([0; 2], [0; KEPT]);
            self.voices[1].rise = self.voices[0].rise.clone();
        }
        self.was_pair = is_pair;
        let mut only_middle = false;
        let mut by = self.sides.by;
        if let Some(range) = range.as_deref_mut() {
            if at == 0 {
                self.heads(range, count);
            }
            if is_pair {
                by = read_sides(range);
                let has_side = self.heads[1].has_voice.get(at).copied().unwrap_or(false);
                only_middle = !has_side && range.pick(&ONLY_MIDDLE, 8) == 1;
            }
        }
        if is_pair && !only_middle && self.had_only_middle {
            self.voices[1].hush();
        }
        let has_side = if range.is_some() { !only_middle } else { !self.had_only_middle };
        let mut sound = [[0i32; KEPT + FULL]; 2];
        let made = self.voices[0].count();
        let own = self.voices.iter_mut().zip(&self.heads).zip(&mut sound);
        for (((voice, head), sound), is_side) in own.zip([false, true]) {
            if is_side && !(is_pair && has_side) {
                continue;
            }
            let after = if at == 0 {
                After::Nothing
            } else if is_side && self.had_only_middle {
                After::Sound
            } else {
                After::Frame
            };
            let own = sound.get_mut(KEPT..KEPT.saturating_add(made)).unwrap_or_default();
            let has_voice = head.has_voice.get(at).copied().unwrap_or(false);
            play(voice, range.as_deref_mut(), has_voice, after, own);
        }
        let [middle, side] = &mut sound;
        let sides = &mut self.sides;
        middle.copy_from(&sides.middle);
        let ending = made..made.saturating_add(KEPT);
        sides.middle.copy_from(middle.get(ending.clone()).unwrap_or_default());
        if is_pair && to.len() == 2 {
            side.copy_from(&sides.side);
            sides.side.copy_from(side.get(ending).unwrap_or_default());
            sides.part(middle, side, by, self.rate, made);
        }
        // (The last one waits for the next part.)
        let ready = 1..made.saturating_add(1);
        let [first, second] = &mut self.voices;
        let middle = middle.get(ready.clone()).unwrap_or_default();
        match to {
            [one] => first.rise.make(middle, one),
            [one, two] => {
                first.rise.make(middle, one);
                if is_pair {
                    second.rise.make(side.get(ready).unwrap_or_default(), two);
                } else if ends {
                    second.rise.make(middle, two);
                } else {
                    two.copy_from(one);
                }
            }
            _ => {}
        }
        if range.is_some() {
            self.had_only_middle = only_middle;
        } else {
            for own in self.voices.iter_mut().take(if is_pair { 2 } else { 1 }) {
                own.level = 10;
            }
        }
    }

    /// Reads which parts have a voice, and passes over what is told again of the frame before.
    fn heads(&mut self, range: &mut Range<'_>, count: usize) {
        let pair = if self.is_pair { 2 } else { 1 };
        let mut has_more = [false; 2];
        for (own, has_more) in self.heads.iter_mut().zip(&mut has_more).take(pair) {
            *own = Head::default();
            for to in own.has_voice.iter_mut().take(count) {
                *to = range.chance(1);
            }
            *has_more = range.chance(1);
        }
        for (own, _) in self.heads.iter_mut().zip(has_more).take(pair).filter(|own| own.1) {
            let bits = match count {
                1 => 1,
                2 => range.pick(&AGAIN_TWO, 8).saturating_add(1),
                _ => range.pick(&AGAIN_THREE, 8).saturating_add(1),
            };
            own.is_again = [bits & 1 != 0, bits & 2 != 0, bits & 4 != 0];
        }
        for at in 0..count {
            let is_again = |own: &Head, at: usize| own.is_again.get(at).copied().unwrap_or(false);
            for slot in 0..pair {
                let Some((head, voice)) = self.heads.get(slot).zip(self.voices.get_mut(slot))
                else {
                    continue;
                };
                if !is_again(head, at) {
                    continue;
                }
                if pair == 2 && slot == 0 {
                    read_sides(range);
                    if !is_again(&self.heads[1], at) {
                        range.pick(&ONLY_MIDDLE, 8);
                    }
                }
                let is_next = at.checked_sub(1).is_some_and(|before| is_again(head, before));
                let after = if is_next { After::Frame } else { After::Nothing };
                let told = voice.read(range, true, after);
                read_pulses(range, &told, voice.count());
            }
        }
    }
}

/// Makes a channel's samples: of a frame, or of one that is missing.
fn play(
    voice: &mut Voice,
    range: Option<&mut Range<'_>>,
    has_voice: bool,
    after: After,
    to: &mut [i32],
) {
    let mut plan = Plan::default();
    if let Some(range) = range {
        let mut told = voice.read(range, has_voice, after);
        let pulses = read_pulses(range, &told, voice.count());
        plan = voice.plan(&mut told, after);
        voice.play(&told, &mut plan, &pulses, to);
        voice.remember(told.sort, &plan);
        voice.lost = 0;
        voice.is_new = false;
        voice.lag = plan.lags.get(voice.parts.wrapping_sub(1)).copied().unwrap_or(0);
    } else {
        voice.conceal(to);
    }
    voice.comfort(&plan, to);
    voice.join(to);
}

/// How far the side is foretold by the middle.
fn read_sides(range: &mut Range<'_>) -> [i32; 2] {
    let both = range.pick(&SIDES, 8);
    let coarse = [both.wrapping_div(5), both.wrapping_rem(5)];
    let fine = coarse.map(|own| {
        let third = range.pick(&EVEN_3, 8);
        (own.wrapping_mul(3).wrapping_add(third), range.value(&EVEN_5))
    });
    let [low, all] = fine.map(|(at, fifth)| {
        let get = |at: usize| SIDE_STEPS.get(at).copied().map_or(0, i32::from);
        let from = get(at);
        // (A tenth, in 1/65536.)
        let step = times_half(get(at.wrapping_add(1)).wrapping_sub(from), 6554);
        from.wrapping_add(step.wrapping_mul(fifth.wrapping_mul(2).wrapping_add(1)))
    });
    [low.wrapping_sub(all), all]
}

impl Sides {
    /// Makes of the middle and the side the left and the right.
    fn part(
        &mut self,
        middle: &mut [i32],
        side: &mut [i32],
        by: [i32; 2],
        rate: usize,
        count: usize,
    ) {
        /// Milliseconds in which one foretelling becomes the next.
        const BLENDED: usize = 8;
        let blended = rate.wrapping_mul(BLENDED);
        let each = (1i32 << 16).checked_div(i32::try_from(blended).unwrap_or(0)).unwrap_or(0);
        let mut now = self.by;
        let step = [false, true].map(|at| {
            let far = either(at, &by).wrapping_sub(*either(at, &now));
            round(crate::whole::half(far).wrapping_mul(each), 16)
        });
        for (at, (own, to)) in (0..count).zip(middle.windows(3).zip(side.iter_mut().skip(1))) {
            let [before, this, after] = own else { return };
            now = if at < blended {
                [now[0].wrapping_add(step[0]), now[1].wrapping_add(step[1])]
            } else {
                by
            };
            let low = before.wrapping_add(*after).wrapping_add(this.wrapping_mul(2));
            let own = to.wrapping_shl(8);
            let own = own.wrapping_add(times_half(low.wrapping_shl(9), now[0]));
            let own = own.wrapping_add(times_half(this.wrapping_shl(11), now[1]));
            *to = clip(round(own, 8));
        }
        self.by = by;
        for (one, two) in middle.iter_mut().zip(side).skip(1).take(count) {
            (*one, *two) = (clip(one.wrapping_add(*two)), clip(one.wrapping_sub(*two)));
        }
    }
}
