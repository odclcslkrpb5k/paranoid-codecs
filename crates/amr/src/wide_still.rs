//! What wide AMR has while nobody speaks (3GPP TS 26.192): noise with the throat that a sender told of last.

use crate::ops::{
    by_root, down, high, log2, low, more, mult, nearest, norm32, pow2, random, twice, up, up32,
    upper,
};
use crate::still::{KEPT, State, Tells, Turns};
use crate::wide::{FRAME, ORDER, Told, apart};
use crate::wide_above::dot;
use crate::wide_numbers::{
    LINES, STILL_FIRST, STILL_FOUR, STILL_LAST, STILL_MEANS, STILL_SECOND, STILL_THIRD,
};

/// The noise.
#[derive(Clone, Debug)]
pub(crate) struct Still {
    pub(crate) turns: Turns,
    /// How much of the way to the new noise is gone with each frame.
    pace: i16,
    /// How loud it is (a logarithm to the base of 2, of 2^7), and its frequencies.
    loud: i16,
    last_loud: i16,
    lines: [i16; ORDER],
    last_lines: [i16; ORDER],
    /// The same of the last frames of speech, and which is the last.
    kept: [[i16; ORDER]; KEPT],
    louds: [i16; KEPT],
    at: usize,
    /// The noise changes a little from frame to frame.
    has_changes: bool,
    seed: i16,
    seed_of_changes: i16,
}

/// How loud noise is before any was told.
const LOUD: i16 = 3500;
/// What lots begin with.
const SEED: i16 = 21845;

impl Still {
    /// Before the first noise is told of: as the reference has it (TS 26.173).
    pub(crate) const NEW: Self = Self {
        turns: Turns::new(State::Speech),
        pace: 1 << 13,
        loud: LOUD,
        last_loud: LOUD,
        lines: LINES,
        last_lines: LINES,
        kept: [LINES; KEPT],
        louds: [LOUD >> 3; KEPT],
        at: 0,
        has_changes: false,
        seed: SEED,
        seed_of_changes: SEED,
    };

    /// After a frame of speech.
    pub(crate) fn keep(&mut self, lines: &[i16; ORDER], own: &[i16; FRAME]) {
        let sum = own.iter().fold(0, |sum, own| more(sum, *own, *own));
        let (whole, part) = log2(sum.wrapping_shr(1));
        self.at = self.at.wrapping_add(1) & (KEPT - 1);
        self.put(self.at, *lines, up(whole, 7).saturating_add(down(part, 8)).saturating_sub(1024));
    }

    fn put(&mut self, at: usize, lines: [i16; ORDER], loud: i16) {
        if let (Some(to), Some(other)) = (self.kept.get_mut(at), self.louds.get_mut(at)) {
            *to = lines;
            *other = loud;
        }
    }

    /// Takes the noise from the last frames of speech.
    fn learn(&mut self) {
        // (The last counts twice, in the place of the first.)
        let last = self.kept.get(self.at).copied().unwrap_or(LINES);
        let next = self.at.wrapping_add(1) & (KEPT - 1);
        self.put(next, last, self.louds.get(self.at).copied().unwrap_or(0));
        let sum = self.louds.iter().fold(0i16, |sum, own| sum.saturating_add(*own));
        self.loud = down(sum, 1).saturating_add(1024).max(0);
        for (to, at) in self.lines.iter_mut().zip(0usize..ORDER) {
            let own = |all: &[i16; ORDER]| i32::from(all.get(at).copied().unwrap_or(0));
            let sum = self.kept.iter().fold(0i32, |sum, all| sum.saturating_add(own(all)));
            *to = low(sum.wrapping_shr(3));
        }
    }

    /// Takes the noise as it is told.
    fn told(&mut self, told: &mut Told) {
        /// From six bits up by nine to a logarithm of 2^7, of 2^15.
        const STEP: i16 = 12483;
        let one = STILL_FIRST.get(told.place(6)).copied().unwrap_or([0; 2]);
        let two = STILL_SECOND.get(told.place(6)).copied().unwrap_or([0; 3]);
        let three = STILL_THIRD.get(told.place(6)).copied().unwrap_or([0; 3]);
        let four = STILL_FOUR.get(told.place(5)).copied().unwrap_or([0; 4]);
        let five = STILL_LAST.get(told.place(5)).copied().unwrap_or([0; 4]);
        let all = one.iter().chain(&two).chain(&three).chain(&four).chain(&five);
        for ((to, own), mean) in self.lines.iter_mut().zip(all).zip(STILL_MEANS) {
            *to = own.saturating_add(mean);
        }
        apart(&mut self.lines);
        self.loud = mult(up(told.next(6), 9), STEP);
        self.has_changes = told.next(1) == 1;
    }

    /// A frame of noise before it is in the throat, and its frequencies.
    pub(crate) fn frame(&mut self, state: State, told: &mut Told) -> ([i16; FRAME], [i16; ORDER]) {
        if self.turns.is_from_speech && self.turns.tells != Tells::Nothing {
            self.learn();
        }
        if self.turns.tells != Tells::Nothing {
            self.last_lines = self.lines;
            self.last_loud = self.loud;
            if self.turns.tells == Tells::Numbers {
                self.pace = self.turns.pace();
                self.turns.since = 0;
                self.told(told);
                if !self.turns.was_told || self.turns.state == State::Speech {
                    self.last_lines = self.lines;
                    self.last_loud = self.loud;
                }
            }
        }
        let by = up(mult(up(self.turns.since, 10), self.pace).min(1024), 4);
        let rest = 16384i16.saturating_sub(by);
        let mut lines = [0; ORDER];
        for ((to, own), last) in lines.iter_mut().zip(self.lines).zip(self.last_lines) {
            *to = up(mult(by, own).saturating_add(mult(rest, last)), 1);
        }
        let mut loud = more(twice(by, self.loud), rest, self.last_loud);
        if self.has_changes {
            loud = self.change(loud, &mut lines);
        }
        let to = self.noise(loud);
        if state == State::Fading {
            self.pace = self.turns.pace_of_fading();
            self.turns.since = 0;
            self.last_loud = self.loud;
            self.loud = self.loud.saturating_sub(64);
        }
        self.turns.settle();
        (to, lines)
    }

    /// By lot, and more often near to nothing than far from it.
    fn lot(&mut self) -> i16 {
        let one = random(&mut self.seed_of_changes).wrapping_shr(1);
        one.saturating_add(random(&mut self.seed_of_changes).wrapping_shr(1))
    }

    fn change(&mut self, loud: i32, lines: &mut [i16; ORDER]) -> i32 {
        /// By how much the noise is made louder or softer at most, and the frequencies changed: that much for the first, and for each more so much.
        const LOUDER: i16 = 75;
        const FIRST: i16 = 256;
        const STEP: i16 = 2;
        /// The first is at least so high, and each so far from the last. The last is at most at 6400 Hz.
        const LOWEST: i16 = 128;
        const GAP: i16 = 448;
        const HIGHEST: i16 = 16384;
        let loud = more(loud, self.lot(), LOUDER).max(0);
        let (mut least, mut by) = (LOWEST, FIRST);
        for to in lines.iter_mut().take(ORDER - 1) {
            *to = to.saturating_add(nearest(self.lot(), by)).max(least);
            least = to.saturating_add(GAP);
            by = by.saturating_add(STEP);
        }
        lines[ORDER - 2] = lines[ORDER - 2].min(HIGHEST);
        loud
    }

    /// Noise that is so loud.
    fn noise(&mut self, loud: i32) -> [i16; FRAME] {
        let loud = loud.wrapping_shr(9);
        let whole = high(loud);
        let part = low(loud.saturating_sub(upper(whole)).wrapping_shr(1));
        let own = pow2(whole.saturating_add(15), part);
        let by = norm32(own);
        let level = high(up32(own, by));
        let mut to = [0; FRAME];
        to.fill_with(|| random(&mut self.seed).wrapping_shr(4));
        let (sum, up_by) = dot(&to, &to);
        let (sum, up_by) = by_root(sum, up_by);
        let gain = mult(level, high(sum));
        let by = 15i16.saturating_sub(by).saturating_add(up_by).saturating_add(4);
        to.map(|own| up(mult(own, gain), by))
    }
}
