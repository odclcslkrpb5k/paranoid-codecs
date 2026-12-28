//! What is heard while nobody speaks: a sender tells of the noise only now and then, and a receiver makes it (3GPP TS 26.092 and 26.093).

use crate::Kind;
use crate::narrow::{
    Ahead, FRAME, Filter, Lines, ORDER, apart, cosines, filter, frequencies, through,
};
use crate::narrow_numbers::{MEANS, MEANS_FASTEST, THROAT};
use crate::ops::{
    down, fit, high, less, log2, low, more, mult, part, pow2, round, twice, up, up32, upper,
};

/// What a receiver does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum State {
    Speech,
    Still,
    /// Nothing was told for long: the noise fades.
    Fading,
}

/// What a frame says of the noise.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tells {
    Nothing,
    /// Only that there is.
    Still,
    Numbers,
}

/// The mean of so many frames is what the noise begins with.
pub(crate) const KEPT: usize = 8;

/// Finds out from the kinds of frames what is to be done.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Turns {
    pub(crate) state: State,
    /// Frames since the noise was last told.
    pub(crate) since: i16,
    /// How many frames of noise a sender still sends as speech.
    left: i16,
    passed: i16,
    /// The last frames of speech were of noise only: its mean is theirs.
    pub(crate) is_from_speech: bool,
    pub(crate) tells: Tells,
    pub(crate) was_told: bool,
}

impl Turns {
    pub(crate) const fn new(state: State) -> Self {
        Self {
            state,
            since: 0,
            left: SENT,
            passed: i16::MAX,
            is_from_speech: false,
            tells: Tells::Nothing,
            was_told: false,
        }
    }

    /// What is to be done with the next frame. `quiet`: frames of speech in which nobody spoke.
    pub(crate) fn next(&mut self, kind: Kind, quiet: i16) -> State {
        /// So many frames without a word are the most.
        const LONGEST: i16 = 50;
        /// Frames after which a sender sends noise as speech first.
        const PASSED: i16 = 30;
        let tells = matches!(kind, Kind::First | Kind::Update | Kind::Damaged);
        let is_missing = matches!(kind, Kind::Bad | Kind::Nothing | Kind::Lost);
        let was_speech = self.state == State::Speech;
        let state = if tells || !was_speech && is_missing {
            self.since = self.since.saturating_add(1);
            let has_faded = self.state == State::Fading
                && matches!(kind, Kind::Damaged | Kind::First | Kind::Lost | Kind::Nothing);
            if has_faded || kind != Kind::Update && self.since > LONGEST {
                State::Fading
            } else {
                State::Still
            }
        } else {
            self.since = 0;
            State::Speech
        };
        if !self.was_told && kind == Kind::Update {
            self.passed = 0;
        }
        self.passed = self.passed.saturating_add(1);
        self.is_from_speech = false;
        if tells || kind == Kind::Nothing && (!was_speech || quiet >= SENT) {
            if self.passed > PASSED {
                self.is_from_speech = true;
                self.passed = 0;
                self.left = 0;
            } else if self.left == 0 {
                self.passed = 0;
            } else {
                self.left = self.left.saturating_sub(1);
            }
        } else {
            self.left = SENT;
        }
        if state != State::Speech {
            self.tells = match (tells, kind == Kind::Update) {
                (_, true) => Tells::Numbers,
                (true, false) => Tells::Still,
                (false, false) => Tells::Nothing,
            };
            self.is_from_speech &= kind != Kind::Damaged;
        }
        state
    }

    /// Where the noise is told, over how many frames the change to it goes: one by that, of 2^14.
    pub(crate) fn pace(&self) -> i16 {
        match self.since.min(32) {
            own @ 2.. => part(1 << 10, up(own, 10)),
            _ => 1 << 14,
        }
    }

    /// The same where nothing was told for long.
    pub(crate) fn pace_of_fading(&self) -> i16 {
        let own = self.since.min(32);
        part(1 << 10, up(if own <= 0 { 8 } else { own }, 10))
    }

    /// The noise is as it was told.
    pub(crate) fn settle(&mut self) {
        if self.tells == Tells::Numbers || self.tells == Tells::Still && self.is_from_speech {
            self.since = 0;
            self.was_told = true;
        }
    }
}

/// Frames that a sender still sends as speech after the last with a voice, but for one.
const SENT: i16 = 7;

/// The noise of narrow AMR.
#[derive(Clone, Debug)]
pub(crate) struct Still {
    pub(crate) turns: Turns,
    /// How much of the way to the new noise is gone with each frame.
    pace: i16,
    loud: i16,
    last_loud: i16,
    seed: i32,
    throat: [i16; ORDER],
    last_throat: [i16; ORDER],
    /// The frequencies of the last frames of speech, how loud those were, and which is the last.
    kept: [[i16; ORDER]; KEPT],
    louds: [i16; KEPT],
    at: usize,
    /// By how much they differ from their mean.
    apart: [[i16; ORDER]; KEPT],
    /// How much a throat adds.
    gain: i16,
    less: i16,
}

/// How much louder each mode makes noise: that is taken away. (Logarithms to the base of 2, of 2^10; the last is for no mode.)
const LOUDER: [i16; 9] = [-1023, -878, -732, -586, -440, -294, -148, 0, 0];

impl Still {
    /// Before the first noise is told of: as the reference has it (TS 26.073).
    pub(crate) const NEW: Self = Self {
        turns: Turns::new(State::Still),
        pace: 1 << 13,
        loud: 3500,
        last_loud: 3500,
        seed: SEED,
        throat: THROAT,
        last_throat: THROAT,
        kept: [MEANS_FASTEST; KEPT],
        louds: [3500; KEPT],
        at: 0,
        apart: [[0; ORDER]; KEPT],
        gain: 0,
        less: 0,
    };

    /// After a frame of speech.
    pub(crate) fn keep(&mut self, lines: &[i16; ORDER], own: &[i16; FRAME]) {
        let sum = own.iter().fold(0, |sum, own| more(sum, *own, *own));
        let (whole, part) = log2(sum);
        let loud = up(whole, 10).saturating_add(down(part, 5)).saturating_sub(7497 + 1024);
        self.at = self.at.wrapping_add(1) & (KEPT - 1);
        self.put(self.at, *lines, loud);
    }

    fn put(&mut self, at: usize, lines: [i16; ORDER], loud: i16) {
        if let (Some(to), Some(other)) = (self.kept.get_mut(at), self.louds.get_mut(at)) {
            *to = lines;
            *other = loud;
        }
    }

    /// Takes the noise from the last frames of speech.
    fn learn(&mut self, mode: usize) {
        self.less = louder(mode);
        let last = self.kept.get(self.at).copied().unwrap_or(MEANS);
        // (The last counts twice, in the place of the first.)
        let next = self.at.wrapping_add(1) & (KEPT - 1);
        self.put(next, last, self.louds.get(self.at).copied().unwrap_or(0));
        let loud = self.louds.iter().fold(0i16, |sum, own| sum.saturating_add(down(*own, 3)));
        self.loud = loud.saturating_sub(self.less);
        let mut means = [0i16; ORDER];
        for (to, at) in means.iter_mut().zip(0usize..ORDER) {
            let own = |all: &[i16; ORDER]| all.get(at).copied().unwrap_or(0);
            let sum = self.kept.iter().fold(0i32, |sum, all| sum.saturating_add(own(all).into()));
            *to = low(sum.wrapping_shr(3));
        }
        self.throat = cosines(&means);
        for (to, own) in self.apart.iter_mut().zip(&self.kept) {
            for (((to, own), mean), by) in to.iter_mut().zip(own).zip(means).zip(CHANGES) {
                *to = calmer(mult(own.saturating_sub(mean), by));
            }
        }
    }

    /// Takes the noise as it is told.
    fn told(&mut self, lines: &mut Lines, numbers: &mut crate::narrow::Told) {
        self.pace = self.turns.pace();
        self.turns.since = 0;
        self.throat = lines.anew(numbers);
        let own = numbers.next();
        self.loud = if own == 0 { i16::MIN } else { up(own, 9).saturating_sub(2560 * 2) };
        if !self.turns.was_told || self.turns.state == State::Speech {
            self.last_throat = self.throat;
            self.last_loud = self.loud;
        }
    }

    /// A frame of noise, and the filter it has.
    pub(crate) fn frame(
        &mut self,
        (state, mode): (State, usize),
        numbers: &mut crate::narrow::Told,
        lines: &mut Lines,
        ahead: &mut Ahead,
        held: &mut [i16; ORDER],
    ) -> ([i16; FRAME], Filter) {
        if self.turns.is_from_speech && self.turns.tells != Tells::Nothing {
            self.learn(mode);
        }
        if self.turns.tells != Tells::Nothing {
            self.last_throat = self.throat;
            self.last_loud = self.loud;
            if self.turns.tells == Tells::Numbers {
                self.told(lines, numbers);
            }
            // (Pulses that come after it are told by how they differ from this.)
            let own = self.loud.wrapping_shr(1).saturating_sub(9000).clamp(-14436, 0);
            ahead.own = [own; 4];
            ahead.fastest = [mult(5443, own); 4];
        }
        let rest = down(mult(up(louder(mode), 5), 3277), 5);
        self.less = mult(self.less, 29491).saturating_add(rest);
        let (cosine, level) = self.between();
        let mut own = frequencies(&cosine);
        let mut changed = own;
        self.change(&mut changed);
        apart(&mut own);
        apart(&mut changed);
        lines.own = own;
        let plain = filter(&cosines(&own));
        let filter = filter(&cosines(&changed));
        let level = self.level(&plain, level);
        let mut to = [0; FRAME];
        for to in to.as_chunks_mut::<40>().0 {
            let own = self.pulses().map(|own| mult(level, own));
            (*to, _) = through(&filter, &own, held);
            *held = to.last_chunk().copied().unwrap_or([0; ORDER]);
        }
        if state == State::Fading {
            self.pace = self.turns.pace_of_fading();
            self.turns.since = 0;
            self.last_throat = self.throat;
            self.last_loud = self.loud;
            self.loud = self.loud.saturating_sub(256);
        }
        self.turns.settle();
        (to, plain)
    }

    /// The noise on its way from the last to the new: its throat, and how loud it is.
    fn between(&self) -> ([i16; ORDER], i32) {
        let by = up(self.turns.since.saturating_add(1), 10);
        let by = up(mult(by, self.pace).min(1024), 4);
        let rest = 16384i16.saturating_sub(by);
        let mut to = [0; ORDER];
        for ((to, own), last) in to.iter_mut().zip(self.throat).zip(self.last_throat) {
            *to = up(mult(by, own).saturating_add(mult(rest, last)), 1);
        }
        (to, more(twice(by, self.loud), rest, self.last_loud))
    }

    /// Changes the frequencies a little, by lot, as those of real noise do.
    fn change(&mut self, own: &mut [i16; ORDER]) {
        // (The less a throat adds, the more.)
        let by = 4096i16.saturating_sub(mult(self.gain.saturating_sub(2457), 9830));
        let by = up(by.clamp(0, 4096), 3);
        let which = usize::from(self.bits(3));
        let all = self.apart.get(which).copied().unwrap_or([0; ORDER]);
        for (to, own) in own.iter_mut().zip(all) {
            *to = to.saturating_add(mult(by, own));
        }
    }

    /// How large pulses are to be.
    fn level(&mut self, own: &Filter, loud: i32) -> i16 {
        let left = left(own);
        let (whole, part) = log2(left.into());
        let gain = up(whole.saturating_sub(15), 12).saturating_add(down(part, 3));
        let gain = down(0i16.saturating_sub(gain), 1);
        self.gain = mult(29491, self.gain).saturating_add(mult(3277, gain));
        let loud = loud.wrapping_shr(10).saturating_add(4 << 16);
        let loud = loud.saturating_sub(up32(gain.into(), 4));
        let loud = loud.saturating_add(up32(self.less.into(), 5));
        let whole = high(loud);
        low(pow2(whole, low(loud.saturating_sub(upper(whole)).wrapping_shr(1))))
    }

    /// Ten pulses by lot.
    fn pulses(&mut self) -> [i16; 40] {
        let mut to = [0; 40];
        for at in 0usize..10 {
            let own = usize::from(self.bits(2)).wrapping_mul(10).wrapping_add(at);
            let is_more = self.bits(1) == 1;
            if let Some(to) = to.get_mut(own) {
                *to = if is_more { 4096 } else { -4096 };
            }
        }
        to
    }

    /// So many bits by lot: from a register of 31.
    fn bits(&mut self, count: u32) -> u8 {
        let mut to = 0u8;
        for _ in 0..count {
            let own = self.seed & 1;
            let new = own ^ (self.seed.wrapping_shr(28) & 1);
            to = to.wrapping_shl(1) | u8::from(own == 1);
            self.seed = self.seed.wrapping_shr(1) | new.wrapping_shl(30);
        }
        to
    }
}

/// What the register begins with.
const SEED: i32 = 0x7081_6958;
/// How much of the changes of each frequency is kept, of 2^15.
const CHANGES: [i16; ORDER] = [20000, 20000, 20000, 20000, 20000, 18000, 16384, 8192, 0, 0];

fn louder(mode: usize) -> i16 {
    LOUDER.get(mode).copied().unwrap_or(0)
}

/// A change that is no more than 160 Hz twice, and what is above that less.
fn calmer(own: i16) -> i16 {
    let size = own.saturating_abs();
    let size = if size > 655 {
        size.saturating_sub(655).wrapping_shr(2).saturating_add(655)
    } else {
        size
    };
    let size = size.min(1310);
    if own < 0 { size.saturating_neg() } else { size }
}

/// What a filter leaves of a sound that it was made for, of 2^15.
fn left(own: &Filter) -> i16 {
    let parts = steps(own).unwrap_or([0; ORDER]);
    parts.iter().fold(i16::MAX, |left, own| mult(left, i16::MAX.saturating_sub(mult(*own, *own))))
}

/// A filter as steps, each on what the last left. None where it would howl.
fn steps(own: &Filter) -> Option<[i16; ORDER]> {
    let mut to = [0; ORDER];
    let mut all = *own.last_chunk::<ORDER>()?;
    for at in (0..ORDER).rev() {
        let last = *all.get(at)?;
        if last.saturating_abs() >= 4096 {
            return None;
        }
        let step = up(last, 3);
        *to.get_mut(at)? = step;
        let rest = i32::MAX.saturating_sub(twice(step, step));
        let by = crate::ops::norm32(rest);
        let share = part(16384, round(up32(rest, by)));
        let down = 15i16.saturating_sub(by);
        let before = all;
        let first = before.get(..at)?;
        for ((to, own), other) in all.iter_mut().zip(first).zip(first.iter().rev()) {
            let own = round(less(upper(*own), step, *other));
            let own = crate::ops::nearest32(twice(share, own), down);
            if own.saturating_abs() > i32::from(i16::MAX) {
                return None;
            }
            *to = fit(own);
        }
    }
    Some(to)
}
