//! The numbers of a block (13): with probabilities, or as codes of whole bits.

use crate::at;
use crate::bools::{Bools, Plain};
use crate::header::others;
use crate::set::{FIRST_AT, RUNS_AT, Set};
use crate::tables::LINES;

/// Numbers from 5 on have a kind: its least, and how likely the bits of what is above that are, the highest first (table 18, where one of the last kind's is missing;
/// VP8, whose description is public, has the same: RFC 6386, 13.2).
static LARGE: [(i32, &[u8]); 6] = [
    (5, &[159]),
    (7, &[165, 145]),
    (11, &[173, 148, 140]),
    (19, &[176, 155, 140, 135]),
    (35, &[180, 157, 141, 134, 130]),
    (67, &[254, 254, 243, 230, 196, 177, 153, 140, 133, 130, 129]),
];

/// The band of each number after the first (table 30).
static BANDS: [u8; 64] = bands();

#[expect(
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "made while it is built"
)]
const fn bands() -> [u8; 64] {
    // The last of each.
    let ends = [1, 4, 10, 21, 36, 63];
    let mut all = [0; 64];
    let (mut band, mut i) = (0u8, 1);
    let mut end = 0;
    while i < 64 {
        all[i] = band;
        if i == ends[end] {
            band += 1;
            end += 1;
        }
        i += 1;
    }
    all
}

/// The numbers of a block, column by column: the first as it is told, and the others times what the frame multiplies them by.
pub(crate) struct Numbers {
    pub(crate) all: [[i16; 8]; 8],
    /// How far they go, in the order in which they come.
    pub(crate) count: usize,
}

impl Numbers {
    /// Nothing but zeros, and the first number, which is always told.
    const NEW: Self = Self { all: [[0; 8]; 8], count: 1 };

    #[inline]
    fn put(&mut self, order: &[u8; 64], number: usize, own: i32, step: i16) {
        let place = usize::from(at(order, number)) & 63;
        let by = if number > 0 { i32::from(step) } else { 1 };
        if let Some(to) = self.all.as_flattened_mut().get_mut(place) {
            *to = crate::low(own.wrapping_mul(by));
        }
    }
}

/// How likely all choices are.
pub(crate) struct Likely {
    set: Set,
    /// Those for first numbers, by the plane and how many blocks beside it have one that is not 0.
    first: [[[u8; 11]; 3]; 2],
}

impl Likely {
    pub(crate) fn new(set: &Set) -> Self {
        let mut first = [[[0; 11]; 3]; 2];
        for (own, plane) in first.iter_mut().zip(0usize..2) {
            let told: [u8; 11] = set.some(FIRST_AT.wrapping_add(plane.wrapping_mul(11)));
            for (own, beside) in own.iter_mut().zip(0usize..3) {
                *own = told;
                for (own, lines) in own.iter_mut().zip(&LINES) {
                    let [times, more] = at(lines, beside);
                    let line = i32::from(*own).wrapping_mul(times).wrapping_add(128);
                    let line = line.wrapping_shr(8).wrapping_add(more).clamp(1, 255);
                    *own = u8::try_from(line).unwrap_or(1);
                }
            }
        }
        Self { set: *set, first }
    }

    /// Reads a block. `beside` is how many of the two blocks beside it have a first number that is not 0.
    pub(crate) fn read(
        &self,
        bits: &mut Bools<'_>,
        (plane, beside): (usize, usize),
        (order, step): (&[u8; 64], i16),
    ) -> Numbers {
        let mut own = Numbers::NEW;
        let mut probs = at(&at(&self.first, plane), beside);
        let mut number = 0usize;
        // (What the number before was: 0, 1, or more.)
        let mut before = 1;
        loop {
            let is_sure = number > 1 && before == 0;
            if is_sure || bits.read(probs[0]) {
                let size = large(bits, &probs);
                let is_less = bits.flag();
                own.put(order, number, if is_less { size.wrapping_neg() } else { size }, step);
                before = if size > 1 { 2 } else { 1 };
                number = number.wrapping_add(1);
            } else {
                before = 0;
                if number == 0 {
                    number = 1;
                } else if bits.read(probs[1]) {
                    let late = usize::from(number > 5).wrapping_mul(14);
                    number =
                        number.wrapping_add(run(bits, &self.set.some(RUNS_AT.wrapping_add(late))));
                } else {
                    break;
                }
            }
            if number > 63 {
                break;
            }
            probs = self.set.some(others(plane, before, at(&BANDS, number).into()));
        }
        own.count = number;
        own
    }
}

/// A number that is not 0 (figure 15).
#[inline]
fn large(bits: &mut Bools<'_>, probs: &[u8; 11]) -> i32 {
    if !bits.read(probs[2]) {
        return 1;
    }
    if !bits.read(probs[3]) {
        return if !bits.read(probs[4]) {
            2
        } else if bits.read(probs[5]) {
            4
        } else {
            3
        };
    }
    let kind = if !bits.read(probs[6]) {
        usize::from(bits.read(probs[7]))
    } else if !bits.read(probs[8]) {
        usize::from(bits.read(probs[9])).wrapping_add(2)
    } else {
        usize::from(bits.read(probs[10])).wrapping_add(4)
    };
    let (least, likely) = LARGE.get(kind).copied().unwrap_or((5, &[]));
    let more =
        likely.iter().fold(0i32, |own, prob| own.wrapping_shl(1) | i32::from(bits.read(*prob)));
    least.wrapping_add(more)
}

/// How many zeros there are, with the one that said so (figure 16).
fn run(bits: &mut Bools<'_>, probs: &[u8; 14]) -> usize {
    let more = |bits: &mut Bools<'_>, least: usize, prob: u8| {
        least.wrapping_add(usize::from(bits.read(prob)))
    };
    if !bits.read(probs[0]) {
        if bits.read(probs[1]) { more(bits, 3, probs[3]) } else { more(bits, 1, probs[2]) }
    } else if !bits.read(probs[4]) {
        if bits.read(probs[5]) { more(bits, 7, probs[7]) } else { more(bits, 5, probs[6]) }
    } else {
        // (The lowest bit first.)
        let [_, _, _, _, _, _, _, _, last @ ..] = probs;
        let mut all = 9usize;
        for (prob, bit) in last.iter().zip(0u32..6) {
            all = all.wrapping_add(usize::from(bits.read(*prob)).wrapping_shl(bit));
        }
        all
    }
}

/// A code of whole bits: where each choice leads, to another one or, from 32 on, to what is meant.
#[derive(Clone, Copy, Default)]
struct Code {
    choices: [[u8; 2]; 12],
    first: u8,
}

/// So much more has what is meant than where a choice leads.
const MEANT: u8 = 32;

/// The choices on the way to a number (figure 15): the first of the two, and the second. 0 is a zero, 1 to 4 are those numbers, 5 to 10 the kinds of larger ones,
/// and 11 the end of a block.
static NUMBER_WAYS: [[u8; 2]; 11] = [
    [1, 2],
    [MEANT + 11, MEANT],
    [MEANT + 1, 3],
    [4, 6],
    [MEANT + 2, 5],
    [MEANT + 3, MEANT + 4],
    [7, 8],
    [MEANT + 5, MEANT + 6],
    [9, 10],
    [MEANT + 7, MEANT + 8],
    [MEANT + 9, MEANT + 10],
];

/// Those on the way to a run of zeros (figure 16), each one less than it is; 8 for all longer ones.
static RUN_WAYS: [[u8; 2]; 8] = [
    [1, 4],
    [2, 3],
    [MEANT, MEANT + 1],
    [MEANT + 2, MEANT + 3],
    [5, MEANT + 8],
    [6, 7],
    [MEANT + 4, MEANT + 5],
    [MEANT + 6, MEANT + 7],
];

impl Code {
    /// Of the probabilities of such choices (13.1 and 7.2.1): what is meant more often has a shorter code.
    fn new(ways: &[[u8; 2]], probs: &[u8]) -> Self {
        // How often each choice is come to, and what is meant.
        let mut often = [0u32; 11];
        often[0] = 256;
        let mut meant = [(0u32, 0u8); 12];
        for ((way, prob), number) in ways.iter().zip(probs).zip(0usize..11) {
            let all = at(&often, number);
            for (to, prob) in way.iter().zip([*prob, 255u8.wrapping_sub(*prob)]) {
                let part = all.wrapping_mul(prob.into()).wrapping_shr(8).max(1);
                if let Some(own) = to.checked_sub(MEANT) {
                    if let Some(own) = meant.get_mut(usize::from(own)) {
                        *own = (part, *to);
                    }
                } else if let Some(own) = often.get_mut(usize::from(*to)) {
                    *own = part;
                }
            }
        }
        // The least often first; of those that are as often, the one with the highest number.
        let count = ways.len().wrapping_add(1);
        let mut list = [(0u32, 0u8); 12];
        for (own, all) in meant.get(..count).unwrap_or_default().iter().rev().zip(0usize..12) {
            let sorted = list.get(..all).unwrap_or_default();
            list = put(sorted, *own, |other| other <= own.0);
        }
        // The two that are least often become one, until there is but one.
        let mut own = Self::default();
        for (made, to) in (0u8..12).zip(own.choices.iter_mut().take(ways.len())) {
            let left = count.saturating_sub(made.into());
            let Some([one, two, rest @ ..]) = list.get(..left) else { break };
            *to = [one.1, two.1];
            let sum = one.0.wrapping_add(two.0);
            // (It comes before those that are as often.)
            list = put(rest, (sum, made), |other| other < sum);
        }
        own.first = list[0].1;
        own
    }

    #[inline]
    fn read(&self, bits: &mut Plain<'_>) -> u8 {
        let mut own = self.first;
        for _ in 0..self.choices.len() {
            let choice = at(&self.choices, own.into());
            own = if bits.number(1) > 0 { choice[1] } else { choice[0] };
            if let Some(own) = own.checked_sub(MEANT) {
                return own;
            }
        }
        0
    }
}

/// Puts one into a list, after those of which `is_before` says so of how often they are.
fn put(list: &[(u32, u8)], own: (u32, u8), is_before: impl Fn(u32) -> bool) -> [(u32, u8); 12] {
    let mut all = [(0, 0); 12];
    let mut to = all.iter_mut();
    let mut own = Some(own);
    for other in list {
        if !is_before(other.0)
            && let Some(own) = own.take()
            && let Some(to) = to.next()
        {
            *to = own;
        }
        if let Some(to) = to.next() {
            *to = *other;
        }
    }
    if let (Some(own), Some(to)) = (own, to.next()) {
        *to = own;
    }
    all
}

/// All codes of a frame.
pub(crate) struct Codes<'a> {
    pub(crate) bits: Plain<'a>,
    /// For first numbers, by the plane.
    first: [Code; 2],
    /// For runs of zeros, by where they begin.
    runs: [Code; 2],
    /// For all others: by the plane, what the number before was, and the band.
    others: [[[Code; 4]; 3]; 2],
    /// In how many more blocks of each plane the first number is 0; and in how many all others are.
    left: [[usize; 2]; 2],
}

impl<'a> Codes<'a> {
    pub(crate) fn new(set: &Set, data: &'a [u8]) -> Self {
        let mut own = Self {
            bits: Plain::new(data),
            first: [Code::default(); 2],
            runs: [Code::default(); 2],
            others: [[[Code::default(); 4]; 3]; 2],
            left: [[0; 2]; 2],
        };
        let number = |place: usize| Code::new(&NUMBER_WAYS, &set.some::<11>(place));
        let pairs = own.first.iter_mut().zip(&mut own.runs).zip(&mut own.others);
        for (((first, run), all), plane) in pairs.zip(0usize..2) {
            *first = number(FIRST_AT.wrapping_add(plane.wrapping_mul(11)));
            let place = RUNS_AT.wrapping_add(plane.wrapping_mul(14));
            *run = Code::new(&RUN_WAYS, &set.some::<8>(place));
            for (bands, before) in all.iter_mut().zip(0usize..3) {
                for (own, band) in bands.iter_mut().zip(0usize..4) {
                    *own = number(others(plane, before, band));
                }
            }
        }
        own
    }

    /// In how many blocks the same is so (figure 17).
    fn blocks(&mut self) -> usize {
        let own = match self.bits.number(2) {
            2 => self.bits.number(2).wrapping_add(2),
            3 if self.bits.number(1) > 0 => self.bits.number(6).wrapping_add(10),
            3 => self.bits.number(2).wrapping_add(6),
            own => own,
        };
        crate::size(own)
    }

    /// Reads a block.
    pub(crate) fn read(&mut self, plane: usize, order: &[u8; 64], step: i16) -> Numbers {
        let mut own = Numbers::NEW;
        let mut code = at(&self.first, plane);
        let mut number = 0usize;
        loop {
            let mut before = 0;
            let left = self.left.get_mut(number).and_then(|own| own.get_mut(plane));
            if let Some(left) = left.filter(|own| **own > 0) {
                *left = left.wrapping_sub(1);
                if number > 0 {
                    break;
                }
                number = 1;
            } else {
                match code.read(&mut self.bits) {
                    0 if number == 0 => {
                        let more = self.blocks();
                        if let Some(own) = self.left[0].get_mut(plane) {
                            *own = more;
                        }
                        number = 1;
                    }
                    0 => {
                        let run = at(&self.runs, usize::from(number > 5)).read(&mut self.bits);
                        let more = if run > 7 { self.bits.number(6) } else { 0 };
                        number = number.wrapping_add(usize::from(run)).wrapping_add(1);
                        number = number.wrapping_add(crate::size(more));
                    }
                    11 => {
                        if number == 1 {
                            let more = self.blocks();
                            if let Some(own) = self.left[1].get_mut(plane) {
                                *own = more;
                            }
                        }
                        break;
                    }
                    kind => {
                        let size = if let Some(large) = kind.checked_sub(5) {
                            let (least, more) = at(&LARGE, large.into());
                            let bits = u32::try_from(more.len()).unwrap_or(0);
                            let more = self.bits.number(bits);
                            least.wrapping_add(i32::try_from(more).unwrap_or(0))
                        } else {
                            kind.into()
                        };
                        let is_less = self.bits.number(1) > 0;
                        let told = if is_less { size.wrapping_neg() } else { size };
                        own.put(order, number, told, step);
                        before = if size > 1 { 2 } else { 1 };
                        number = number.wrapping_add(1);
                    }
                }
            }
            if number > 63 {
                break;
            }
            let band = usize::from(at(&BANDS, number)).min(3);
            code = at(&at(&at(&self.others, plane), before), band);
        }
        own.count = number;
        own
    }
}
