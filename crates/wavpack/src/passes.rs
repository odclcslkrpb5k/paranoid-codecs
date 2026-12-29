//! Predictions: each pass adds to every sample a part of one before it, of its own channel or of the other, and learns how large that part should
//! be (`unpack.c`, `decorr_utils.c`).

use crate::words::power;
use crate::{pairs, short};

/// Passes at the most.
const MOST: usize = 16;
/// How far back a sample can be that is taken as it is.
const FAR: usize = 8;
/// A part of a sample is told in so many of its 1024ths.
const PARTS: u32 = 10;

/// What a pass goes by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Way {
    /// The sample so many before.
    #[default]
    Unknown,
    Before(usize),
    /// As the last two go on: in a line, or half as steeply.
    Line,
    Half,
    /// The other channel's: the first by the one before of the second, and the second by the first; the other way round; or both by the ones before.
    First,
    Second,
    Both,
}

#[derive(Clone, Copy, Debug, Default)]
struct Pass {
    way: Way,
    /// How much a part grows or shrinks by each time.
    step: i32,
    parts: [i32; 2],
    /// Samples before, the oldest first; of [`Way::Line`] and [`Way::Half`] the last first.
    past: [[i32; 2]; FAR],
}

/// All passes of a block, in the order in which they are stored: the last is the first to be made.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Passes {
    all: [Pass; MOST],
    count: usize,
}

/// A part of a sample, to the nearest.
#[inline]
fn part(of: i32, by: i32) -> i32 {
    let own = i64::from(of).wrapping_mul(by.into()).wrapping_add(1 << (PARTS - 1));
    let [a, b, c, d, ..] = own.wrapping_shr(PARTS).to_le_bytes();
    i32::from_le_bytes([a, b, c, d])
}

/// Makes a part more or less, by whether what is left had the sign of what it was told by.
#[inline]
fn learn(by: &mut i32, step: i32, from: i32, left: i32) {
    if from != 0 && left != 0 {
        *by = by.wrapping_add(if from ^ left < 0 { step.wrapping_neg() } else { step });
    }
}

/// The same of what goes by the other channel: never more than the whole of it.
#[inline]
fn learn_within(by: &mut i32, step: i32, from: i32, left: i32) {
    /// The whole.
    const WHOLE: i32 = 1 << PARTS;
    if from != 0 && left != 0 {
        *by = if from ^ left < 0 {
            by.wrapping_sub(step).max(-WHOLE)
        } else {
            by.wrapping_add(step).min(WHOLE)
        };
    }
}

impl Passes {
    /// What they go by. `None` if there is no such.
    pub(crate) fn read(own: &[u8], is_one: bool) -> Option<Self> {
        let mut to = Self { count: own.len(), ..Self::default() };
        if own.len() > MOST {
            return None;
        }
        for (to, own) in to.all.iter_mut().zip(own) {
            to.way = match own & 31 {
                at @ 6..=13 => Way::Before(usize::from(at).wrapping_sub(5)),
                22 => Way::Line,
                23 => Way::Half,
                4 if !is_one => Way::First,
                3 if !is_one => Way::Second,
                2 if !is_one => Way::Both,
                _ => return None,
            };
            to.step = own.wrapping_shr(5).into();
        }
        Some(to)
    }

    fn own(&mut self) -> impl Iterator<Item = &mut Pass> {
        self.all.iter_mut().take(self.count)
    }

    /// How large the parts are at first: in eighths, and rounded.
    pub(crate) fn parts(&mut self, own: &[u8], is_one: bool) -> Option<()> {
        if own.len().wrapping_shr(u32::from(!is_one)) > self.count {
            return None;
        }
        let mut own = own.iter().map(|own| {
            let by = i32::from(own.cast_signed()).wrapping_mul(8);
            if by > 0 { by.wrapping_add(by.wrapping_add(64).wrapping_shr(7)) } else { by }
        });
        for pass in self.own() {
            let one = own.next();
            let two = if is_one { None } else { own.next() };
            pass.parts = match (one, two) {
                (Some(one), None) if is_one => [one, 0],
                (Some(one), Some(two)) => [one, two],
                _ => [0; 2],
            };
        }
        Some(())
    }

    /// The samples before the first.
    pub(crate) fn past(&mut self, own: &[u8], is_one: bool) -> Option<()> {
        let mut all = own.as_chunks::<2>().0.iter().map(|own| power(short(*own)));
        for pass in self.own() {
            pass.past = [[0; 2]; FAR];
        }
        for pass in self.own() {
            if all.len() == 0 {
                break;
            }
            let [first, second, ..] = &mut pass.past;
            match pass.way {
                Way::Before(count) => {
                    for to in pass.past.iter_mut().take(count) {
                        for to in to.iter_mut().take(if is_one { 1 } else { 2 }) {
                            *to = all.next()?;
                        }
                    }
                }
                Way::Line | Way::Half => {
                    (first[0], second[0]) = (all.next()?, all.next()?);
                    if !is_one {
                        (first[1], second[1]) = (all.next()?, all.next()?);
                    }
                }
                Way::Unknown | Way::First | Way::Second | Way::Both => {
                    *first = [all.next()?, all.next()?];
                }
            }
        }
        (all.len() == 0 && own.len().is_multiple_of(2)).then_some(())
    }

    /// Makes samples of what is left of them; of two channels those of each time are beside each other.
    pub(crate) fn make(&mut self, all: &mut [i32], is_one: bool) {
        for pass in self.all.iter_mut().take(self.count).rev() {
            match pass.way {
                Way::Before(_) | Way::Line | Way::Half if is_one => {
                    pass.alone(all.as_chunks_mut::<1>().0);
                }
                Way::Before(_) | Way::Line | Way::Half => pass.alone(pairs(all)),
                Way::Unknown | Way::First | Way::Second | Way::Both => pass.across(pairs(all)),
            }
        }
    }
}

impl Pass {
    /// Each channel by itself.
    fn alone<const N: usize>(&mut self, all: &mut [[i32; N]]) {
        let step = self.step;
        if let Way::Before(count) = self.way {
            // (So many at once hang on none of each other.)
            for all in all.chunks_mut(count.max(1)) {
                for (to, past) in all.iter_mut().zip(&mut self.past) {
                    for ((to, past), by) in to.iter_mut().zip(past).zip(&mut self.parts) {
                        let own = part(*past, *by).wrapping_add(*to);
                        learn(by, step, *past, *to);
                        (*to, *past) = (own, own);
                    }
                }
            }
            return;
        }
        let is_half = self.way == Way::Half;
        let [last, older, ..] = &mut self.past;
        for to in all {
            let past = last.iter_mut().zip(&mut *older);
            for ((to, (last, older)), by) in to.iter_mut().zip(past).zip(&mut self.parts) {
                let more = last.wrapping_sub(*older);
                let from = last.wrapping_add(if is_half { more.wrapping_shr(1) } else { more });
                let own = part(from, *by).wrapping_add(*to);
                learn(by, step, from, *to);
                (*older, *last, *to) = (*last, own, own);
            }
        }
    }

    /// Each channel by the other.
    fn across(&mut self, all: &mut [[i32; 2]]) {
        let (step, [first, second]) = (self.step, &mut self.parts);
        // (What the first goes by, and what the second does.)
        let [past, ..] = &mut self.past;
        let made = |by: &mut i32, from: i32, left: i32| {
            let own = part(from, *by).wrapping_add(left);
            learn_within(by, step, from, left);
            own
        };
        for [one, two] in all {
            match self.way {
                Way::First => {
                    *one = made(first, past[0], *one);
                    *two = made(second, *one, *two);
                    past[0] = *two;
                }
                Way::Second => {
                    *two = made(second, past[1], *two);
                    *one = made(first, *two, *one);
                    past[1] = *one;
                }
                Way::Unknown | Way::Before(_) | Way::Line | Way::Half | Way::Both => {
                    *one = made(first, past[0], *one);
                    *two = made(second, past[1], *two);
                    *past = [*two, *one];
                }
            }
        }
    }
}
