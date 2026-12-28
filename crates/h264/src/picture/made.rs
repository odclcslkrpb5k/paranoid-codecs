//! Films out of nothing, for the tests. Any bits are some macroblocks: so they are drawn by lot, and where the reader comes to what is not
//! allowed, they are drawn again from there. What is read of them is not known from elsewhere: another decoder has to say whether it
//! is right (`crate::tests`).
#![expect(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_sign_loss,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    clippy::wildcard_enum_match_arm,
    clippy::unwrap_in_result,
    reason = "a test: small numbers, a film told in the order of its bits, and a failure is a test failure"
)]

use super::{Beside, Cut, Head, layout, others, setting};
use crate::Error;
use crate::bits::Bits;
use crate::cabac::Cabac;
use crate::codes::{Codes, Pair, Patterns, Plain, Square};
use crate::frame::Shape;
use crate::grid::{Block, Made, Motion, NOBODY};
use crate::header::{Kind, Lines, Slice};
use crate::order::{Buffer, Placed};
use crate::sets::{Parameters, Sequence};
use crate::slice::{ORDER, Place, Read, Setting, read};
use crate::tables::states;
use std::cell::RefCell;

/// Numbers drawn by lot, always the same for a seed.
pub(crate) struct Lot(u64);

impl Lot {
    pub(crate) fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub(crate) fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 32) % (end.max(1) as u64)) as usize
    }

    pub(crate) fn once_in(&mut self, times: usize) -> bool {
        self.below(times) == 0
    }

    fn within(&mut self, from: i32, to: i32) -> i32 {
        from + self.below((to - from + 1) as usize) as i32
    }
}

/// What a film is to be like. What is not said is drawn by lot.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub(crate) seed: u64,
    /// The frames as they are stored: K for one that all begins with, I, P, B, and b for a B that others are made of.
    pub(crate) kinds: &'static str,
    /// In macroblocks.
    pub(crate) size: (u32, u32),
    pub(crate) chroma: u32,
    pub(crate) depth: u32,
    pub(crate) is_arithmetic: bool,
    /// Frames can be of two fields.
    pub(crate) has_fields: bool,
    /// Tools of the later profiles: transforms of 8 by 8, and weights.
    pub(crate) is_high: bool,
    pub(crate) is_lossless: bool,
}

impl Default for Asked {
    fn default() -> Self {
        Self {
            seed: 1,
            kinds: "KPBbPBIBP",
            size: (6, 4),
            chroma: 1,
            depth: 8,
            is_arithmetic: true,
            has_fields: false,
            is_high: true,
            is_lossless: false,
        }
    }
}

/// When each frame is shown: those that are made of two come before the last one that is not.
pub(crate) fn turns(kinds: &str) -> Vec<usize> {
    let kinds: Vec<char> = kinds.chars().collect();
    let is_between = |own: char| own.eq_ignore_ascii_case(&'B');
    let mut all = Vec::new();
    for (at, own) in kinds.iter().enumerate() {
        if is_between(*own) {
            all.push(at - 1);
        } else {
            all.push(at + kinds[at + 1..].iter().take_while(|own| is_between(**own)).count());
        }
    }
    all
}

/// Bits, written.
#[derive(Clone, Debug, Default)]
struct Out {
    data: Vec<u8>,
    bits: usize,
}

impl Out {
    fn put(&mut self, value: u32, bits: u32) {
        for at in (0..bits).rev() {
            if self.bits.is_multiple_of(8) {
                self.data.push(0);
            }
            *self.data.last_mut().unwrap() |= ((value >> at & 1) as u8) << (7 - self.bits % 8);
            self.bits += 1;
        }
    }

    fn flag(&mut self, own: bool) {
        self.put(own.into(), 1);
    }

    fn long(&mut self, own: u32) {
        let bits = (own + 1).ilog2();
        self.put(0, bits);
        self.put(own + 1, bits + 1);
    }

    fn signed(&mut self, own: i32) {
        self.long(if own > 0 { 2 * own as u32 - 1 } else { 2 * own.unsigned_abs() });
    }

    /// The last bit, and zeros up to a whole byte.
    fn end(&mut self) {
        self.put(1, 1);
    }

    /// Lists of weights: some as they usually are, some as the one before.
    fn weights(&mut self, lot: &mut Lot, large: usize) {
        for at in 0..6 + large {
            let is_told = lot.once_in(2);
            self.flag(is_told);
            if !is_told {
                continue;
            }
            let mut last = 8;
            let end = lot.below(70);
            for number in 0..if at < 6 { 16 } else { 64 } {
                // (0 for the first is the usual list; and after it, that all others are as the last.)
                let next = if number == end { 0 } else { (last + lot.within(-3, 4)).clamp(4, 24) };
                self.signed(next - last);
                if next == 0 {
                    break;
                }
                last = next;
            }
        }
    }
}

/// A unit with a start code, and with the bytes that keep it from looking like another.
fn unit(head: u8, data: &[u8]) -> Vec<u8> {
    let mut all = vec![0, 0, 0, 1, head];
    let mut zeros = 0;
    for own in data {
        if zeros == 2 && *own <= 3 {
            all.push(3);
            zeros = 0;
        }
        zeros = if *own == 0 { zeros + 1 } else { 0 };
        all.push(*own);
    }
    all
}

/// What was made of a frame, as far as others need it.
struct Told {
    shape: Shape,
    read: Read,
    /// The slices of the frame, or of each field.
    cuts: [Vec<Cut>; 2],
    is_apart: bool,
}

struct Maker {
    lot: Lot,
    asked: Asked,
    sequence: Sequence,
    parameters: Vec<Parameters>,
    buffer: Buffer,
    told: Vec<Told>,
    /// The number of the next frame, and how many begin anew before it.
    number: u32,
    begin_id: u32,
}

/// What is said of a picture in the header of each of its slices.
#[derive(Clone, Copy)]
struct Said {
    kind: Kind,
    lines: Lines,
    begins: bool,
    is_used: bool,
    order: i32,
    parameters: usize,
}

/// How many bits the number of a frame has, and what tells when it is shown.
const NUMBER_BITS: u32 = 5;
const ORDER_BITS: u32 = 8;

/// The samples of a film: one for each frame, each with the unit that says that one begins.
pub(crate) fn film(asked: Asked) -> Vec<Vec<u8>> {
    let mut lot = Lot::new(asked.seed);
    let mut out = Out::default();
    let has_part = asked.is_high || asked.chroma != 1 || asked.depth > 8 || asked.is_lossless;
    out.put(
        if !has_part {
            77
        } else if asked.chroma == 3 || asked.is_lossless || asked.depth > 10 {
            244
        } else {
            122
        },
        8,
    );
    out.put(0, 8);
    out.put(40, 8);
    out.long(0);
    if has_part {
        out.long(asked.chroma);
        if asked.chroma == 3 {
            out.flag(false);
        }
        out.long(asked.depth - 8);
        out.long(asked.depth - 8);
        out.flag(asked.is_lossless);
        let has_weights = asked.is_high && lot.once_in(3);
        out.flag(has_weights);
        if has_weights {
            out.weights(&mut lot, if asked.chroma == 3 { 6 } else { 2 });
        }
    }
    out.long(NUMBER_BITS - 4);
    out.long(0);
    out.long(ORDER_BITS - 4);
    out.long(4);
    out.flag(false);
    out.long(asked.size.0 - 1);
    out.long(if asked.has_fields { asked.size.1 / 2 } else { asked.size.1 } - 1);
    out.flag(!asked.has_fields);
    if asked.has_fields {
        out.flag(!lot.once_in(3));
    }
    out.flag(asked.has_fields || lot.once_in(2));
    out.flag(false);
    // How late pictures are shown: two may come before one that is stored before them.
    out.flag(true);
    out.put(0, 4 + 2 + 2);
    out.flag(true);
    out.flag(true);
    for own in [0, 0, 10, 10, 3, 4] {
        out.long(own);
    }
    out.end();
    let sequence = Sequence::read(&out.data).unwrap();
    assert_eq!((sequence.late, sequence.frames), (Some(3), 4));
    let mut first = unit(0x67, &out.data);
    let mut parameters = Vec::new();
    for id in 0..3 {
        let mut out = Out::default();
        out.long(id);
        out.long(0);
        out.flag(asked.is_arithmetic);
        out.flag(false);
        out.long(0);
        out.long(lot.below(4) as u32);
        out.long(lot.below(4) as u32);
        out.flag(lot.once_in(2));
        out.put(lot.below(3) as u32, 2);
        out.signed(lot.within(-22, -4));
        out.signed(0);
        out.signed(lot.within(-6, 4));
        out.flag(true);
        out.flag(lot.once_in(3));
        out.flag(false);
        if asked.is_high {
            let has_large = !lot.once_in(3);
            out.flag(has_large);
            let has_weights = lot.once_in(3);
            out.flag(has_weights);
            if has_weights {
                let large = if asked.chroma == 3 { 6 } else { 2 };
                out.weights(&mut lot, if has_large { large } else { 0 });
            }
            out.signed(lot.within(-6, 4));
        }
        out.end();
        parameters.push(Parameters::read(&out.data, &sequence).unwrap());
        first.extend(unit(0x68, &out.data));
    }
    let buffer = Buffer::default();
    let mut own = Maker {
        lot,
        asked,
        sequence,
        parameters,
        buffer,
        told: Vec::new(),
        number: 0,
        begin_id: 0,
    };
    let mut last_key = 0;
    let turns = turns(asked.kinds);
    let mut all = Vec::new();
    for (at, kind) in asked.kinds.chars().enumerate() {
        if kind == 'K' {
            last_key = at;
        }
        let order = 2 * (turns[at] as i32 - last_key as i32);
        let mut sample = unit(9, &[0xF0]);
        if at == 0 {
            sample.append(&mut first);
        }
        sample.extend(own.frame(kind, order));
        all.push(sample);
    }
    all
}

impl Maker {
    fn frame(&mut self, kind: char, order: i32) -> Vec<u8> {
        let mut said = Said {
            kind: match kind {
                'K' | 'I' => Kind::Own,
                'P' => Kind::One,
                _ => Kind::Two,
            },
            lines: Lines::All,
            begins: kind == 'K',
            is_used: kind != 'B',
            order,
            parameters: 0,
        };
        if said.begins {
            self.number = 0;
            self.begin_id = 1 - self.begin_id;
        }
        let shape = Shape::of(&self.sequence);
        let blocks = shape.across * shape.down;
        let read = Read {
            blocks: vec![Block::EMPTY; blocks],
            motion: vec![Motion::NONE; blocks],
            steps: vec![[[[0; 2]; 16]; 2]; blocks],
            coefficients: Vec::new(),
        };
        let is_apart = self.asked.has_fields && self.lot.once_in(2);
        self.told.push(Told { shape, read, cuts: [vec![], vec![]], is_apart });
        let mut out = Vec::new();
        if is_apart {
            let is_lower_first = self.lot.once_in(2);
            let two = [Lines::Upper, Lines::Lower];
            said.lines = two[usize::from(is_lower_first)];
            out.extend(self.picture(said));
            (said.lines, said.order) = (said.lines.other(), order + 1);
            // (The other field of one that is made of nothing else can be made of the first.)
            if said.kind == Kind::Own && self.lot.once_in(2) {
                said.kind = Kind::One;
            }
            said.begins = false;
            out.extend(self.picture(said));
        } else {
            out.extend(self.picture(said));
        }
        if said.is_used {
            self.number = (self.number + 1) % (1 << NUMBER_BITS);
        }
        out
    }

    /// A frame, or a field of it.
    fn picture(&mut self, mut said: Said) -> Vec<u8> {
        said.parameters = self.lot.below(self.parameters.len());
        let head = |own: &Slice| {
            let used = if own.is_used { 0x40 } else { 0 };
            used | if own.begins { 5 } else { 1 }
        };
        let mut out = Vec::new();
        let mut placed: Option<Placed> = None;
        let mut first = 0;
        let mut last = None;
        for number in self.told.last().unwrap().cuts[0].len() as u32.. {
            let (slice, data, next) = self.slice(said, (first, number), &mut placed);
            out.extend(unit(head(&slice), &data));
            last = Some(slice);
            let Some(next) = next else { break };
            first = next;
        }
        let at = self.told.len() - 1;
        self.buffer.end(&self.sequence, &last.unwrap(), &placed.unwrap(), at).unwrap();
        out
    }

    /// The header of a slice. After some tries, one that asks for little.
    fn header(&mut self, said: Said, first: usize, tries: usize) -> Out {
        let lot = &mut self.lot;
        let parameters = &self.parameters[said.parameters];
        let is_field = said.lines != Lines::All;
        let mut out = Out::default();
        out.long(first as u32);
        // (Some slices are made of less than others of the picture.)
        let kind = match said.kind {
            Kind::Two if lot.once_in(8) => Kind::One,
            Kind::Two | Kind::One if lot.once_in(12) => Kind::Own,
            own => own,
        };
        out.long(match kind {
            Kind::One => 0,
            Kind::Two => 1,
            _ => 2,
        });
        out.long(parameters.id.into());
        out.put(self.number, NUMBER_BITS);
        if self.asked.has_fields {
            out.flag(is_field);
            if is_field {
                out.flag(said.lines == Lines::Lower);
            }
        }
        if said.begins {
            out.long(self.begin_id);
        }
        out.put(said.order as u32 & ((1 << ORDER_BITS) - 1), ORDER_BITS);
        if kind == Kind::Two {
            out.flag(tries > 50 || lot.once_in(2));
        }
        let lists = kind.lists();
        let mut counts = parameters.counts;
        if lists > 0 {
            let is_told = tries > 50 || lot.once_in(2);
            out.flag(is_told);
            for own in counts.iter_mut().take(lists).filter(|_| is_told) {
                let most = if is_field { 8 } else { 4 };
                *own = if tries > 50 { 1 } else { 1 + lot.below(most) as u8 };
                out.long(u32::from(*own) - 1);
            }
        }
        for count in counts.iter().take(lists) {
            let is_changed = tries < 50 && lot.once_in(3);
            out.flag(is_changed);
            if is_changed {
                for _ in 0..=lot.below(usize::from(*count).min(3)) {
                    out.long(lot.below(2) as u32);
                    out.long(lot.below(4) as u32);
                }
                out.long(3);
            }
        }
        let is_weighed = match kind {
            Kind::One => parameters.is_weighted,
            Kind::Two => parameters.weighting == 1,
            _ => false,
        };
        if is_weighed {
            let has_colour = self.asked.chroma > 0;
            let bits = [lot.below(7) as u32, lot.below(7) as u32];
            out.long(bits[0]);
            if has_colour {
                out.long(bits[1]);
            }
            for count in counts.iter().take(lists) {
                for _ in 0..*count {
                    for (bits, planes) in [(bits[0], 1), (bits[1], 2)] {
                        if planes == 2 && !has_colour {
                            continue;
                        }
                        let is_told = lot.once_in(2);
                        out.flag(is_told);
                        for _ in 0..if is_told { planes } else { 0 } {
                            // (Two of them may add up to 127 at the most, §8.4.2.3.)
                            out.signed(((1 << bits) + lot.within(-20, 20)).min(63));
                            out.signed(lot.within(-30, 30));
                        }
                    }
                }
            }
        }
        if said.is_used {
            out.flag(false);
            if said.begins {
                out.flag(false);
            }
        }
        if parameters.is_arithmetic && lists > 0 {
            out.long(lot.below(3) as u32);
        }
        out.signed(if self.asked.is_lossless && lot.once_in(2) {
            -i32::from(parameters.quantizer) - 6 * (self.asked.depth as i32 - 8)
        } else {
            lot.within(-4, 6)
        });
        let how = lot.below(6) as u32;
        out.long(if how > 2 { 0 } else { how });
        if how != 1 {
            out.signed(lot.within(-3, 6));
            out.signed(lot.within(-3, 6));
        }
        out
    }

    /// A slice from this macroblock on: its header, its data, and the first macroblock of the next one, if any are left.
    fn slice(
        &mut self,
        said: Said,
        (first, number): (usize, u32),
        placed: &mut Option<Placed>,
    ) -> (Slice, Vec<u8>, Option<usize>) {
        let own_frame = self.told.len() - 1;
        for tries in 0..2000 {
            let out = self.header(said, first, tries);
            // (More has to come after it.)
            let mut longer = out.data.clone();
            longer.extend([0xFF; 16]);
            let used = if said.is_used { 0x40 } else { 0 };
            let head = (used | if said.begins { 5 } else { 1 }, &longer[..], true);
            let slice =
                Slice::read(head, &self.sequence, &self.parameters[said.parameters]).unwrap();
            assert_eq!(slice.long, out.bits);
            let placed =
                *placed.get_or_insert_with(|| self.buffer.begin(&self.sequence, &slice).unwrap());
            let others_held = self.buffer.held.clone();
            let lists = placed.now.lists(&others_held, &slice);
            let is_whole = |own: &crate::order::List| own.iter().all(|own| own.is_some());
            if !lists.iter().all(is_whole) {
                continue;
            }
            let lists = lists.map(|own| others(&own, &others_held, |_| Some(0)).unwrap());
            let shape = self.told[own_frame].shape;
            let cut = Cut { slice, parameters: said.parameters, lists, at: 0..0 };
            let head = Head { sequence: &self.sequence, now: placed.now, held: &others_held };
            let mut set = setting(&cut, &self.parameters[said.parameters], &head, (&shape, number));
            let before = self.told[own_frame].read.motion.clone();
            if let (Kind::Two, Some(own)) = (slice.kind, cut.lists[1].first()) {
                let is_own = own.frame == own_frame;
                let from = &self.told[own.frame];
                let motion = if is_own { &before } else { &from.read.motion };
                set.beside = Some(Beside { motion, is_apart: is_own || from.is_apart });
                if !slice.is_spatial && !has_all(motion, &cut.lists[0], set.slice.lines) {
                    continue;
                }
            }
            let count = layout(&shape, &head).count();
            let read = &self.told[own_frame].read;
            let made = draw(&mut self.lot, &out, &set, read, count);
            let Some((data, read, next)) = made else { continue };
            let told = &mut self.told[own_frame];
            told.read = read;
            told.cuts[usize::from(placed.other.is_some())].push(cut);
            let by = if set_is_mixed(&self.sequence, said.lines) { 2 } else { 1 };
            return (slice, data, (next < count).then_some(next / by));
        }
        panic!("no slice that is allowed");
    }
}

fn set_is_mixed(sequence: &Sequence, lines: Lines) -> bool {
    sequence.is_mixed && lines == Lines::All
}

/// Whether all that a picture was made of is there to be chosen again: vectors that are not told may need it (§8.4.1.2.3).
fn has_all(motion: &[Motion], list: &[super::Other], lines: Lines) -> bool {
    let has = |frame: u32, own: Lines| {
        list.iter().any(|other| other.frame == frame as usize && other.lines == own)
    };
    motion.iter().flat_map(|own| own.who.as_flattened()).filter(|own| **own != NOBODY).all(|who| {
        let frame = who / 4;
        match lines {
            Lines::All => has(frame, Lines::All),
            _ => has(frame, Lines::Upper) && has(frame, Lines::Lower),
        }
    })
}

/// Reads the data of a slice. `watch` is given how many bits of it were taken, and the number of the macroblock that comes.
/// What was read somewhere in the data.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum What {
    Made,
    Mode,
    ColourMode,
    Vector,
    Square,
    Other,
}

/// Where something was read: after so many bits, of which the last come to `now`, and could be anything below `range` for all before to
/// be as it is.
#[derive(Clone, Copy, Debug)]
struct Mark {
    what: What,
    bits: usize,
    now: u32,
    range: u32,
    /// What the levels of a square add up to, whatever their signs are.
    sum: i64,
}

/// Reads as `own` does, and remembers where everything was.
struct Marked<'m, C> {
    own: C,
    from: usize,
    marks: &'m RefCell<Vec<Mark>>,
}

impl<C: Codes> Marked<'_, C> {
    fn mark(&mut self, what: What) -> &mut C {
        let (bits, now, range) = self.own.taken();
        self.marks.borrow_mut().push(Mark { what, bits: self.from + bits, now, range, sum: 0 });
        &mut self.own
    }
}

impl<C: Codes> Codes for Marked<'_, C> {
    const IS_ARITHMETIC: bool = C::IS_ARITHMETIC;
    fn skip(&mut self, kind: Kind, count: u8) -> bool {
        self.mark(What::Other).skip(kind, count)
    }
    fn is_field(&mut self, count: u8) -> bool {
        self.mark(What::Other).is_field(count)
    }
    fn is_field_ahead(&self) -> Option<bool> {
        self.own.is_field_ahead()
    }
    fn ends(&mut self) -> bool {
        self.mark(What::Other).ends()
    }
    fn made(&mut self, kind: Kind, count: u8) -> u32 {
        self.mark(What::Made).made(kind, count)
    }
    fn part(&mut self, kind: Kind) -> u32 {
        self.mark(What::Other).part(kind)
    }
    fn is_large(&mut self, count: u8) -> bool {
        self.mark(What::Other).is_large(count)
    }
    fn mode(&mut self) -> Option<u8> {
        self.mark(What::Mode).mode()
    }
    fn colour_mode(&mut self, count: u8) -> u32 {
        self.mark(What::ColourMode).colour_mode(count)
    }
    fn pattern(&mut self, is_own: bool, has_colour: bool, next: Patterns) -> Result<u8, Error> {
        self.mark(What::Other).pattern(is_own, has_colour, next)
    }
    fn step(&mut self, is_other: bool) -> i32 {
        self.mark(What::Other).step(is_other)
    }
    fn choice(&mut self, count: u8, most: u8) -> u32 {
        self.mark(What::Other).choice(count, most)
    }
    fn vector(&mut self, sum: Pair<u16>) -> [i32; 2] {
        self.mark(What::Vector).vector(sum)
    }
    fn square(&mut self, own: Square<'_>, out: &mut Vec<i32>) -> Result<u8, Error> {
        let from = out.len();
        let count = self.mark(What::Square).square(own, out)?;
        // (Each is stored as its level times 256 and its place.)
        let sum = out[from..].iter().map(|own| i64::from((own >> 8).abs())).sum();
        self.marks.borrow_mut().last_mut().unwrap().sum = sum;
        Ok(count)
    }
    fn raw(&mut self, count: usize, bits: u32, out: &mut Vec<i32>) -> Result<(), Error> {
        self.own.raw(count, bits, out)
    }
    fn align(&mut self) {
        self.own.align();
    }
    fn go_on(&mut self) {
        self.own.go_on();
    }
    fn is_over(&self) -> bool {
        self.own.is_over()
    }
    fn taken(&self) -> (usize, u32, u32) {
        let (bits, now, range) = self.own.taken();
        (self.from + bits, now, range)
    }
}

/// Reads a slice's data, whose header has `long` bits. `watch` is told before each macroblock where that is, how many marks there are
/// so far, what was read, and its number.
fn attempt(
    data: &[u8],
    long: usize,
    set: &Setting<'_>,
    to: &mut Read,
    marks: &RefCell<Vec<Mark>>,
    mut watch: impl FnMut((usize, u32, u32), usize, &Read, usize),
) -> Result<(), Error> {
    if set.parameters.is_arithmetic {
        let from = long.div_ceil(8);
        let states = states(set.slice.table.into(), set.slice.quantizer.into());
        let own = Marked { own: Cabac::new(&data[from..], &states), from: from * 8, marks };
        read(own, (set, None), &mut Place::first(set), usize::MAX, to, &mut |own, read, number| {
            watch(own.taken(), marks.borrow().len(), read, number);
        })
        .map(|_| ())
    } else {
        let mut bits = Bits::new(data);
        bits.skip(long as u32);
        let own = Marked { own: Plain::new(bits), from: 0, marks };
        read(own, (set, None), &mut Place::first(set), usize::MAX, to, &mut |own, read, number| {
            watch(own.taken(), marks.borrow().len(), read, number);
        })
        .map(|_| ())
    }
}

/// Bytes for each macroblock, at the most: samples as they are, and some more.
const ROOM: usize = 1200;

/// Draws bits from this one on, for the next two macroblocks. (Most often with more zeros, or more ones, which stand for what is likely:
/// or nearly all macroblocks would be full of numbers, with too many of them.)
fn scatter(lot: &mut Lot, data: &mut [u8], from: usize, is_arithmetic: bool) {
    let kind = lot.below(4);
    for (at, own) in data.iter_mut().enumerate().skip(from / 8).take(2 * ROOM) {
        let mask = if at == from / 8 { 0xFF >> (from % 8) } else { 0xFF };
        let [one, two, three] = [(); 3].map(|()| lot.below(256) as u8);
        let drawn = match (kind, is_arithmetic) {
            (0, _) => one,
            (1, true) => one & two,
            (_, true) => one & two & three,
            (1, false) => one | two,
            (_, false) => one | two | three,
        };
        *own = *own & !mask | drawn & mask;
    }
}

/// Adds to the number that the first bits of these are.
fn add(data: &mut [u8], bits: usize, by: i64) {
    let mut rest = by << ((8 - bits % 8) % 8);
    for own in data[..bits.div_ceil(8)].iter_mut().rev() {
        let sum = i64::from(*own) + (rest & 0xFF);
        *own = (sum & 0xFF) as u8;
        rest = (rest >> 8) + (sum >> 8);
    }
}

/// Draws all from here on, and leaves what was read before as it is.
fn again(lot: &mut Lot, data: &mut [u8], mark: Mark, is_arithmetic: bool) {
    if is_arithmetic {
        // (What is less likely is at the upper end: without it often being there, some would need hundreds of tries.)
        let least = if lot.once_in(3) { mark.range - mark.range / 8 } else { 0 };
        let new = i64::from(least) + lot.below((mark.range - least) as usize) as i64;
        add(data, mark.bits, new - i64::from(mark.now));
    }
    scatter(lot, data, mark.bits, is_arithmetic);
}

/// Which marks are of one macroblock of a pair, the upper or the lower.
fn of_one(marks: &[Mark], (from, to): (usize, usize), lower: usize) -> std::ops::Range<usize> {
    let mut all = (from..to).filter(|at| marks[*at].what == What::Made);
    match (lower, all.next(), all.next_back()) {
        (1, Some(one), None) => one..to,
        (1, _, Some(two)) => two..to,
        (_, _, two) => from..two.unwrap_or(to),
    }
}

/// Draws the data of a slice: with what is read of it, and the number of the macroblock after it. None if it did not come to an end.
fn draw(
    lot: &mut Lot,
    head: &Out,
    set: &Setting<'_>,
    before: &Read,
    count: usize,
) -> Option<(Vec<u8>, Read, usize)> {
    let long = head.bits;
    let is_arithmetic = set.parameters.is_arithmetic;
    let pair = if set.layout.is_mixed { 2 } else { 1 };
    let mut start = head.clone();
    while is_arithmetic && !start.bits.is_multiple_of(8) {
        start.put(1, 1);
    }
    let mut data = start.data.clone();
    data.resize(data.len() + ROOM * (count + 3), 0);
    for at in 0..count {
        scatter(lot, &mut data, start.bits + 8 * ROOM * at, is_arithmetic);
    }
    if is_arithmetic && data[start.bits / 8] == 0xFF {
        // (It may not begin with the last two of what nine bits can be.)
        data[start.bits / 8] = 0xFE;
    }
    // (Only so much of it is read as the next one or two can need: that is faster, and it breaks off where it is over.)
    let mut window = start.bits / 8 + 3 * ROOM;
    // Where it is to end; if numbers are stored by their likelihood, that is by lot.
    let first = set.slice.first as usize * pair;
    let end = if lot.once_in(2) { first + 2 + 2 * lot.below((count - first) / 2) } else { count };
    let end = end.min(count);
    let (mut tries, mut last_place) = (0, 0);
    for _ in 0..30_000 {
        let mut to = before.clone();
        let marks = RefCell::new(Vec::new());
        let mut seen: Vec<((usize, u32, u32), usize, usize)> = Vec::new();
        let mut wrong = None;
        let own =
            attempt(&data[..window], long, set, &mut to, &marks, |taken, count, read, number| {
                if let Some((_, from, last)) = seen.last()
                    && wrong.is_none()
                {
                    let found = (0..pair).find_map(|lower| {
                        let place = set.layout.place(*last + lower);
                        let marks = marks.borrow();
                        let own = &marks[of_one(&marks, (*from, count), lower)];
                        what_is_wrong(read, set, place, own).map(|(what, at)| (lower, what, at))
                    });
                    wrong = found.map(|own| (seen.len() - 1, own));
                }
                seen.push((taken, count, number));
            });
        let marks = marks.into_inner();
        let cut = if own.is_ok() && wrong.is_none() {
            // (It ended by itself.)
            Some(seen.len() - 1)
        } else {
            let cut = seen.iter().position(|own| own.2 >= end);
            cut.filter(|cut| wrong.is_none_or(|wrong| wrong.0 >= *cut))
        };
        // The mark to begin again from: the last, if something could not be read.
        let mut at = marks.len() - 1;
        if let Some(cut) = cut {
            let ((bits, now, range), last, _) = seen[cut];
            let own = if is_arithmetic {
                ended(&data, bits, range.saturating_sub(now))
            } else {
                cut_off(&data, bits)
            };
            let mut to = before.clone();
            // (Of those that are skipped some may come after it: then it ends with them, if there are as many.)
            let mut next = 0;
            let is_end =
                attempt(&own, long, set, &mut to, &RefCell::default(), |_, _, _, number| {
                    if number != usize::MAX {
                        next = number;
                    }
                });
            // (A slice has both macroblocks of a pair or none.)
            let there: Vec<bool> =
                to.blocks.iter().map(|own| own.slice != Block::EMPTY.slice).collect();
            let mut rows = there.chunks(2 * set.layout.across);
            let is_even =
                pair == 1 || rows.all(|own| own[..set.layout.across] == own[set.layout.across..]);
            if is_end.is_ok() && is_even {
                return Some((own, to, next + pair));
            }
            at = last - 1;
        } else if let Some((block, (lower, what, count))) = wrong {
            // Its marks; of a pair's, those of the one that is meant.
            let all = of_one(&marks, (seen[block].1, seen[block + 1].1), lower);
            let from = all.start;
            // (Or its beginning: that changes how fine its numbers are.)
            let is_anew = what == What::Square && lot.once_in(8);
            let count = if is_anew { Some(usize::MAX) } else { count };
            let own: Vec<usize> = all.filter(|at| marks[*at].what == what).collect();
            at = match count {
                Some(count) => own.get(count).copied(),
                None => (!own.is_empty()).then(|| own[lot.below(own.len())]),
            }
            .unwrap_or(from);
        }
        // (Numbers may begin after samples with what they may not begin with: nothing after that is known.)
        while is_arithmetic && marks[at].now >= marks[at].range {
            at -= 1;
        }
        tries = if at <= last_place { tries + 1 } else { 0 };
        last_place = last_place.max(at);
        if tries > 40 {
            // There may be no way on from here.
            (tries, last_place) = (0, 0);
            at = at.saturating_sub(lot.below(60));
        }
        again(lot, &mut data, marks[at], is_arithmetic);
        window = (marks[at].bits / 8 + 3 * ROOM).min(data.len());
    }
    None
}

/// The first bits of these, and the one that says that they end.
fn cut_off(data: &[u8], bits: usize) -> Vec<u8> {
    let mut own = Out { data: data[..bits.div_ceil(8)].to_vec(), bits };
    if !bits.is_multiple_of(8) {
        *own.data.last_mut().unwrap() &= 0xFFu8 << (8 - bits % 8);
    }
    own.end();
    own.data
}

/// The same where numbers are stored by their likelihood. As a number of so many bits, they are made larger by `more`: that is as much as
/// there is room for, so that all is read as before up to there, and then comes the end. Of that seven bits more are taken, of which
/// the last is the one that is always there.
fn ended(data: &[u8], bits: usize, more: u32) -> Vec<u8> {
    let mut own = cut_off(data, bits);
    own.truncate(bits.div_ceil(8));
    if !bits.is_multiple_of(8) {
        *own.last_mut().unwrap() &= 0xFFu8 << (8 - bits % 8);
    }
    add(&mut own, bits, more.into());
    let bits = bits + 7;
    own.resize(bits.div_ceil(8), 0);
    *own.last_mut().unwrap() |= 1 << ((8 - bits % 8) % 8);
    own
}

/// Rows of vectors may be so far away, in quarters of a pixel; and columns.
const FAR: [i16; 2] = [2000, 500];

/// What of a macroblock is so that no film may have it, and which of them, if that is known: what it is made of has to be there, vectors
/// have an end, and so have the numbers that waves come to (§8.5.10: of 16 bits where samples have 8, and as many more as those have).
fn what_is_wrong(
    read: &Read,
    set: &Setting<'_>,
    at: usize,
    marks: &[Mark],
) -> Option<(What, Option<usize>)> {
    let block = &read.blocks[at];
    let motion = &read.motion[at];
    let is_near = |own: &[i16; 2]| own.iter().zip(FAR).all(|(own, far)| own.abs() < far);
    if !motion.vectors.as_flattened().iter().all(is_near) {
        return Some((What::Vector, None));
    }
    if block.is_own() && block.made != Made::Raw {
        let own = what_is_not_there(read, set, at);
        if own.is_some() {
            return own;
        }
    }
    if set.sequence.chroma.is_multiple_of(3) && block.pattern > 15 {
        return Some((What::Made, None));
    }
    if i32::from(block.quantizer) > 40 {
        return Some((What::Other, None));
    }
    if block.made == Made::Raw || block.pattern == 0 {
        return None;
    }
    let offset = set.parameters.offsets.iter().copied().max().unwrap().max(0);
    let depth = i32::from(set.sequence.depths[0]);
    let sixth = (i32::from(block.quantizer) + 6 * (depth - 8) + i32::from(offset) + 5) / 6;
    let weights = &set.parameters.weights;
    let most = weights.small.as_flattened().iter().chain(weights.large.as_flattened()).max();
    // What a level is multiplied by is up to 29/16 for squares of 16; and less for a quarter of those of 64. And a square may have one
    // more, that is stored elsewhere: so each of them has a third of what there is.
    let is_large = |own: &Mark| {
        ((own.sum * i64::from(*most.unwrap()) * 29 * 3) >> 4) << sixth >= 1 << (7 + depth)
    };
    let mut squares = marks.iter().filter(|own| own.what == What::Square);
    squares.position(is_large).map(|own| (What::Square, Some(own)))
}

/// Which mode of a macroblock that is made of what is next to it needs something that is not there.
fn what_is_not_there(read: &Read, set: &Setting<'_>, at: usize) -> Option<(What, Option<usize>)> {
    let block = &read.blocks[at];
    let near = set.layout.near(at, block.is_field, &read.blocks, set.number);
    let is_there = |own: Option<usize>| {
        own.is_some_and(|own| !set.parameters.is_strict || read.blocks[own].is_own())
    };
    let left = near.left.is_some() && near.rows.iter().all(|own| is_there(Some(own.0)));
    let above = is_there(near.above);
    let corner = is_there(near.slant[0].map(|own| own.0));
    let has = |mode: u8, [vertical, flat, mean]: [u8; 3]| match mode {
        own if own == vertical => above,
        own if own == flat => left,
        own if own == mean => true,
        _ => left && above && corner,
    };
    // (In the order in which they are read: or to draw one anew would undo what was right already.)
    let is_colour_fine = set.sequence.chroma.is_multiple_of(3) || has(block.colour_mode, [2, 1, 0]);
    let colour = (!is_colour_fine).then_some((What::ColourMode, None));
    if block.made == Made::Whole {
        return if has(block.modes[0], [0, 1, 2]) { colour } else { Some((What::Made, None)) };
    }
    let wrong = ORDER.iter().position(|spot| {
        let (x, y) = (spot & 3, spot >> 2);
        let (left, above) = (x > 0 || left, y > 0 || above);
        !match block.modes[*spot] {
            0 | 3 | 7 => above,
            1 | 8 => left,
            2 => true,
            _ => left && above && (x > 0 && y > 0 || corner),
        }
    });
    let at = |own: usize| if block.is_large { own / 4 } else { own };
    wrong.map(|own| (What::Mode, Some(at(own)))).or(colour)
}
