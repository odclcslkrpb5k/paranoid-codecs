//! What is read of macroblocks, by its likelihood (CABAC, §9.3).

use crate::Error;
use crate::codes::{Codes, Pair, Patterns, Square, Which};
use crate::header::Kind;
use crate::split;
use crate::tables::{AFTER, LAST, LESS, STATES, THERE};

/// A range has so many bits.
const RANGE_BITS: u32 = 9;

/// Where the states of each value begin (Table 9-34): `mb_type` of a macroblock made of its own picture, in slices of nothing else;
/// after a prefix in others.
const MADE: usize = 3;
const MADE_AFTER_ONE: usize = 17;
const MADE_AFTER_TWO: usize = 32;
/// `mb_skip_flag` and `mb_type` where they are made of others.
const SKIP_ONE: usize = 11;
const MADE_ONE: usize = 14;
const SKIP_TWO: usize = 24;
const MADE_TWO: usize = 27;
/// `sub_mb_type`.
const PART_ONE: usize = 21;
const PART_TWO: usize = 36;
/// `mvd_l0` and `mvd_l1`: across, and down.
const VECTOR: [usize; 2] = [40, 47];
/// `ref_idx_l0` and `ref_idx_l1`.
const CHOICE: usize = 54;
/// `mb_qp_delta`.
const STEP: usize = 60;
/// `intra_chroma_pred_mode`.
const COLOUR_MODE: usize = 64;
/// `prev_intra4x4_pred_mode_flag` and `rem_intra4x4_pred_mode`, and the same of 8 by 8.
const SAME_MODE: usize = 68;
const MODE: usize = 69;
/// `mb_field_decoding_flag`.
const FIELD: usize = 70;
/// `coded_block_pattern`, of brightness and of colour.
const PATTERN: usize = 73;
const COLOUR_PATTERN: usize = 77;
/// `transform_size_8x8_flag`.
const IS_LARGE: usize = 399;

/// Where the states of a square of coefficients begin (Tables 9-34 and 9-40): whether it has any; whether there is one at a place, and
/// whether that is the last, for frames and for fields; and how large they are.
#[derive(Clone, Copy)]
struct Places {
    any: usize,
    there: [usize; 2],
    last: [usize; 2],
    size: usize,
}

const fn places(any: usize, there: [usize; 2], last: [usize; 2], size: usize) -> Places {
    Places { any, there, last, size }
}

/// By plane, in the order of [`Which`]. (Colours that are stored like brightness have only the first three and the last.)
const PLACES: [[Places; 6]; 3] = [
    [
        places(85, [105, 277], [166, 338], 227),
        places(89, [120, 292], [181, 353], 237),
        places(93, [134, 306], [195, 367], 247),
        places(97, [149, 321], [210, 382], 257),
        places(101, [152, 324], [213, 385], 266),
        places(1012, [402, 436], [417, 451], 426),
    ],
    [
        places(460, [484, 776], [572, 864], 952),
        places(464, [499, 791], [587, 879], 962),
        places(468, [513, 805], [601, 893], 972),
        places(97, [149, 321], [210, 382], 257),
        places(101, [152, 324], [213, 385], 266),
        places(1016, [660, 675], [690, 699], 708),
    ],
    [
        places(472, [528, 820], [616, 908], 982),
        places(476, [543, 835], [631, 923], 992),
        places(480, [557, 849], [645, 937], 1002),
        places(97, [149, 321], [210, 382], 257),
        places(101, [152, 324], [213, 385], 266),
        places(1020, [718, 733], [748, 757], 766),
    ],
];

/// What a state comes to, by its likelihood and the likelier value: how much of a range the less likely value has, by the size of the
/// range, and the states that come after the likelier value and after the other. All in one place, as it is read for each value.
const STEPS: [[u8; 8]; 128] = steps();

#[expect(clippy::indexing_slicing, clippy::arithmetic_side_effects, reason = "at compile time")]
const fn steps() -> [[u8; 8]; 128] {
    let mut all = [[0; 8]; 128];
    let mut at = 0;
    while at < 128 {
        let (own, likelier) = (at / 2, at % 2);
        let mut part = 0;
        while part < 4 {
            all[at][part] = LESS[own][part];
            part += 1;
        }
        // (`at` is less than 128.)
        let state = at.to_le_bytes()[0];
        all[at][4] = if own < 62 { state + 2 } else { state };
        let other = if own == 0 { 1 - likelier } else { likelier };
        all[at][5] = AFTER[own] * 2 + other.to_le_bytes()[0];
        at += 1;
    }
    all
}

/// The numbers that values are read from. (Apart from the states, so that a loop can have them to itself: then they stay in registers.)
#[derive(Clone, Copy, Debug)]
struct Numbers<'a> {
    data: &'a [u8],
    /// How many bytes were taken.
    at: usize,
    /// `codIOffset`, with [`Self::have`] bits more below it.
    value: u64,
    have: u32,
    range: u32,
}

impl<'a> Numbers<'a> {
    /// Begins at a byte (§9.3.1.2).
    fn new(data: &'a [u8], at: usize) -> Self {
        let mut own = Self { data, at, value: 0, have: 0, range: 510 };
        for _ in 0..4 {
            own.byte();
        }
        own.have = own.have.wrapping_sub(RANGE_BITS);
        // (No film begins with a value of the last two there are, §9.3.1.2: this one is as if it was cut off.)
        if own.value.wrapping_shr(own.have) >= 510 {
            own.at = data.len().saturating_add(16);
        }
        own
    }

    fn byte(&mut self) {
        // (After the last there are zeros.)
        let byte = self.data.get(self.at).copied().unwrap_or(0);
        self.at = self.at.saturating_add(1);
        self.value = self.value.wrapping_shl(8) | u64::from(byte);
        self.have = self.have.wrapping_add(8);
    }

    /// There are bits for some values more: for each at most 8.
    #[expect(
        clippy::inline_always,
        reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
    )]
    #[inline(always)]
    fn fill(&mut self) {
        if self.have < 24 {
            *self = self.filled();
        }
    }

    #[inline(never)]
    fn filled(mut self) -> Self {
        if let Some(&next) = self.data.get(self.at..).and_then(|rest| rest.first_chunk::<4>()) {
            self.value = self.value.wrapping_shl(32) | u64::from(u32::from_be_bytes(next));
            self.at = self.at.wrapping_add(4);
            self.have = self.have.wrapping_add(32);
            return self;
        }
        while self.have < 24 {
            self.byte();
        }
        self
    }

    /// The byte after the last bit that was used.
    fn next_byte(&self) -> usize {
        let have = usize::try_from(self.have / 8).unwrap_or(0);
        self.at.saturating_sub(have)
    }

    /// The next value, by a state (§9.3.3.2.1). Without a branch by what it is, as that can't be foretold.
    #[expect(
        clippy::inline_always,
        reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
    )]
    #[inline(always)]
    #[expect(clippy::indexing_slicing, reason = "of 128 rows by 7 bits, and of 8 by 3")]
    fn yes(&mut self, slot: &mut u8) -> bool {
        let state = *slot & 127;
        let row = &STEPS[usize::from(state)];
        let [part, ..] = self.range.wrapping_shr(6).to_le_bytes();
        let less = u32::from(row[usize::from(part & 3)]);
        let more = self.range.wrapping_sub(less);
        let bound = u64::from(more).wrapping_shl(self.have);
        let is_less = self.value >= bound;
        self.value = self.value.wrapping_sub(bound & u64::from(is_less).wrapping_neg());
        let range = more ^ ((more ^ less) & u32::from(is_less).wrapping_neg());
        *slot = row[4 | usize::from(is_less)];
        self.grow(range);
        (state & 1 == 1) ^ is_less
    }

    /// §9.3.3.2.2.
    #[expect(
        clippy::inline_always,
        reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
    )]
    #[inline(always)]
    fn grow(&mut self, range: u32) {
        let bits = range.leading_zeros().wrapping_sub(32u32.wrapping_sub(RANGE_BITS));
        self.range = range.wrapping_shl(bits);
        self.have = self.have.wrapping_sub(bits);
        self.fill();
    }

    /// A value that is as likely as not (§9.3.3.2.3).
    #[expect(
        clippy::inline_always,
        reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
    )]
    #[inline(always)]
    fn bit(&mut self) -> bool {
        self.have = self.have.wrapping_sub(1);
        let bound = u64::from(self.range).wrapping_shl(self.have);
        let yes = self.value >= bound;
        self.value = self.value.wrapping_sub(bound & u64::from(yes).wrapping_neg());
        self.fill();
        yes
    }

    /// A number whose length is told first, by zeros less than `most` (§9.3.2.3, from the suffix on).
    fn more(&mut self, mut long: u32, most: u32) -> i32 {
        let mut own = 0i32;
        while long < most && self.bit() {
            own = own.wrapping_add(1i32.wrapping_shl(long));
            long = long.wrapping_add(1);
        }
        for at in (0..long).rev() {
            if self.bit() {
                own = own.wrapping_add(1i32.wrapping_shl(at));
            }
        }
        own
    }

    /// How large a coefficient is, but for its sign: `first` and `rest` are the states of whether it is more than 1, and of all others.
    #[expect(
        clippy::inline_always,
        reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
    )]
    #[inline(always)]
    fn size(&mut self, states: &mut States, first: usize, rest: usize) -> i32 {
        if !self.yes(slot(states, first)) {
            return 1;
        }
        let state = slot(states, rest);
        let mut own = 2i32;
        while own < 15 && self.yes(state) {
            own = own.wrapping_add(1);
        }
        if own == 15 {
            // (No level has more than 22 bits.)
            own = own.wrapping_add(self.more(0, 22));
        }
        own
    }
}

type States = [u8; STATES];

/// A state. (There are 1024, so that a number of ten bits always is one of them.)
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
#[expect(clippy::indexing_slicing, reason = "one of as many as there are")]
fn slot(states: &mut States, which: usize) -> &mut u8 {
    &mut states[which % STATES]
}

/// Where coefficients are.
struct Found {
    places: [u8; 64],
    count: usize,
}

/// Reads at which places of a square there are coefficients (§9.3.3.1.3); `spots` are the states of whether there is one at a place, and of
/// whether it is the last, for all places but the last.
#[expect(
    clippy::inline_always,
    reason = "part of a loop over samples or values, that is only as fast as it is if this is in it"
)]
#[inline(always)]
fn found(
    numbers: &mut Numbers<'_>,
    states: &mut States,
    spots: impl Iterator<Item = (usize, usize)>,
    places: &[u8],
) -> Found {
    let mut own = Found { places: [0; 64], count: 0 };
    for ((there, last), place) in spots.zip(places) {
        // (Written in any case, and kept if there is one: without a branch.)
        if let Some(to) = own.places.get_mut(own.count) {
            *to = *place;
        }
        if numbers.yes(slot(states, there)) {
            own.count = own.count.wrapping_add(1);
            if numbers.yes(slot(states, last)) {
                return own;
            }
        }
    }
    if let (Some(to), Some(last)) = (own.places.get_mut(own.count), places.last()) {
        *to = *last;
        own.count = own.count.wrapping_add(1);
    }
    own
}

/// How far a slice is read by [`Cabac`], to go on from there: see [`Numbers`].
pub(crate) struct Kept {
    at: usize,
    value: u64,
    have: u32,
    range: u32,
    states: States,
}

/// Reads values by their likelihood.
pub(crate) struct Cabac<'a> {
    numbers: Numbers<'a>,
    states: States,
}

impl<'a> Cabac<'a> {
    /// Reads this from its first byte on.
    pub(crate) fn new(data: &'a [u8], states: &States) -> Self {
        Self { numbers: Numbers::new(data, 0), states: *states }
    }

    /// Goes on in the same data.
    pub(crate) fn again(data: &'a [u8], own: &Kept) -> Self {
        let Kept { at, value, have, range, states } = *own;
        Self { numbers: Numbers { data, at, value, have, range }, states }
    }

    /// All but the data.
    pub(crate) fn kept(self) -> Kept {
        let Self { numbers: Numbers { at, value, have, range, .. }, states } = self;
        Kept { at, value, have, range, states }
    }

    #[inline]
    fn yes(&mut self, which: usize) -> bool {
        self.numbers.yes(slot(&mut self.states, which))
    }

    #[inline]
    fn bit(&mut self) -> bool {
        self.numbers.bit()
    }

    /// Whether something ends here (§9.3.3.2.4).
    fn stops(&mut self) -> bool {
        let own = &mut self.numbers;
        own.range = own.range.wrapping_sub(2);
        if own.value >= u64::from(own.range).wrapping_shl(own.have) {
            return true;
        }
        own.grow(own.range);
        false
    }

    /// `mb_type` of one made of its own picture, after its first value; `at` is where the states of the others begin, and `apart`
    /// says whether they are those of slices of nothing else, of which there are more.
    fn own(&mut self, at: usize, apart: usize) -> u32 {
        if self.stops() {
            return 25;
        }
        let state = |by: usize| at.wrapping_add(by);
        let mut own = 1u32;
        if self.yes(state(0)) {
            own = 13;
        }
        if self.yes(state(1)) {
            let is_all = self.yes(state(1usize.wrapping_add(apart)));
            own = own.wrapping_add(if is_all { 8 } else { 4 });
        }
        let after = 2usize.wrapping_add(apart);
        if self.yes(state(after)) {
            own = own.wrapping_add(2);
        }
        if self.yes(state(after.wrapping_add(apart))) {
            own = own.wrapping_add(1);
        }
        own
    }

    /// The same with its first value, after a prefix.
    fn own_after(&mut self, at: usize) -> u32 {
        if self.yes(at) { self.own(at.wrapping_add(1), 0) } else { 0 }
    }

    /// Digits of a number, the highest first, each by the same state.
    fn digits(&mut self, count: u32, state: usize) -> u32 {
        (0..count).fold(0u32, |v, _| v.wrapping_mul(2) | u32::from(self.yes(state)))
    }

    /// How far one part of a vector is from what was expected (§9.3.2.3: `UEG3` with 9 values by their likelihood).
    #[inline]
    fn far(&mut self, at: usize, sum: u16) -> i32 {
        let first = match sum {
            0..=2 => 0,
            3..=32 => 1,
            _ => 2,
        };
        if !self.yes(at.wrapping_add(first)) {
            return 0;
        }
        let mut own = 1i32;
        let mut state = 3usize;
        while own < 9 && self.yes(at.wrapping_add(state)) {
            own = own.wrapping_add(1);
            state = state.wrapping_add(1).min(6);
        }
        if own == 9 {
            own = own.wrapping_add(self.numbers.more(3, 20));
        }
        if self.bit() { own.wrapping_neg() } else { own }
    }
}

/// `sub_mb_type` in slices whose macroblocks can be made of two others (Table 9-38).
fn part_of_two(cabac: &mut Cabac<'_>) -> u32 {
    let at = |by: usize| PART_TWO.wrapping_add(by);
    if !cabac.yes(at(0)) {
        return 0;
    }
    if !cabac.yes(at(1)) {
        return cabac.digits(1, at(3)).wrapping_add(1);
    }
    if !cabac.yes(at(2)) {
        return cabac.digits(2, at(3)).wrapping_add(3);
    }
    if cabac.yes(at(3)) {
        return cabac.digits(1, at(3)).wrapping_add(11);
    }
    cabac.digits(2, at(3)).wrapping_add(7)
}

/// `mb_type` in such slices (Table 9-37).
fn made_of_two(cabac: &mut Cabac<'_>, count: u8) -> u32 {
    let at = |by: usize| MADE_TWO.wrapping_add(by);
    if !cabac.yes(at(count.into())) {
        return 0;
    }
    if !cabac.yes(at(3)) {
        return cabac.digits(1, at(5)).wrapping_add(1);
    }
    let first = u32::from(cabac.yes(at(4)));
    let own = first.wrapping_mul(8) | cabac.digits(3, at(5));
    match own {
        0..=7 => own.wrapping_add(3),
        13 => cabac.own_after(MADE_AFTER_TWO).wrapping_add(23),
        14 => 11,
        15 => 22,
        // (Four digits and one more.)
        _ => own.wrapping_mul(2).wrapping_add(cabac.digits(1, at(5))).wrapping_sub(4),
    }
}

impl Codes for Cabac<'_> {
    const IS_ARITHMETIC: bool = true;

    fn skip(&mut self, kind: Kind, count: u8) -> bool {
        let at = if kind == Kind::Two { SKIP_TWO } else { SKIP_ONE };
        self.yes(at.wrapping_add(count.into()))
    }

    fn is_field(&mut self, count: u8) -> bool {
        self.yes(FIELD.wrapping_add(count.into()))
    }

    fn is_field_ahead(&self) -> Option<bool> {
        None
    }

    fn ends(&mut self) -> bool {
        self.stops()
    }

    fn made(&mut self, kind: Kind, count: u8) -> u32 {
        match kind {
            Kind::Own | Kind::SwitchOwn => {
                if self.yes(MADE.wrapping_add(count.into())) {
                    self.own(MADE.wrapping_add(3), 1)
                } else {
                    0
                }
            }
            Kind::One | Kind::SwitchOne => {
                if self.yes(MADE_ONE) {
                    return self.own_after(MADE_AFTER_ONE).wrapping_add(5);
                }
                if self.yes(MADE_ONE.wrapping_add(1)) {
                    // (Two lie side by side, or above each other.)
                    if self.yes(MADE_ONE.wrapping_add(3)) { 1 } else { 2 }
                } else if self.yes(MADE_ONE.wrapping_add(2)) {
                    3
                } else {
                    0
                }
            }
            Kind::Two => made_of_two(self, count),
        }
    }

    fn part(&mut self, kind: Kind) -> u32 {
        if kind == Kind::Two {
            return part_of_two(self);
        }
        if self.yes(PART_ONE) {
            0
        } else if !self.yes(PART_ONE.wrapping_add(1)) {
            1
        } else if self.yes(PART_ONE.wrapping_add(2)) {
            2
        } else {
            3
        }
    }

    fn is_large(&mut self, count: u8) -> bool {
        self.yes(IS_LARGE.wrapping_add(count.into()))
    }

    fn mode(&mut self) -> Option<u8> {
        if self.yes(SAME_MODE) {
            return None;
        }
        // (The lowest digit first.)
        Some((0..3u32).fold(0, |v, at| v | u8::from(self.yes(MODE)).wrapping_shl(at)))
    }

    fn colour_mode(&mut self, count: u8) -> u32 {
        if !self.yes(COLOUR_MODE.wrapping_add(count.into())) {
            return 0;
        }
        if !self.yes(COLOUR_MODE.wrapping_add(3)) {
            return 1;
        }
        if self.yes(COLOUR_MODE.wrapping_add(3)) { 3 } else { 2 }
    }

    fn pattern(&mut self, _: bool, has_colour: bool, next: Patterns) -> Result<u8, Error> {
        // (Each by those to the left and above that have none.)
        let state = |left: bool, above: bool| {
            PATTERN.wrapping_add(left.into()).wrapping_add(usize::from(above).wrapping_mul(2))
        };
        let first = self.yes(state(next.left[0], next.above[0]));
        let second = self.yes(state(!first, next.above[1]));
        let third = self.yes(state(next.left[1], !first));
        let fourth = self.yes(state(!third, !second));
        let all = [first, second, third, fourth];
        let mut own = all.iter().rev().fold(0u8, |v, own| v.wrapping_mul(2) | u8::from(*own));
        if has_colour {
            let [any, more] = next.colour.map(usize::from);
            if self.yes(COLOUR_PATTERN.wrapping_add(any)) {
                let is_all = self.yes(COLOUR_PATTERN.wrapping_add(4).wrapping_add(more));
                own |= if is_all { 32 } else { 16 };
            }
        }
        Ok(own)
    }

    fn step(&mut self, is_other: bool) -> i32 {
        if !self.yes(STEP.wrapping_add(is_other.into())) {
            return 0;
        }
        let mut own = 1i32;
        let mut state = 2usize;
        // (A change is 26 at the most, with 8 bits a sample; and 36 more with 14.)
        while own < 128 && self.yes(STEP.wrapping_add(state)) {
            own = own.wrapping_add(1);
            state = 3;
        }
        let size = own.wrapping_add(1).wrapping_shr(1);
        if own & 1 == 1 { size } else { size.wrapping_neg() }
    }

    fn choice(&mut self, count: u8, _: u8) -> u32 {
        let mut own = 0u32;
        let mut state = usize::from(count);
        while own < 32 && self.yes(CHOICE.wrapping_add(state)) {
            own = own.wrapping_add(1);
            state = state.wrapping_shr(2).wrapping_add(4);
        }
        own
    }

    fn vector(&mut self, sum: Pair<u16>) -> [i32; 2] {
        [self.far(VECTOR[0], sum[0]), self.far(VECTOR[1], sum[1])]
    }

    fn square(&mut self, own: Square<'_>, out: &mut Vec<i32>) -> Result<u8, Error> {
        let which = match own.which {
            Which::Slowest => 0,
            Which::Others => 1,
            Which::All => 2,
            Which::ColourSlowest => 3,
            Which::ColourOthers => 4,
            Which::Large => 5,
        };
        let wrong = Error::Corrupt("a square of coefficients");
        let places = PLACES.get(own.plane).and_then(|all| all.get(which)).ok_or(wrong)?;
        let [left, above] = own.next.map(|own_| own_.map_or(own.is_own, |own| own > 0));
        let state = usize::from(left).wrapping_add(usize::from(above).wrapping_mul(2));
        if own.has_flag && !self.yes(places.any.wrapping_add(state)) {
            return Ok(0);
        }
        let by_field = usize::from(own.is_field);
        let there = places.there.get(by_field).copied().unwrap_or(0);
        let last = places.last.get(by_field).copied().unwrap_or(0);
        // (To themselves while this square is read, and then put back.)
        let (mut numbers, states) = (self.numbers, &mut self.states);
        let end = own.places.len().wrapping_sub(1);
        let state = |at: usize| (there.wrapping_add(at), last.wrapping_add(at));
        // From the first on: which are then read from the last down.
        let found = match own.which {
            Which::Large => {
                let large = THERE.get(by_field).unwrap_or(&THERE[0]);
                let spots = large.iter().zip(&LAST).take(end).map(|(is_there, is_last)| {
                    (state((*is_there).into()).0, state((*is_last).into()).1)
                });
                found(&mut numbers, states, spots, own.places)
            }
            Which::ColourSlowest => {
                // (There are 4 or 8, which share three states.)
                let share = own.places.len().wrapping_shr(2).max(1);
                let spots = (0..end).map(|at| state(split(at, share).1.min(2)));
                found(&mut numbers, states, spots, own.places)
            }
            Which::Slowest | Which::Others | Which::All | Which::ColourOthers => {
                found(&mut numbers, states, (0..end).map(state), own.places)
            }
        };
        let most = if own.which == Which::ColourSlowest { 3 } else { 4 };
        let (mut ones, mut more) = (0usize, 0usize);
        for place in found.places.get(..found.count).unwrap_or_default().iter().rev() {
            let first = if more > 0 { 0 } else { ones.wrapping_add(1).min(4) };
            let rest = more.min(most).wrapping_add(5);
            let at = places.size;
            let size = numbers.size(states, at.wrapping_add(first), at.wrapping_add(rest));
            if size > 1 {
                more = more.wrapping_add(1);
            } else {
                ones = ones.wrapping_add(1);
            }
            // (Without a branch: a sign can't be foretold.)
            let sign = i32::from(numbers.bit()).wrapping_neg();
            let level = (size ^ sign).wrapping_sub(sign);
            out.push(level.wrapping_shl(8) | i32::from(*place));
        }
        self.numbers = numbers;
        Ok(u8::try_from(found.count).unwrap_or(64))
    }

    fn raw(&mut self, count: usize, bits: u32, out: &mut Vec<i32>) -> Result<(), Error> {
        let rest = self.numbers.data.get(self.numbers.at..).unwrap_or_default();
        let mut own = crate::bits::Bits::new(rest);
        for _ in 0..count {
            out.push(own.number(bits).cast_signed());
        }
        let bytes = count.saturating_mul(usize::try_from(bits).unwrap_or(0)).div_ceil(8);
        self.numbers.at = self.numbers.at.saturating_add(bytes);
        Ok(())
    }

    fn align(&mut self) {
        // (The last bit that was taken is the last that was written, where something ends.)
        self.numbers.at = self.numbers.next_byte();
    }

    fn go_on(&mut self) {
        self.numbers = Numbers::new(self.numbers.data, self.numbers.at);
    }

    fn is_over(&self) -> bool {
        self.numbers.next_byte() > self.numbers.data.len()
    }

    #[cfg(test)]
    fn taken(&self) -> (usize, u32, u32) {
        let own = &self.numbers;
        let now = u32::try_from(own.value >> own.have).unwrap_or(u32::MAX);
        let bits = own.at.saturating_mul(8).saturating_sub(usize::try_from(own.have).unwrap_or(0));
        (bits, now, own.range)
    }
}
