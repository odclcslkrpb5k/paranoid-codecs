//! AMR of 16000 samples a second (3GPP TS 26.190, and 26.191 to 26.193 for what is missing or silent; also ITU-T G.722.2): nine rates from 6.6 to
//! 23.85 kbit/s.
//!
//! It is made as narrow AMR is, at 12800 samples a second and with sixteen frequencies. What is above 6.4 kHz is not told at all: it is noise, as
//! loud as what is below it lets expect. Only the fastest mode tells how loud.

use crate::Kind;
use crate::ops::{
    by_root, down, down32, high, less, log2, low, middle, more, mult, nearest, norm16, norm32,
    part, pow2, random, root, round, split, times, twice, up, up32, upper,
};
use crate::still::State;
use crate::wide_above::{Above, Below, Upward, dot};
use crate::wide_numbers::{
    BITS, FIRST, FIRST_FIVE, FIRST_HOME, FIRST_THREE, FIVE_FOUR, HOME_BITS, HOMES, LAST, LAST_FOUR,
    LAST_SEVEN, LAST_THREE, LEVELS, LOW_LEVELS, MEANS, ORDERS, SPREAD, TAPS, THIRD_THREE, THREE,
    WAVE,
};
use crate::wide_still::Still;

/// Frequencies of a throat, and places of its filter.
pub(crate) const ORDER: usize = 16;
/// Places of the filter for what is above, in the slowest mode.
pub(crate) const HIGH: usize = 20;
/// Samples of a frame as they are made, and as they are heard; and of a part of it.
pub(crate) const FRAME: usize = 256;
pub(crate) const HEARD: usize = 320;
pub(crate) const PART: usize = 64;
/// The farthest that sound is taken from, and the nearest.
const FARTHEST: i16 = 231;
const NEAREST: i16 = 34;
/// Samples before a part that are kept: that far, and what a sample between others is made of.
const PAST: usize = 248;
/// The most bits that sound is kept up by, for exactness.
const MOST_UP: i16 = 8;
/// Frequencies are at least so far from each other: 50 Hz, of 6400 as 2^14.
const GAP: i16 = 128;

/// The modes that something is told of: 6.6, 8.85, 12.65 and 23.85 kbit/s.
const M660: usize = 0;
const M885: usize = 1;
pub(crate) const M2385: usize = 8;
/// What is told of the noise while nobody speaks.
const STILL: usize = 9;

/// A filter: the numbers that earlier samples are taken with, of 2^12. For sixteen places the rest is nothing.
pub(crate) type Filter = [i16; HIGH + 1];

/// What the next frame needs of those before.
#[derive(Clone, Debug)]
pub(crate) struct Wide {
    kept: Kept,
    /// Cosines of the last frame's frequencies, and the frequencies.
    throat: [i16; ORDER],
    lines: [i16; ORDER],
    /// The last three good frames'.
    good: [[i16; ORDER]; 3],
    gains: Gains,
    backs: [i16; 5],
    seeds: (i16, i16),
    trouble: i16,
    was_bad: bool,
    /// Frames of late that a sender said nobody spoke in: until one with a voice, and the same with those that are missing.
    quiet: i16,
    quiet_all: i16,
    still: Still,
    above: Above,
    upward: Upward,
    mode: usize,
    was_home: bool,
}

/// What begins anew after silence.
#[derive(Clone, Debug)]
struct Kept {
    /// The sound before it was in the throat, up by so many bits, and room for a part and one sample more.
    past: [i16; PAST + PART + 1],
    up: i16,
    ups: [i16; 4],
    /// What the frequencies were told as.
    told: [i16; ORDER],
    is_first: bool,
    /// How loud pulses are, without small changes.
    calm: i32,
    /// How much sharper pulses are made.
    tilt: i16,
    phase: Phase,
    /// How far back the last good part's earlier sound was.
    back: i16,
}

impl Kept {
    /// Before the first frame: silence, and room to be made louder as far as that goes.
    const NEW: Self = Self {
        past: [0; PAST + PART + 1],
        up: MOST_UP,
        ups: [MOST_UP; 4],
        told: [0; ORDER],
        is_first: true,
        calm: 0,
        tilt: 0,
        phase: Phase { shares: [0; 6], last: 0, loud: 0 },
        back: 64,
    };
}

/// Spreads pulses where they are few.
#[derive(Clone, Debug)]
struct Phase {
    shares: [i16; 6],
    last: i16,
    loud: i16,
}

/// How much of the earlier sound is taken, and how loud pulses are.
#[derive(Clone, Debug)]
struct Gains {
    ahead: [i16; 4],
    good: i16,
    shares: [i16; 5],
    louds: [i16; 5],
    /// The shares of good parts only.
    good_shares: [i16; 5],
}

/// The bits of a frame, those of one number after the other.
#[derive(Clone, Debug)]
pub(crate) struct Told {
    own: [u8; 480],
    at: usize,
}

impl Told {
    /// Out of the order that a file has them in: those that matter most come first.
    fn new(mode: usize, data: &[u8]) -> Self {
        let mut own = [0; 480];
        let order = ORDERS.get(mode).copied().unwrap_or(&[]);
        for (to, at) in order.iter().zip(0usize..480) {
            let byte = data.get(at.wrapping_shr(3)).copied().unwrap_or(0);
            let bit = byte.wrapping_shr(7u32.wrapping_sub(u32::try_from(at & 7).unwrap_or(0))) & 1;
            if let Some(own) = own.get_mut(usize::from(*to)) {
                *own = bit;
            }
        }
        Self { own, at: 0 }
    }

    pub(crate) fn next(&mut self, count: usize) -> i16 {
        let mut to = 0i16;
        for own in self.own.iter().skip(self.at).take(count) {
            to = to.wrapping_shl(1) | i16::from(*own);
        }
        self.at = self.at.saturating_add(count);
        to
    }

    pub(crate) fn place(&mut self, count: usize) -> usize {
        usize::try_from(self.next(count)).unwrap_or(0)
    }

    /// Whether a frame says that all is to be as at the beginning. The first after another needs only its first part to be so.
    fn is_home(&self, mode: usize, is_first: bool) -> bool {
        let home = HOMES.get(mode).copied().unwrap_or(&[]);
        let all = BITS.get(mode).copied().unwrap_or(0);
        let first = FIRST_HOME.get(mode).copied().unwrap_or(0);
        // (How loud what is above is, which the fastest mode tells, does not matter in it. And of it all has to be so.)
        let count = if is_first && mode != M2385 { first } else { all };
        let is_open = |at: usize| mode == M2385 && HOME_BITS.iter().any(|own| own.contains(&at));
        self.own.iter().zip(0..count).all(|(own, at)| {
            let word = home.get(at / 15).copied().unwrap_or(0);
            let bit =
                word.wrapping_shr(14u32.wrapping_sub(u32::try_from(at % 15).unwrap_or(0))) & 1;
            i16::from(*own) == bit || is_open(at)
        })
    }
}

/// From frequencies to their cosines. The last is told as half.
pub(crate) fn cosines<const N: usize>(own: &[i16; N]) -> [i16; N] {
    let mut to = *own;
    if let Some(last) = to.last_mut() {
        *last = up(*last, 1);
    }
    for own in &mut to {
        let at = usize::try_from(own.wrapping_shr(7)).unwrap_or(0);
        let first = WAVE.get(at).copied().unwrap_or(0);
        let next = WAVE.get(at.saturating_add(1)).copied().unwrap_or(0);
        let between = twice(next.saturating_sub(first), *own & 0x7F);
        *own = first.saturating_add(low(between.wrapping_shr(8)));
    }
    to
}

/// Puts frequencies apart that are too near to each other. (The last is none of them.)
pub(crate) fn apart(own: &mut [i16; ORDER]) {
    let mut least = GAP;
    for own in own.iter_mut().take(ORDER - 1) {
        *own = (*own).max(least);
        least = own.saturating_add(GAP);
    }
}

/// The product of so many polynomials of the second degree, every second cosine in one of them. For the longer filter two bits less, so that there is
/// room.
fn product(own: &[i16], count: usize, is_long: bool) -> [i32; 11] {
    let (one, quarter) = if is_long { (256, 64) } else { (1024, 256) };
    let mut all = [0i32; 11];
    let mut cosines = own.iter().step_by(2).copied();
    all[0] = twice(4096, one);
    all[1] = less(0, cosines.next().unwrap_or(0), quarter);
    for (cosine, last) in cosines.zip(2..count.saturating_add(1)) {
        for at in (1..=last).rev() {
            let before = all.get(at.wrapping_sub(1)).copied().unwrap_or(0);
            let two = at.checked_sub(2).and_then(|at| all.get(at)).copied().unwrap_or(0);
            let Some(to) = all.get_mut(at) else { continue };
            *to = if at == 1 {
                less(*to, cosine, quarter)
            } else {
                let own = if at == last { two } else { *to };
                own.saturating_sub(up32(times(split(before), cosine), 1)).saturating_add(two)
            };
        }
    }
    if is_long { all.map(|own| up32(own, 2)) } else { all }
}

/// The filter that has a throat's frequencies, of sixteen or twenty places. `is_fitted`: with fewer bits after the point if it needs more before.
pub(crate) fn filter(cosines: &[i16], is_fitted: bool) -> Filter {
    let half = cosines.len().wrapping_shr(1);
    let is_long = half > 8;
    let last = cosines.last().copied().unwrap_or(0);
    let mut one = product(cosines, half, is_long);
    let mut two = product(cosines.get(1..).unwrap_or_default(), half.saturating_sub(1), is_long);
    for at in (2..half).rev() {
        let before = two.get(at.wrapping_sub(2)).copied().unwrap_or(0);
        if let Some(to) = two.get_mut(at) {
            *to = to.saturating_sub(before);
        }
    }
    for (one, two) in one.iter_mut().zip(&mut two).take(half) {
        *one = one.saturating_add(times(split(*one), last));
        *two = two.saturating_sub(times(split(*two), last));
    }
    let sums = |at: usize| {
        let (one, two) = (one.get(at).copied(), two.get(at).copied());
        let (one, two) = (one.unwrap_or(0), two.unwrap_or(0));
        (one.saturating_add(two), one.saturating_sub(two))
    };
    let mut most = 1i32;
    for (own, other) in (1..half).map(sums) {
        most |= own.saturating_abs() | other.saturating_abs();
    }
    let less = if is_fitted { 4i16.saturating_sub(norm32(most)).max(0) } else { 0 };
    let by = less.saturating_add(12);
    let mut to = [0i16; HIGH + 1];
    let mut put = |at: usize, own: i16| {
        if let Some(to) = to.get_mut(at) {
            *to = own;
        }
    };
    put(0, down(4096, less));
    for at in 1..half {
        let (own, other) = sums(at);
        put(at, low(crate::ops::nearest32(own, by)));
        put(cosines.len().saturating_sub(at), low(crate::ops::nearest32(other, by)));
    }
    let middle = one.get(half).copied().unwrap_or(0);
    let middle = middle.saturating_add(times(split(middle), last));
    put(half, low(crate::ops::nearest32(middle, by)));
    put(cosines.len(), crate::ops::nearest16(last, less.saturating_add(3)));
    to
}

/// How much of the new frequencies is in each part of a frame, of 2^15.
const STEPS: [i16; 4] = [14746, 26214, 31457, 32767];

/// The filters of the four parts, on the way from the last throat to the new.
fn between(last: &[i16; ORDER], new: &[i16; ORDER]) -> [Filter; 4] {
    let mut to = [filter(new, false); 4];
    for (to, by) in to.iter_mut().zip(STEPS).take(3) {
        let rest = i16::MAX.saturating_sub(by).saturating_add(1);
        let mut own = [0; ORDER];
        for ((own, last), new) in own.iter_mut().zip(last).zip(new) {
            *own = round(more(twice(*last, rest), *new, by));
        }
        *to = filter(&own, false);
    }
    to
}

/// The frequencies of a part, on the way from the last to the new.
fn towards(last: &[i16; ORDER], new: &[i16; ORDER], at: usize) -> [i16; ORDER] {
    let by = STEPS.get(at).copied().unwrap_or(0);
    let mut to = *new;
    for (to, last) in to.iter_mut().zip(last) {
        *to = round(more(twice(*last, i16::MAX.saturating_sub(by)), *to, by));
    }
    to
}

/// Moves sound up or down by so many bits.
fn scale(own: &mut [i16], by: i16) {
    for own in own {
        *own = round(up32(upper(*own), by));
    }
}

/// A row of a book, the numbers of several parts of it one after the other.
fn row<const N: usize>(book: &[[i16; N]], at: usize) -> [i16; N] {
    book.get(at).copied().unwrap_or([0; N])
}

/// What was read of the frequencies.
fn told_lines(mode: usize, told: &mut Told) -> [i16; ORDER] {
    let (first, last) = (row(&FIRST, told.place(8)), row(&LAST, told.place(8)));
    let mut to = [0; ORDER];
    for (to, own) in to.iter_mut().zip(first.iter().chain(&last)) {
        *to = *own;
    }
    let mut rest = [0; ORDER];
    if mode == M660 {
        let one = row(&FIRST_FIVE, told.place(7));
        let two = row(&FIVE_FOUR, told.place(7));
        let three = row(&LAST_SEVEN, told.place(6));
        for (to, own) in rest.iter_mut().zip(one.iter().chain(&two).chain(&three)) {
            *to = *own;
        }
    } else {
        let one = row(&FIRST_THREE, told.place(6));
        let two = row(&THREE, told.place(7));
        let three = row(&THIRD_THREE, told.place(7));
        let four = row(&LAST_THREE, told.place(5));
        let five = row(&LAST_FOUR, told.place(5));
        let all = one.iter().chain(&two).chain(&three).chain(&four).chain(&five);
        for (to, own) in rest.iter_mut().zip(all) {
            *to = *own;
        }
    }
    for (to, own) in to.iter_mut().zip(rest) {
        *to = to.saturating_add(own);
    }
    to
}

/// What a frame says of itself.
#[derive(Clone, Copy, Debug)]
struct Frame {
    mode: usize,
    is_bad: bool,
    /// Nothing of it is there.
    is_lost: bool,
    /// How little the frequencies change, of 2^15.
    calm: i16,
}

impl Wide {
    /// Before the first frame, and after one that says "as at the beginning": as the reference has it (TS 26.173).
    pub(crate) const NEW: Self = Self {
        kept: Kept::NEW,
        throat: crate::wide_numbers::THROAT,
        lines: crate::wide_numbers::LINES,
        good: [crate::wide_numbers::LINES; 3],
        gains: Gains {
            ahead: [-14336; 4],
            good: 0,
            shares: [0; 5],
            louds: [0; 5],
            good_shares: [0; 5],
        },
        backs: [64; 5],
        seeds: (21845, 21845),
        trouble: 0,
        was_bad: false,
        quiet: 0,
        quiet_all: 0,
        still: Still::NEW,
        above: Above::NEW,
        upward: Upward::NEW,
        mode: 0,
        was_home: true,
    };

    /// The 320 samples of a frame, of 14 bits.
    pub(crate) fn frame(&mut self, kind: Kind, mode: Option<usize>, data: &[u8]) -> [i16; HEARD] {
        let mode = mode.unwrap_or(self.mode);
        self.mode = mode;
        let has_numbers = matches!(kind, Kind::First | Kind::Update | Kind::Damaged);
        let mut told = Told::new(if has_numbers { STILL } else { mode }, data);
        let is_speech = kind == Kind::Good;
        if self.was_home && is_speech && told.is_home(mode, true) {
            *self = Self { mode, ..Self::NEW };
            return [HOME; HEARD];
        }
        let is_home = !self.was_home && is_speech && told.is_home(mode, false);
        let state = self.still.turns.next(kind, self.quiet_all);
        let is_lost = matches!(kind, Kind::Nothing | Kind::Lost);
        let is_bad = is_lost || kind == Kind::Bad;
        self.trouble = if is_bad {
            self.trouble.saturating_add(1).min(6)
        } else {
            self.trouble.wrapping_shr(1)
        };
        if self.still.turns.state != State::Speech {
            self.trouble = 5;
            self.was_bad = self.still.turns.state == State::Fading;
        }
        let mut own = if state == State::Speech {
            self.speech(mode, (is_bad, is_lost), &mut told)
        } else {
            self.quiet(state, (mode, is_bad), &mut told)
        };
        self.still.turns.state = state;
        self.was_bad = is_bad;
        for own in &mut own {
            *own &= !3;
        }
        if is_home {
            *self = Self { mode, ..Self::NEW };
        }
        self.was_home = is_home;
        own
    }

    /// A frame while nobody speaks.
    fn quiet(
        &mut self,
        state: State,
        (mode, is_bad): (usize, bool),
        told: &mut Told,
    ) -> [i16; HEARD] {
        let (wave, lines) = self.still.frame(state, told);
        let filter = filter(&cosines(&lines), true);
        let mut to = [0; HEARD];
        let parts = to.as_chunks_mut::<80>().0.iter_mut().zip(wave.as_chunks::<PART>().0);
        for (to, wave) in parts {
            *to = self.upward.run(&filter, wave, 0);
            // (Where a sender of the fastest mode tells of noise, what is above it is as loud as its second step.)
            let loud = (mode == M2385 && !is_bad).then_some(1);
            let below = Below {
                mode,
                wave,
                up: 0,
                own: &self.upward.own,
                is_quiet: self.quiet > 0,
                loud,
                filter: &filter,
                lines: None,
            };
            self.above.add(&below, to);
        }
        self.kept = Kept::NEW;
        self.lines = lines;
        to
    }

    /// The frequencies of a frame; and how little they change.
    fn throat(&mut self, mode: usize, is_bad: bool, told: &mut Told) -> [i16; ORDER] {
        /// How much of what was told last stays: a third, of 2^15.
        const STAYS: i16 = 10923;
        let new = told_lines(mode, told);
        let mut to = [0; ORDER];
        if !is_bad {
            for (((to, own), mean), last) in
                to.iter_mut().zip(new).zip(MEANS).zip(&mut self.kept.told)
            {
                *to = own.saturating_add(mean).saturating_add(mult(STAYS, *last));
                *last = own;
            }
            self.good.rotate_right(1);
            self.good[0] = to;
            apart(&mut to);
            return to;
        }
        let [one, two, three] = &self.good;
        let good = one.iter().zip(two).zip(three);
        let all = to.iter_mut().zip(good).zip(MEANS).zip(&mut self.kept.told).zip(self.lines);
        for ((((to, ((one, two), three)), mean), last), before) in all {
            // (The mean of the last three and of all.)
            let sum = more(more(twice(mean, 8192), *one, 8192), *two, 8192);
            let mean = round(more(sum, *three, 8192));
            *to = mult(29491, before).saturating_add(mult(3277, mean));
            let own = mean.saturating_add(mult(*last, STAYS));
            *last = to.saturating_sub(own).wrapping_shr(1);
        }
        apart(&mut to);
        to
    }

    /// A frame of speech.
    fn speech(
        &mut self,
        mode: usize,
        (is_bad, is_lost): (bool, bool),
        told: &mut Told,
    ) -> [i16; HEARD] {
        let has_voice = told.next(1) == 1;
        if !is_bad {
            let next = |own: i16| if has_voice { 0 } else { own.saturating_add(1) };
            (self.quiet, self.quiet_all) = (next(self.quiet), next(self.quiet_all));
        } else if self.quiet_all > 0 {
            self.quiet_all = self.quiet_all.saturating_add(1);
        }
        let lines = self.throat(mode, is_bad, told);
        let new = cosines(&lines);
        if self.kept.is_first {
            self.kept.is_first = false;
            self.throat = new;
        }
        let filters = between(&self.throat, &new);
        self.throat = new;
        let far = lines.iter().zip(self.lines).take(ORDER - 1).fold(0, |sum, (own, last)| {
            let own = own.saturating_sub(last);
            more(sum, own, own)
        });
        let calm = 20480i16.saturating_sub(mult(high(up32(far, 8)), 26214));
        let frame = Frame { mode, is_bad, is_lost, calm: up(calm, 1).max(0) };
        let before = self.lines;
        self.lines = lines;
        let mut to = [0; HEARD];
        let mut least = 0;
        for ((to, filter), at) in to.as_chunks_mut::<80>().0.iter_mut().zip(&filters).zip(0usize..4)
        {
            let wave = self.part(frame, told, (at, &mut least));
            let lines = (mode == M660).then(|| towards(&before, &self.lines, at));
            if lines.is_none() {
                self.above.shorten();
            }
            let up = self.kept.up;
            *to = self.upward.run(filter, &wave, up);
            let loud = (mode == M2385).then(|| told.place(4)).filter(|_| !is_bad);
            let below = Below {
                mode,
                wave: &wave,
                up,
                own: &self.upward.own,
                is_quiet: self.quiet > 0,
                loud,
                filter,
                lines: lines.as_ref(),
            };
            self.above.add(&below, to);
        }
        // (The sound of this frame, as loud as it is.)
        let mut own = [0; FRAME];
        for (to, own) in own.iter_mut().zip(self.kept.past.iter().skip(PAST + PART - FRAME)) {
            *to = *own;
        }
        scale(&mut own, self.kept.up.saturating_neg());
        self.still.keep(&self.lines, &own);
        to
    }

    /// How far back the earlier sound of a part is, and how many quarters of a sample more.
    fn back(&mut self, frame: Frame, told: &mut Told, at: usize, least: &mut i16) -> (i16, i16) {
        let is_whole = at == 0 || at == 2 && frame.mode > M660;
        let is_slow = frame.mode <= M885;
        let (mut back, mut quarters);
        if is_whole {
            let own = told.next(if is_slow { 8 } else { 9 });
            (back, quarters) = match own {
                // (Halves up to 92, then whole ones.)
                ..116 if is_slow => {
                    (own.wrapping_shr(1).saturating_add(NEAREST), (own & 1).wrapping_mul(2))
                }
                _ if is_slow => (own.saturating_sub(24), 0),
                // (Quarters up to 128, halves up to 160.)
                ..376 => (own.wrapping_shr(2).saturating_add(NEAREST), own & 3),
                376..440 => {
                    let own = own.saturating_sub(376);
                    (own.wrapping_shr(1).saturating_add(128), (own & 1).wrapping_mul(2))
                }
                _ => (own.saturating_sub(280), 0),
            };
            *least = back.saturating_sub(8).clamp(NEAREST, FARTHEST - 15);
        } else if is_slow {
            let own = told.next(5);
            back = own.wrapping_shr(1).saturating_add(*least);
            quarters = (own & 1).wrapping_mul(2);
        } else {
            let own = told.next(6);
            back = own.wrapping_shr(2).saturating_add(*least);
            quarters = own & 3;
        }
        if frame.is_bad {
            back = self.guessed(back, frame.is_lost);
            quarters = 0;
        }
        (back, quarters)
    }

    /// How far back it is where that may be wrong, or is not known.
    fn guessed(&mut self, back: i16, is_lost: bool) -> i16 {
        let backs = self.backs;
        let newest = backs[0];
        let least = backs.iter().fold(i16::MAX, |least, own| least.min(*own));
        let most = backs.iter().fold(0, |most, own| (*own).max(most));
        let shares = self.gains.good_shares;
        let few = shares.iter().fold(i16::MAX, |least, own| least.min(*own));
        let far = most.saturating_sub(least);
        // (Voices that are clear keep their pitch.)
        let is_even = few > 8192 && far < 10;
        let is_clear = shares[4] > 8192 && shares[3] > 8192;
        if !is_lost {
            let sum = backs.iter().fold(0i16, |sum, own| sum.saturating_add(*own));
            let mean = mult(sum, 6554);
            let is_between = back > least && back < most;
            let near = back.saturating_sub(newest);
            if far < 10 && back > least.saturating_sub(5) && back.saturating_sub(most) < 5
                || is_clear && near > -10 && near < 10
                || few < 6554 && shares[4] == few && is_between
                || far < 70 && is_between
                || back > mean && back < most
            {
                return back;
            }
        }
        let own = match (is_even, is_clear) {
            (true, _) if is_lost => self.kept.back,
            (false, false) => self.lot(&backs),
            _ => newest,
        };
        own.min(most).max(least)
    }

    /// The mean of the three longest, and by lot some more or less.
    fn lot(&mut self, backs: &[i16; 5]) -> i16 {
        let mut own = *backs;
        // (In order: of five there are ten pairs.)
        for _ in 0..5 {
            for at in 1..5usize {
                let (one, other) = (own.get(at.wrapping_sub(1)).copied(), own.get(at).copied());
                if let (Some(one), Some(other)) = (one, other)
                    && one > other
                {
                    own.swap(at.wrapping_sub(1), at);
                }
            }
        }
        let [_, _, one, two, three] = own;
        let far = three.saturating_sub(one).min(40).wrapping_shr(1);
        let more = mult(far, random(&mut self.seeds.1));
        mult(one.saturating_add(two).saturating_add(three), 10923).saturating_add(more)
    }

    /// The pulses of a part.
    fn pulses(&mut self, frame: Frame, told: &mut Told) -> [i16; PART] {
        if frame.is_lost {
            let mut to = [0; PART];
            to.fill_with(|| random(&mut self.seeds.0).wrapping_shr(3));
            return to;
        }
        crate::wide_pulses::read(frame.mode, told)
    }

    /// A part of a frame before it is in the throat.
    fn part(
        &mut self,
        frame: Frame,
        told: &mut Told,
        (at, least): (usize, &mut i16),
    ) -> [i16; PART] {
        let is_slow = frame.mode <= M885;
        self.kept.past.rotate_left(PART);
        let (back, quarters) = self.back(frame, told, at, least);
        self.take(back, quarters);
        let is_plain = frame.is_lost || !is_slow && told.next(1) == 1;
        if !is_plain {
            self.dull();
        }
        let mut pulses = self.pulses(frame, told);
        sharpen(&mut pulses, self.kept.tilt);
        // (Pulses come again where a turn of the voice is over: 0.85 of them.)
        let turn = usize::try_from(back.saturating_add(i16::from(quarters > 2))).unwrap_or(PART);
        for at in turn..PART {
            let before = pulses.get(at.wrapping_sub(turn)).copied().unwrap_or(0);
            if let Some(to) = pulses.get_mut(at) {
                *to = round(more(upper(*to), before, 27853));
            }
        }
        let own = told.place(if is_slow { 6 } else { 7 });
        let quiet = self.quiet;
        let (share, gain) =
            self.gains.next(own, frame, (self.was_bad, self.trouble, quiet), &pulses);
        let loud = self.fit(gain);
        if !frame.is_bad {
            self.backs.rotate_right(1);
            self.backs[0] = back;
            self.kept.back = back;
        }
        let wave = self.wave();
        // (Where a voice is strong its turns are made stronger.)
        let mut soft = wave;
        scale(&mut soft, -3);
        let peaks = if is_slow { up(share, 1) } else { 0 };
        let strong = (peaks > 16384)
            .then(|| soft.map(|own| round(twice(mult(own, peaks), share).wrapping_shr(1))));
        let voice = voice(&soft, share, &pulses, loud);
        self.kept.tilt = voice.wrapping_shr(2).saturating_add(8192);
        let sum = |wave: i16, pulse: i16, loud: i16| {
            round(up32(more(up32(twice(pulse, loud), 5), wave, share), 1))
        };
        let mut most = 1i16;
        for (to, pulse) in self.kept.past.iter_mut().skip(PAST).zip(pulses) {
            *to = sum(*to, pulse, loud);
            most = most.max(to.saturating_abs());
        }
        self.kept.ups.rotate_right(1);
        self.kept.ups[0] = norm16(most).saturating_add(self.kept.up).saturating_sub(1);
        let kind = i16::try_from(frame.mode.min(2)).unwrap_or(2);
        self.kept.phase.spread(high(gain), share, &mut pulses, kind);
        let loud = round(up32(self.calm(gain, frame.calm, voice), self.kept.up));
        // (What is told as pulses is made sharper the more there is a voice.)
        let by = voice.wrapping_shr(3).saturating_add(4096);
        let before = std::iter::once(0).chain(pulses);
        let after = pulses.iter().copied().skip(1).chain(std::iter::once(0));
        let mut to = wave;
        for (((to, own), before), after) in to.iter_mut().zip(pulses).zip(before).zip(after) {
            let own = round(less(less(upper(own), after, by), before, by));
            *to = sum(*to, own, loud);
        }
        if let Some(strong) = strong {
            to = stronger(&to, &strong);
        }
        to
    }

    /// The last part of what was taken or made.
    fn wave(&self) -> [i16; PART] {
        self.kept.past.get(PAST..).and_then(|own| own.first_chunk()).copied().unwrap_or([0; PART])
    }

    /// Takes earlier sound for a part and one sample more, from so far back and so many quarters of a sample.
    fn take(&mut self, back: i16, quarters: i16) {
        let (back, part) = if quarters > 0 {
            (back.saturating_add(1), quarters.saturating_sub(1))
        } else {
            (back, 3)
        };
        let back = usize::try_from(back).unwrap_or(0);
        let part = usize::try_from(part).unwrap_or(0);
        for at in PAST..=PAST + PART {
            let from = at.saturating_sub(back).saturating_sub(15);
            let near = self.kept.past.iter().skip(from).take(32);
            let taps = TAPS.iter().skip(part).step_by(4);
            let sum = near.zip(taps).fold(0, |sum, (own, by)| more(sum, *own, *by));
            if let Some(to) = self.kept.past.get_mut(at) {
                *to = round(up32(sum, 1));
            }
        }
    }

    /// Makes it duller: 0.18, 0.64 and 0.18 of three samples.
    fn dull(&mut self) {
        let mut to = [0; PART];
        for (to, near) in to.iter_mut().zip(self.kept.past.array_windows::<3>().skip(PAST - 1)) {
            let [one, two, three] = *near;
            *to = round(more(more(twice(5898, one), 20972, two), 5898, three));
        }
        for (to, own) in self.kept.past.iter_mut().skip(PAST).zip(to) {
            *to = own;
        }
    }

    /// Moves all sound up as far as it can go, and says how loud pulses are then.
    fn fit(&mut self, gain: i32) -> i16 {
        let most = self.kept.ups.iter().fold(MOST_UP, |least, own| least.min(*own));
        let mut up = 0i16;
        let mut own = gain;
        while own < 0x0800_0000 && up < most {
            own = up32(own, 1);
            up = up.saturating_add(1);
        }
        let by = up.saturating_sub(self.kept.up);
        scale(self.kept.past.get_mut(..PAST + PART).unwrap_or_default(), by);
        self.kept.up = up;
        round(own)
    }

    /// How loud pulses are, without small changes where there is no voice and the throat stays as it is.
    fn calm(&mut self, gain: i32, calm: i16, voice: i16) -> i32 {
        let by = mult(calm, 16384i16.saturating_sub(voice.wrapping_shr(1)));
        let own = split(gain);
        // (1.5 dB nearer to the last.)
        let next = if gain < self.kept.calm {
            gain.saturating_add(times(own, 6226)).min(self.kept.calm)
        } else {
            times(own, 27536).max(self.kept.calm)
        };
        self.kept.calm = next;
        times(own, i16::MAX.saturating_sub(by)).saturating_add(times(split(next), by))
    }
}

/// A sample of a frame that says that all is as at the beginning.
const HOME: i16 = 8;

/// Makes pulses sharper: each less so much of the last.
fn sharpen(own: &mut [i16; PART], by: i16) {
    let mut last = 0;
    for own in own {
        let now = *own;
        *own = round(less(upper(now), last, by));
        last = now;
    }
}

/// How much more of a part is a voice than pulses: from -1 to 1, of 2^15.
fn voice(wave: &[i16; PART], share: i16, pulses: &[i16; PART], loud: i16) -> i16 {
    let (sum, by) = dot(wave, wave);
    // (The sound is up by three bits less than nothing.)
    let by = by.saturating_add(6);
    let own = twice(share, share);
    let more = norm32(own);
    let mut one = mult(high(sum), high(up32(own, more)));
    let by = by.saturating_sub(more).saturating_sub(10);
    let (sum, other_by) = dot(pulses, pulses);
    let more = norm16(loud);
    let own = up(loud, more);
    let mut two = mult(high(sum), mult(own, own));
    let other_by = other_by.saturating_sub(more.saturating_mul(2));
    let far = by.saturating_sub(other_by);
    if far >= 0 {
        one = one.wrapping_shr(1);
        two = down(two, far.saturating_add(1));
    } else {
        one = down(one, 1i16.saturating_sub(far));
        two = two.wrapping_shr(1);
    }
    let own = one.saturating_sub(two);
    let all = one.saturating_add(two).saturating_add(1);
    let size = part(own.saturating_abs(), all);
    if own < 0 { size.saturating_neg() } else { size }
}

/// What is added where a voice is strong, as loud as it was without.
fn stronger(own: &[i16; PART], strong: &[i16; PART]) -> [i16; PART] {
    let mut to = *own;
    for (to, strong) in to.iter_mut().zip(strong) {
        *to = to.saturating_add(*strong);
    }
    let energy = |own: &[i16; PART]| {
        own.iter().fold(0, |sum, own| more(sum, own.wrapping_shr(2), own.wrapping_shr(2)))
    };
    let sum = energy(&to);
    if sum == 0 {
        return to;
    }
    let by = norm32(sum).saturating_sub(1);
    let out = round(up32(sum, by));
    let sum = energy(own);
    let gain = if sum == 0 {
        0
    } else {
        let other = norm32(sum);
        let share = up32(part(out, round(up32(sum, other))).into(), 7);
        round(up32(root(down32(share, by.saturating_sub(other))), 9))
    };
    to.map(|own| high(up32(twice(own, gain), 2)))
}

impl Phase {
    /// Spreads pulses, the more the less voice there is and the slower the mode is.
    fn spread(&mut self, gain: i16, share: i16, own: &mut [i16; PART], kind: i16) {
        /// How much of the sound is taken from before where there is a voice, and where there is clearly one (0.6 and 0.9 of 2^14).
        const SOME: i16 = 9830;
        const MUCH: i16 = 14746;
        self.shares.rotate_right(1);
        self.shares[0] = share;
        let mut now: i16 = match share {
            ..SOME => 0,
            SOME..MUCH => 1,
            _ => 2,
        };
        if gain.saturating_sub(self.loud) > up(self.loud, 1) {
            now = 2.min(now.saturating_add(1));
        } else {
            let few = self.shares.iter();
            if few.fold(0u8, |few, own| few.saturating_add((*own < SOME).into())) > 2 {
                now = 0;
            }
            if now > self.last.saturating_add(1) {
                now = now.saturating_sub(1);
            }
        }
        self.loud = gain;
        self.last = now;
        let by = match now.saturating_add(kind) {
            0 => &SPREAD[0],
            1 => &SPREAD[1],
            _ => return,
        };
        let mut to = [0i16; PART * 2];
        for (pulse, at) in own.iter().zip(0..PART).filter(|(own, _)| **own != 0) {
            for (to, by) in to.iter_mut().skip(at).zip(by) {
                *to = to.saturating_add(nearest(*pulse, *by));
            }
        }
        let (first, last) = to.split_at_checked(PART).unwrap_or_default();
        for ((to, one), two) in own.iter_mut().zip(first).zip(last) {
            *to = one.saturating_add(*two);
        }
    }
}

impl Gains {
    fn next(
        &mut self,
        at: usize,
        frame: Frame,
        (was_bad, trouble, quiet): (bool, i16, i16),
        pulses: &[i16; PART],
    ) -> (i16, i32) {
        let (sum, by) = dot(pulses, pulses);
        let (sum, by) = by_root(sum, by.saturating_sub(24));
        let even = high(up32(sum, by.saturating_sub(3)));
        if frame.is_bad {
            return self.guessed(frame.is_lost, trouble, quiet, even);
        }
        // (The mean is 30 dB.)
        let mut sum = up32(upper(30), 8);
        for (own, by) in self.ahead.iter().zip([4096, 3277, 2458, 1638]) {
            sum = more(sum, by, *own);
        }
        let (whole, rest) = split(twice(high(sum), 5443).wrapping_shr(8));
        let expected = low(pow2(14, rest));
        let [share, own] = if frame.mode <= M885 { row(&LOW_LEVELS, at) } else { row(&LEVELS, at) };
        let mut gain = up32(twice(own, expected), whole.saturating_sub(14).saturating_add(4));
        if was_bad {
            // (Not much louder after what was missing.)
            let most = twice(self.good, 5120);
            if gain > most && gain > 6_553_600 {
                gain = most;
            }
        }
        self.good = round(up32(gain, 3));
        self.keep(share, self.good);
        self.good_shares.rotate_left(1);
        self.good_shares[4] = share;
        let gain = up32(times(split(gain), even), 3);
        let (whole, rest) = log2(own.into());
        self.ahead.rotate_right(1);
        self.ahead[0] = low(times((whole.saturating_sub(11), rest), 24660).wrapping_shr(3));
        (share, gain)
    }

    fn keep(&mut self, share: i16, loud: i16) {
        self.shares.rotate_left(1);
        self.shares[4] = share;
        self.louds.rotate_left(1);
        self.louds[4] = loud;
    }

    fn guessed(&mut self, is_lost: bool, trouble: i16, quiet: i16, even: i16) -> (i16, i32) {
        /// What is left of both after so much trouble, where nothing is there and where something is (of 2^15).
        const SHARES: [[i16; 7]; 2] = [
            [32767, 31130, 29491, 24576, 7537, 1638, 328],
            [32767, 32113, 31457, 24576, 7537, 1638, 328],
        ];
        const LOUDS: [[i16; 7]; 2] = [
            [32767, 16384, 8192, 8192, 8192, 4915, 3277],
            [32767, 32113, 32113, 32113, 32113, 32113, 22938],
        ];
        let at = usize::try_from(trouble).unwrap_or(0);
        let left = |all: &[[i16; 7]; 2]| {
            all.get(usize::from(!is_lost)).and_then(|own| own.get(at)).copied().unwrap_or(0)
        };
        let share = middle(&self.shares).min(15565);
        let mut loud = middle(&self.louds);
        if quiet <= 2 {
            loud = mult(left(&LOUDS), loud);
        }
        let sum = self.ahead.iter().fold(0, |sum, own| more(sum, *own, 8192));
        self.ahead.rotate_right(1);
        self.ahead[0] = high(sum).saturating_sub(3072).max(-14336);
        self.keep(share, loud);
        (mult(left(&SHARES), share), twice(loud, even))
    }
}
